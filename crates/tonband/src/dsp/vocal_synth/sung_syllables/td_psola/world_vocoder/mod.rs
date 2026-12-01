//! `WORLD`-inspired (`CheapTrick` + `D4C` + Markel-Gray all-pole + Fant-LF phase dispersion)
//! harmonic-plus-noise singing resynthesizer (`no_std` compatible via [`crate::dsp::microfft_wrapper`]).
//!
//! Decomposes each spoken phrase into:
//! 1. Sample-rate-invariant `CheapTrick` + 24 kHz-decimated Markel-Gray vocal-tract log-magnitude
//!    envelopes (free of spoken-F0 comb ripple, DC de-emphasis spikes, and vocal-fry distortion).
//! 2. Sub-sample pitch-synchronous `D4C` inter-period aperiodicity spectra separating periodic
//!    harmonics from turbulent glottal aspiration across `0.0..=1.0` breathiness.
//! 3. Time-scale-invariant, formant-warped OLA unvoiced consonant transients (`10 ms` Hann COLA).

mod analysis;
mod synthesis;

use alloc::{vec, vec::Vec};

use analysis::analyze_all_frames;
use synthesis::{
    blend_voiced_and_consonants, render_aperiodic_breath, render_consonant_ola,
    render_periodic_excitation,
};

use super::{
    PhraseNoteTarget,
    formant::UNITY_FORMANT_SCALE,
    psola::{sample_linear, schedule_phrase_pitch_marks},
};
use crate::dsp::microfft_wrapper::{Complex, Fft1024, Fft2048, Fft4096, FftImpl};

/// Maximum sample rate for `Fft1024` (`3 * 25_000 / 75 + 1 = 1001 <= 1024`, zero window truncation).
const MAX_SR_FFT_1024_HZ: f32 = 25_000.0;
/// Maximum sample rate for `Fft2048` (`3 * 50_000 / 75 + 1 = 2001 <= 2048`, zero window truncation).
const MAX_SR_FFT_2048_HZ: f32 = 50_000.0;
const MIN_WORLD_SRC_SAMPLES: usize = 96;
const ANALYSIS_HOP_SEC: f32 = 0.005;
const MIN_ANALYSIS_HOP_SAMPLES: usize = 24;
const MAX_ANALYSIS_HOP_SAMPLES: usize = 512;

pub(super) const POWER_SPECTRUM_FLOOR: f32 = 1.0e-12;
pub(super) const LOG_MAG_CLAMP_MIN: f32 = -18.0;
pub(super) const LOG_MAG_CLAMP_MAX: f32 = 12.0;
pub(super) const DEFAULT_VOICE_BREATH_REF: f32 = 0.03;
pub(super) const MAX_VOICE_BREATH: f32 = 1.0;
const MIN_FORMANT_SCALE: f32 = 0.25;
const MAX_FORMANT_SCALE: f32 = 4.0;
const MIN_FALLBACK_HALF: f32 = 4.0;
const MAX_LPC_SCRATCH_SAMPLES: usize = 4_096;

/// Articulation mode for a rendered phrase or syllable run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PhraseArticulation {
    /// Normal lyric articulation containing consonants and vowels.
    Normal,
    /// Pure melisma continuation (`_`) sustaining an open vowel without consonant re-attack.
    MelismaOnly,
}

/// Inputs required to resynthesize a phrase through the `WORLD` harmonic-plus-noise vocoder.
pub(super) struct WorldPhraseInputs<'a> {
    pub src: &'a [f32],
    pub f0_curve: &'a [f32],
    pub modal_curve: &'a [f32],
    pub voiced_gate: &'a [f32],
    pub vowel_run_id: &'a [u16],
    pub tau_map: &'a [f32],
    pub note_targets: &'a [PhraseNoteTarget],
    pub med_f0: f32,
    pub sr: f32,
    pub vibrato_st: f32,
    pub formant_scale: f32,
    pub breathiness: f32,
    pub articulation: PhraseArticulation,
}

pub(super) struct AnalyzedFrame {
    pub log_mag: Vec<f32>,
    pub aperiodicity: Vec<f32>,
    pub rms: f32,
    pub voiced: f32,
    pub modal: f32,
}

pub(super) struct FftScratch {
    pub buf_a: Vec<Complex<f32>>,
    pub buf_b: Vec<Complex<f32>>,
    pub prefix: Vec<f32>,
    pub power: Vec<f32>,
    pub xw: Vec<f32>,
    pub raw_lpc: Vec<f32>,
    pub weights: Vec<f32>,
    pub cur_win: Vec<f32>,
    pub p_sig: Vec<f32>,
    pub p_noise: Vec<f32>,
}

impl FftScratch {
    #[must_use]
    fn new(n_fft: usize) -> Self {
        let bins = n_fft / 2 + 1;
        Self {
            buf_a: vec![Complex::new(0.0, 0.0); n_fft],
            buf_b: vec![Complex::new(0.0, 0.0); n_fft],
            prefix: vec![0.0; n_fft + 8],
            power: vec![0.0; bins],
            xw: Vec::with_capacity(MAX_LPC_SCRATCH_SAMPLES),
            raw_lpc: vec![0.0; bins],
            weights: Vec::with_capacity(n_fft),
            cur_win: Vec::with_capacity(n_fft),
            p_sig: vec![0.0; bins],
            p_noise: vec![0.0; bins],
        }
    }
}

pub(super) struct RenderConfig {
    pub hop: usize,
    pub sr: f32,
    pub formant_scale: f32,
    pub breathiness: f32,
    pub dst_len: usize,
}

/// Synthesizes a complete mono phrase of length `dst_len` via `CheapTrick` + `D4C`
/// harmonic-plus-noise vocoding, alongside each sample's smoothed note velocity envelope.
#[must_use]
pub(super) fn synthesize_world_phrase(
    inputs: &WorldPhraseInputs<'_>,
    dst_len: usize,
) -> (Vec<f32>, Vec<f32>) {
    if dst_len == 0 || inputs.src.is_empty() {
        return (vec![0.0_f32; dst_len], vec![1.0_f32; dst_len]);
    }
    if inputs.src.len() < MIN_WORLD_SRC_SAMPLES {
        return synthesize_short_slice_fallback(inputs, dst_len);
    }
    if inputs.sr <= MAX_SR_FFT_1024_HZ {
        synthesize_with_fft::<Fft1024>(inputs, dst_len)
    } else if inputs.sr <= MAX_SR_FFT_2048_HZ {
        synthesize_with_fft::<Fft2048>(inputs, dst_len)
    } else {
        synthesize_with_fft::<Fft4096>(inputs, dst_len)
    }
}

#[must_use]
fn synthesize_short_slice_fallback(
    inputs: &WorldPhraseInputs<'_>,
    dst_len: usize,
) -> (Vec<f32>, Vec<f32>) {
    let scale = sanitize_formant_scale(inputs.formant_scale);
    let marks =
        schedule_phrase_pitch_marks(inputs.note_targets, dst_len, inputs.sr, inputs.vibrato_st);
    let mut out = vec![0.0_f32; dst_len];
    let mut note_cursor = 0_usize;
    for mark in &marks {
        let m_idx = (mark.pos as usize).min(dst_len - 1);
        while note_cursor + 1 < inputs.note_targets.len()
            && m_idx >= inputs.note_targets[note_cursor].d1
        {
            note_cursor += 1;
        }
        let vel = inputs
            .note_targets
            .get(note_cursor)
            .map_or(1.0, |n| n.velocity);
        let center = inputs.tau_map[m_idx];
        let half = mark.period_samples.max(MIN_FALLBACK_HALF);
        let lo = libm::ceilf(mark.pos - half).max(0.0) as usize;
        let hi = (libm::floorf(mark.pos + half) as usize).min(dst_len - 1);
        for (j, slot) in out.iter_mut().enumerate().take(hi + 1).skip(lo) {
            let off = (j as f32) - mark.pos;
            let w = f32::midpoint(1.0, libm::cosf(core::f32::consts::PI * off / half));
            *slot += vel * mark.shimmer_gain * w * sample_linear(inputs.src, center + off * scale);
        }
    }
    let mut vel_env = vec![1.0_f32; dst_len];
    let mut cur = 0_usize;
    for (i, slot) in vel_env.iter_mut().enumerate() {
        while cur + 1 < inputs.note_targets.len() && i >= inputs.note_targets[cur].d1 {
            cur += 1;
        }
        *slot = inputs.note_targets.get(cur).map_or(1.0, |n| n.velocity);
    }
    (out, vel_env)
}

#[inline]
#[must_use]
pub(super) fn sanitize_formant_scale(raw: f32) -> f32 {
    if raw.is_finite() && raw > 0.0 {
        raw.clamp(MIN_FORMANT_SCALE, MAX_FORMANT_SCALE)
    } else {
        UNITY_FORMANT_SCALE
    }
}

#[must_use]
fn synthesize_with_fft<F: FftImpl>(
    inputs: &WorldPhraseInputs<'_>,
    dst_len: usize,
) -> (Vec<f32>, Vec<f32>) {
    let hop = (libm::roundf(ANALYSIS_HOP_SEC * inputs.sr) as usize)
        .clamp(MIN_ANALYSIS_HOP_SAMPLES, MAX_ANALYSIS_HOP_SAMPLES)
        .max(1);
    let mut scratch = FftScratch::new(F::SIZE);
    let frames = analyze_all_frames::<F>(inputs, hop, &mut scratch);
    if frames.is_empty() {
        return (vec![0.0_f32; dst_len], vec![1.0_f32; dst_len]);
    }

    let breathiness = if inputs.breathiness.is_finite() {
        inputs.breathiness.clamp(0.0, MAX_VOICE_BREATH)
    } else {
        DEFAULT_VOICE_BREATH_REF
    };
    let cfg = RenderConfig {
        hop,
        sr: inputs.sr,
        formant_scale: sanitize_formant_scale(inputs.formant_scale),
        breathiness,
        dst_len,
    };

    let marks =
        schedule_phrase_pitch_marks(inputs.note_targets, dst_len, inputs.sr, inputs.vibrato_st);
    let (harm_pcm, glottal_mod, f0_dst_track) =
        render_periodic_excitation::<F>(&frames, inputs.tau_map, &marks, &cfg, &mut scratch);
    let breath_pcm = render_aperiodic_breath::<F>(
        &frames,
        inputs.tau_map,
        &glottal_mod,
        &f0_dst_track,
        &cfg,
        &mut scratch,
    );
    let cons_pcm = render_consonant_ola(inputs, cfg.formant_scale, dst_len);
    blend_voiced_and_consonants(inputs, &harm_pcm, &breath_pcm, &cons_pcm, dst_len)
}
