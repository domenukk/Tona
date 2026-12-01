//! Sung-by-construction syllable-aligned vocal synthesis (`SPEC.md` §14.4).
//!
//! Renders each [`SungSyllableNote`] directly at its scheduled `start_sec`, `duration_sec`,
//! and exact musical pitch `target_hz = 440.0 * 2.0^((midi_note - 69) / 12)` without
//! multi-pass asynchronous time-stretching or residual speech prosody.

mod choir_ensemble;
mod formant_consonants;
mod formant_engine;
mod formant_tract;
pub mod japanese_mora;
pub(super) mod phonology;
mod phonology_align;
mod phonology_clusters;
mod phonology_japanese;
#[cfg(feature = "std")]
mod speech_trim;
mod td_psola;

use alloc::{string::String, vec, vec::Vec};

use formant_engine::render_notes_with_formant_engine;
#[cfg(feature = "std")]
pub(super) use formant_tract::eval_fant_lf_glottal;
#[cfg(feature = "std")]
pub(super) use speech_trim::trim_speech_active_window;
pub(in crate::dsp::vocal_synth) use td_psola::remove_dc_slice_in_place;
use td_psola::render_notes_with_ferrislm_td_psola;
#[cfg(feature = "std")]
use td_psola::try_prepare_ferrislm_syllable_slices;

use super::{
    CascadeResonator, DEFAULT_SYLLABLE_DURATION_SECS, DEFAULT_VOCAL_BASE_MIDI,
    DEFAULT_VOCAL_SAMPLE_RATE, FormantResonator, SynthesizedVocal, VocalSynthConfig, VoicePreset,
    VoiceSynthModel, classify_vowel_formants, rosenberg_glottal_pulse,
};
use crate::fast_math::ext::MissingFloatExt;

/// A single syllable-aligned note event in a sung vocal phrase.
#[derive(Debug, Clone, PartialEq)]
pub struct SungSyllableNote {
    pub text: String,
    pub midi_note: u8,
    pub start_sec: f32,
    pub duration_sec: f32,
    pub velocity: f32,
}

/// Configuration for sung-by-construction syllable-aligned vocal synthesis (`Voice(...)`).
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceSynthConfig {
    pub voice: VoicePreset,
    pub model: VoiceSynthModel,
    pub vowel: Option<String>,
    pub vibrato_depth: f32,
    pub breathiness: f32,
    pub formant_shift: f32,
    pub text: String,
    pub sample_rate: f32,
    pub base_midi: u8,
    pub syllable_duration_secs: f32,
    pub formant_shift_semitones: f32,
    pub breathiness_override: Option<f32>,
}

impl Default for VoiceSynthConfig {
    fn default() -> Self {
        let voice = VoicePreset::Nova;
        Self {
            voice,
            model: VoiceSynthModel::Formant,
            vowel: None,
            vibrato_depth: voice.vibrato_depth_cents() * 0.01,
            breathiness: voice.breathiness(),
            formant_shift: 0.0,
            text: String::new(),
            sample_rate: DEFAULT_VOCAL_SAMPLE_RATE,
            base_midi: DEFAULT_VOCAL_BASE_MIDI,
            syllable_duration_secs: DEFAULT_SYLLABLE_DURATION_SECS,
            formant_shift_semitones: 0.0,
            breathiness_override: None,
        }
    }
}

impl From<&VocalSynthConfig> for VoiceSynthConfig {
    fn from(cfg: &VocalSynthConfig) -> Self {
        Self {
            voice: cfg.voice,
            model: cfg.model,
            vowel: None,
            vibrato_depth: cfg.voice.vibrato_depth_cents() * 0.01,
            breathiness: cfg
                .breathiness_override
                .unwrap_or_else(|| cfg.voice.breathiness()),
            formant_shift: cfg.formant_shift_semitones,
            text: cfg.text.clone(),
            sample_rate: cfg.sample_rate,
            base_midi: cfg.base_midi,
            syllable_duration_secs: cfg.syllable_duration_secs,
            formant_shift_semitones: cfg.formant_shift_semitones,
            breathiness_override: cfg.breathiness_override,
        }
    }
}

impl From<VocalSynthConfig> for VoiceSynthConfig {
    fn from(cfg: VocalSynthConfig) -> Self {
        Self::from(&cfg)
    }
}

impl From<&VoiceSynthConfig> for VocalSynthConfig {
    fn from(cfg: &VoiceSynthConfig) -> Self {
        Self {
            text: cfg.text.clone(),
            voice: cfg.voice,
            model: cfg.model,
            sample_rate: cfg.sample_rate,
            base_midi: cfg.base_midi,
            syllable_duration_secs: cfg.syllable_duration_secs,
            formant_shift_semitones: if cfg.formant_shift.abs() > 1e-4 {
                cfg.formant_shift
            } else {
                cfg.formant_shift_semitones
            },
            breathiness_override: cfg.breathiness_override.or(Some(cfg.breathiness)),
        }
    }
}

/// Stereo output buffer produced by [`synthesize_sung_phrase`].
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceSynthOutput {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub pcm: Vec<f32>,
    pub sample_rate: f32,
    pub channels: usize,
    pub base_midi: u8,
    pub slices: Vec<(f32, f32)>,
    pub syllables: Vec<String>,
    pub pre_pitched: bool,
}

impl VoiceSynthOutput {
    #[must_use]
    pub const fn len(&self) -> usize {
        self.left.len()
    }
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.left.is_empty()
    }
}

impl From<VoiceSynthOutput> for SynthesizedVocal {
    fn from(out: VoiceSynthOutput) -> Self {
        Self {
            pcm: out.pcm,
            sample_rate: out.sample_rate,
            channels: out.channels,
            base_midi: out.base_midi,
            slices: out.slices,
            syllables: out.syllables,
        }
    }
}

/// Splits a lyric string (or single bar line) into syllable tokens (`-` splits words, `_` melisma).
#[must_use]
pub fn parse_lyric_syllables(lyric: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for word in lyric.split_whitespace() {
        if word == "_" {
            tokens.push(String::from("_"));
            continue;
        }
        for part in word.split('-') {
            let trimmed = part
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '\'' && c != '#');
            if trimmed == "_" {
                tokens.push(String::from("_"));
            } else if !trimmed.is_empty() {
                tokens.push(String::from(trimmed));
            }
        }
    }
    tokens
}

/// Estimates the relative natural spoken duration weight of a syllable in English speech.
#[must_use]
pub fn syllable_spoken_duration_weight(syl: &str, idx: usize, count: usize) -> f32 {
    phonology::syllable_spoken_duration_weight(syl, idx, count)
}

pub(crate) fn zero_phase_one_pole_lp(input: &[f32], cutoff_hz: f32, sr: f32) -> Vec<f32> {
    let alpha = 1.0 - libm::expf(-core::f32::consts::TAU * cutoff_hz / sr.max(8_000.0));
    let mut out = input.to_vec();
    let mut st = 0.0f32;
    for s in &mut out {
        st += alpha * (*s - st);
        *s = st;
    }
    st = 0.0f32;
    for s in out.iter_mut().rev() {
        st += alpha * (*s - st);
        *s = st;
    }
    out
}

/// Computes a smooth non-nasal open-vowel amplitude envelope (`320–2800 Hz` oral formants `F1+F2`
/// gated against `< 320 Hz` nasal murmur / voice-bar occlusion and `> 2800 Hz` sibilants)
/// alongside the `420 Hz` low-passed signal for YIN F0 tracking.
pub(super) fn compute_open_vowel_envelope(mono: &[f32], sr: f32) -> (Vec<f32>, Vec<f32>) {
    let lp320 = zero_phase_one_pole_lp(mono, 320.0, sr);
    let lp420 = zero_phase_one_pole_lp(mono, 420.0, sr);
    let lp700 = zero_phase_one_pole_lp(mono, 700.0, sr);
    let lp2800 = zero_phase_one_pole_lp(mono, 2800.0, sr);

    let f0_abs: Vec<f32> = lp320.iter().map(|&x| x.abs()).collect();
    let f12_abs: Vec<f32> = lp2800
        .iter()
        .zip(lp320.iter())
        .map(|(&h, &l)| (h - l).abs())
        .collect();
    let up_abs: Vec<f32> = lp2800
        .iter()
        .zip(lp700.iter())
        .map(|(&h, &l)| (h - l).abs())
        .collect();
    let hf_abs: Vec<f32> = mono
        .iter()
        .zip(lp2800.iter())
        .map(|(&s, &l)| (s - l).abs())
        .collect();

    let f0_env = zero_phase_one_pole_lp(&f0_abs, 45.0, sr);
    let f12_env = zero_phase_one_pole_lp(&f12_abs, 45.0, sr);
    let up_env = zero_phase_one_pole_lp(&up_abs, 45.0, sr);
    let hf_env = zero_phase_one_pole_lp(&hf_abs, 45.0, sr);

    let mut venv = Vec::with_capacity(mono.len());
    for i in 0..mono.len() {
        let f0 = f0_env[i];
        let f12 = f12_env[i];
        let up = up_env[i];
        let hf = hf_env[i];
        let r_oral = ((3.4 * up + 1.15 * f12) / f0.max(1e-6) - 0.45).clamp(0.0, 1.0);
        let r_sib = (1.9 * (f12 + 0.45 * f0) / hf.max(1e-6)).clamp(0.0, 1.0);
        venv.push((f12 + 0.35 * up) * r_oral * r_oral * r_sib);
    }
    (venv, lp420)
}

/// Segments mono speech `mono` into syllable `(start_sample, end_sample)` slices via global
/// dynamic programming over phonological duration priors, open-vowel valleys, and onset cues.
#[must_use]
pub fn slice_speech_for_syllables(
    mono: &[f32],
    sr: f32,
    syllables: &[&str],
) -> Vec<(usize, usize)> {
    phonology::align_speech_to_syllables(mono, sr, syllables)
}

/// Segments mono speech `mono` into `syllable_count` `(start_sample, end_sample)` slices.
#[must_use]
pub fn slice_speech_into_n_syllables(
    mono: &[f32],
    sr: f32,
    syllable_count: usize,
) -> Vec<(usize, usize)> {
    let empty_syls = vec!["la"; syllable_count.max(1)];
    slice_speech_for_syllables(mono, sr, &empty_syls)
}

pub(in crate::dsp::vocal_synth) fn is_pure_vowel_symbol(token: &str) -> bool {
    matches!(
        token
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str(),
        "aah" | "ah" | "ooh" | "oo" | "eh" | "ee" | "oh"
    )
}

const VIBRATO_EXPRESSIVE_MIN_ST: f32 = 0.03;
const VIBRATO_EXPRESSIVE_SPAN_ST: f32 = 0.22;
const MIN_GLIDE_ACTIVE_SEC: f32 = 1.0e-4;
const MIN_GLIDE_START_HZ: f32 = 20.0;
const SEMITONES_PER_OCTAVE_F32: f32 = 12.0;
const GLIDE_OVERSHOOT_FRAC: f32 = 0.04;
const GLIDE_MAX_OVERSHOOT_ST: f32 = 0.10;
const PHRASE_SCOOP_DUR_SEC: f32 = 0.038;
const PHRASE_SCOOP_MIN_NOTE_SEC: f32 = 0.40;
const PHRASE_SCOOP_DEPTH_ST: f32 = -0.14;
const VIBRATO_MIN_NOTE_SEC: f32 = 0.34;
const VIBRATO_DELAY_SEC: f32 = 0.14;
const VIBRATO_BLOOM_SEC: f32 = 0.16;
const VIBRATO_RATE_HZ: f32 = 5.38;
const VIBRATO_FM_DEPTH_RAD: f32 = 0.22;
const VIBRATO_FM_RATE_HZ: f32 = 1.15;
const VIBRATO_MICRO_DRIFT_ST: f32 = 0.015;
const VIBRATO_MICRO_DRIFT_HZ: f32 = 1.35;
const VIBRATO_SHIMMER_MIN_ST: f32 = 0.02;
const VIBRATO_SHIMMER_SCALE: f32 = 1.10;
const VIBRATO_SHIMMER_MAX_DB: f32 = 0.28;
const MELISMA_GLIDE_VIB_FLOOR: f32 = 0.55;
const MIN_SUNG_F0_HZ: f32 = 30.0;
const MAX_SUNG_F0_HZ: f32 = 2_200.0;
const NYQUIST_SUNG_F0_FRAC: f32 = 0.42;

#[derive(Clone, Copy)]
pub(crate) struct SingingF0Params {
    pub local_sec: f32,
    pub note_dur_sec: f32,
    pub vib_offset_sec: f32,
    pub start_hz: f32,
    pub target_hz: f32,
    pub glide_dur_sec: f32,
    pub vibrato_st: f32,
    pub sr: f32,
}

#[inline]
#[must_use]
pub(crate) fn compute_singing_f0_and_shimmer(p: &SingingF0Params) -> (f32, f32) {
    let expressive_scale =
        ((p.vibrato_st - VIBRATO_EXPRESSIVE_MIN_ST) / VIBRATO_EXPRESSIVE_SPAN_ST).clamp(0.0, 1.0);
    let has_pitch_change = (p.target_hz - p.start_hz).abs() > 0.5;
    let inst_base_hz = if p.glide_dur_sec > MIN_GLIDE_ACTIVE_SEC
        && p.local_sec < p.glide_dur_sec
        && has_pitch_change
    {
        let u = (p.local_sec / p.glide_dur_sec).clamp(0.0, 1.0);
        let interval_st = SEMITONES_PER_OCTAVE_F32
            * libm::log2f(p.target_hz / p.start_hz.max(MIN_GLIDE_START_HZ));
        let smooth_u = 0.5 * (1.0 - libm::cosf(u * core::f32::consts::PI));
        let overshoot_st = (interval_st * GLIDE_OVERSHOOT_FRAC)
            .clamp(-GLIDE_MAX_OVERSHOOT_ST, GLIDE_MAX_OVERSHOOT_ST)
            * expressive_scale
            * libm::sinf(u * core::f32::consts::PI);
        p.start_hz * crate::fast_math::semitone_ratio(interval_st * smooth_u + overshoot_st)
    } else if p.glide_dur_sec <= MIN_GLIDE_ACTIVE_SEC
        && p.vib_offset_sec <= 0.0
        && expressive_scale > 0.0
        && p.note_dur_sec >= PHRASE_SCOOP_MIN_NOTE_SEC
        && p.local_sec < PHRASE_SCOOP_DUR_SEC
    {
        let u = (p.local_sec / PHRASE_SCOOP_DUR_SEC).clamp(0.0, 1.0);
        let scoop_st = PHRASE_SCOOP_DEPTH_ST
            * expressive_scale
            * f32::midpoint(1.0, libm::cosf(u * core::f32::consts::PI));
        p.target_hz * crate::fast_math::semitone_ratio(scoop_st)
    } else {
        p.target_hz
    };

    let vib_time = p.local_sec + p.vib_offset_sec;
    let total_dur = p.note_dur_sec + p.vib_offset_sec;
    let base_bloom = if total_dur >= VIBRATO_MIN_NOTE_SEC {
        let u = ((vib_time - VIBRATO_DELAY_SEC) / VIBRATO_BLOOM_SEC).clamp(0.0, 1.0);
        0.5 * (1.0 - libm::cosf(core::f32::consts::PI * u))
    } else {
        0.0
    };
    let glide_duck = if p.vib_offset_sec > 0.0
        && has_pitch_change
        && p.glide_dur_sec > MIN_GLIDE_ACTIVE_SEC
        && p.local_sec < p.glide_dur_sec
    {
        let u = (p.local_sec / p.glide_dur_sec).clamp(0.0, 1.0);
        MELISMA_GLIDE_VIB_FLOOR + (1.0 - MELISMA_GLIDE_VIB_FLOOR) * u
    } else {
        1.0
    };
    let vib_env = base_bloom * glide_duck;
    let t_vib = vib_time - VIBRATO_DELAY_SEC;
    let vib_phase = core::f32::consts::TAU * VIBRATO_RATE_HZ * t_vib
        + VIBRATO_FM_DEPTH_RAD * libm::sinf(core::f32::consts::TAU * VIBRATO_FM_RATE_HZ * t_vib);
    let vib_sin = libm::sinf(vib_phase);
    let drift_st = VIBRATO_MICRO_DRIFT_ST
        * expressive_scale
        * vib_env
        * libm::sinf(core::f32::consts::TAU * VIBRATO_MICRO_DRIFT_HZ * vib_time);
    let vib_mod_st = p.vibrato_st * vib_env * vib_sin + drift_st;
    let max_f0 = (NYQUIST_SUNG_F0_FRAC * p.sr.max(8_000.0)).min(MAX_SUNG_F0_HZ);
    let f0_hz =
        (inst_base_hz * crate::fast_math::semitone_ratio(vib_mod_st)).clamp(MIN_SUNG_F0_HZ, max_f0);
    let shimmer_db = if p.vibrato_st > VIBRATO_SHIMMER_MIN_ST {
        (p.vibrato_st * VIBRATO_SHIMMER_SCALE).min(VIBRATO_SHIMMER_MAX_DB) * vib_env * vib_sin
    } else {
        0.0
    };
    (f0_hz, shimmer_db)
}

#[cfg(feature = "std")]
const MAX_SUNG_PHRASE_CACHE_ENTRIES: usize = 64;
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;
const CACHE_OPTION_NONE_TAG: u8 = 0;
const CACHE_OPTION_SOME_TAG: u8 = 1;

#[cfg(feature = "std")]
type SungPhraseCacheStore = (
    hashbrown::HashMap<u64, VoiceSynthOutput>,
    alloc::collections::VecDeque<u64>,
);

#[cfg(feature = "std")]
static SUNG_PHRASE_CACHE: std::sync::OnceLock<std::sync::Mutex<SungPhraseCacheStore>> =
    std::sync::OnceLock::new();

fn fnv1a_mix_bytes(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(FNV1A_PRIME);
    }
}

fn fnv1a_mix_framed_str(hash: &mut u64, value: &str) {
    fnv1a_mix_bytes(hash, &(value.len() as u64).to_le_bytes());
    fnv1a_mix_bytes(hash, value.as_bytes());
}

impl VoiceSynthConfig {
    /// Computes an exhaustive 64-bit FNV-1a content fingerprint across all 12 [`VoiceSynthConfig`]
    /// fields plus the active neural checkpoint/backend state (under `std`).
    #[must_use]
    pub fn content_fingerprint(&self) -> u64 {
        let Self {
            voice,
            model,
            ref vowel,
            vibrato_depth,
            breathiness,
            formant_shift,
            ref text,
            sample_rate,
            base_midi,
            syllable_duration_secs,
            formant_shift_semitones,
            breathiness_override,
        } = *self;
        let mut hash = FNV1A_OFFSET_BASIS;
        fnv1a_mix_framed_str(&mut hash, voice.as_str());
        fnv1a_mix_framed_str(&mut hash, model.as_str());
        #[cfg(feature = "std")]
        {
            let backend_fp = super::neural_models::active_neural_backend_cache_fingerprint(model);
            fnv1a_mix_bytes(&mut hash, &backend_fp.to_le_bytes());
        }
        fnv1a_mix_bytes(&mut hash, &[base_midi]);
        fnv1a_mix_bytes(&mut hash, &formant_shift.to_bits().to_le_bytes());
        fnv1a_mix_bytes(&mut hash, &formant_shift_semitones.to_bits().to_le_bytes());
        fnv1a_mix_bytes(&mut hash, &breathiness.to_bits().to_le_bytes());
        match breathiness_override {
            Some(ovr) => {
                fnv1a_mix_bytes(&mut hash, &[CACHE_OPTION_SOME_TAG]);
                fnv1a_mix_bytes(&mut hash, &ovr.to_bits().to_le_bytes());
            }
            None => fnv1a_mix_bytes(&mut hash, &[CACHE_OPTION_NONE_TAG]),
        }
        fnv1a_mix_bytes(&mut hash, &vibrato_depth.to_bits().to_le_bytes());
        fnv1a_mix_bytes(&mut hash, &syllable_duration_secs.to_bits().to_le_bytes());
        fnv1a_mix_bytes(&mut hash, &sample_rate.to_bits().to_le_bytes());
        match vowel.as_deref() {
            Some(vowel_str) => {
                fnv1a_mix_bytes(&mut hash, &[CACHE_OPTION_SOME_TAG]);
                fnv1a_mix_framed_str(&mut hash, vowel_str);
            }
            None => fnv1a_mix_bytes(&mut hash, &[CACHE_OPTION_NONE_TAG]),
        }
        fnv1a_mix_framed_str(&mut hash, text);
        hash
    }
}

#[cfg(feature = "std")]
fn compute_sung_phrase_cache_hash(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    total_frames: usize,
    sr: f32,
) -> u64 {
    let mut hash = config.content_fingerprint();
    fnv1a_mix_bytes(&mut hash, &(total_frames as u64).to_le_bytes());
    fnv1a_mix_bytes(&mut hash, &sr.to_bits().to_le_bytes());
    fnv1a_mix_bytes(&mut hash, &(notes.len() as u64).to_le_bytes());
    for SungSyllableNote {
        text: note_text,
        midi_note,
        start_sec,
        duration_sec,
        velocity,
    } in notes
    {
        fnv1a_mix_framed_str(&mut hash, note_text);
        fnv1a_mix_bytes(&mut hash, &[*midi_note]);
        fnv1a_mix_bytes(&mut hash, &start_sec.to_bits().to_le_bytes());
        fnv1a_mix_bytes(&mut hash, &duration_sec.to_bits().to_le_bytes());
        fnv1a_mix_bytes(&mut hash, &velocity.to_bits().to_le_bytes());
    }
    hash
}

/// Hard 60-second `@ 192 kHz` output-frame ceiling preventing unbounded allocation on huge inputs.
const MAX_SUNG_PHRASE_FRAMES: usize = 192_000 * 60;

/// Synthesizes a complete stereo [`VoiceSynthOutput`] for a sequence of [`SungSyllableNote`]s.
#[must_use]
pub fn synthesize_sung_phrase(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    total_duration_sec: f32,
    sample_rate: f32,
) -> VoiceSynthOutput {
    let sr = if sample_rate.is_finite() && sample_rate > 1_000.0 {
        sample_rate
    } else if config.sample_rate.is_finite() && config.sample_rate > 1_000.0 {
        config.sample_rate
    } else {
        DEFAULT_VOCAL_SAMPLE_RATE
    };
    let safe_dur = if total_duration_sec.is_finite() {
        total_duration_sec.max(0.0)
    } else {
        0.0
    };
    let raw_frames = MissingFloatExt::ceil(safe_dur * sr);
    let total_frames = if !raw_frames.is_finite() || raw_frames <= 0.0 {
        0
    } else if raw_frames >= MAX_SUNG_PHRASE_FRAMES as f32 {
        MAX_SUNG_PHRASE_FRAMES
    } else {
        (raw_frames as usize).min(MAX_SUNG_PHRASE_FRAMES)
    };
    let mut left = vec![0.0f32; total_frames];
    let mut right = vec![0.0f32; total_frames];
    let mut slices = Vec::with_capacity(notes.len());
    let mut syllables = Vec::with_capacity(notes.len());
    if total_frames == 0 || notes.is_empty() {
        return VoiceSynthOutput {
            left,
            right,
            pcm: Vec::new(),
            sample_rate: sr,
            channels: 2,
            base_midi: config.base_midi,
            slices,
            syllables,
            pre_pitched: true,
        };
    }

    #[cfg(feature = "std")]
    let phrase_hash = compute_sung_phrase_cache_hash(config, notes, total_frames, sr);
    #[cfg(feature = "std")]
    match SUNG_PHRASE_CACHE
        .get_or_init(|| {
            std::sync::Mutex::new((
                hashbrown::HashMap::new(),
                alloc::collections::VecDeque::new(),
            ))
        })
        .lock()
    {
        Ok(store) => {
            if let Some(cached) = store.0.get(&phrase_hash) {
                return cached.clone();
            }
        }
        Err(poison_err) => {
            crate::logging::warn!("SUNG_PHRASE_CACHE mutex poisoned on read: {poison_err}");
        }
    }

    #[cfg(feature = "std")]
    let rendered_by_rvq = (config.model == VoiceSynthModel::FerrisLmRvq
        || (config.model == VoiceSynthModel::FerrisLm
            && super::neural_models::should_prefer_rvq_for_flm()))
        && super::neural_models::try_render_notes_with_ferrislm_rvq(
            config,
            notes,
            sr,
            (&mut left[..], &mut right[..]),
            (&mut slices, &mut syllables),
        );
    #[cfg(not(feature = "std"))]
    let rendered_by_rvq = false;

    #[cfg(feature = "std")]
    let mut used_neural_backend = rendered_by_rvq;
    if !rendered_by_rvq {
        #[cfg(feature = "std")]
        let flm_syllable_audio = matches!(
            config.model,
            VoiceSynthModel::FerrisLm | VoiceSynthModel::PocketTts | VoiceSynthModel::NeuralTts
        )
        .then(|| try_prepare_ferrislm_syllable_slices(config, notes, sr))
        .flatten();
        #[cfg(not(feature = "std"))]
        let flm_syllable_audio: Option<Vec<Vec<f32>>> = None;

        if let Some(ref raw_slices) = flm_syllable_audio {
            #[cfg(feature = "std")]
            {
                used_neural_backend = true;
            }
            render_notes_with_ferrislm_td_psola(
                config,
                notes,
                raw_slices,
                sr,
                (&mut left[..], &mut right[..]),
                (&mut slices, &mut syllables),
            );
        } else {
            #[cfg(feature = "std")]
            if config.model != VoiceSynthModel::Formant {
                crate::logging::debug!(
                    "Voice(model: {:?}) neural backend unavailable; rendering fallback without caching",
                    config.model
                );
            }
            render_notes_with_formant_engine(
                config,
                notes,
                sr,
                &mut left,
                &mut right,
                &mut slices,
                &mut syllables,
            );
        }
    }
    let mut pcm = Vec::with_capacity(total_frames * 2);
    for i in 0..total_frames {
        pcm.push(left[i]);
        pcm.push(right[i]);
    }
    let output = VoiceSynthOutput {
        left,
        right,
        pcm,
        sample_rate: sr,
        channels: 2,
        base_midi: notes.first().map_or(config.base_midi, |n| n.midi_note),
        slices,
        syllables,
        pre_pitched: true,
    };
    #[cfg(feature = "std")]
    if config.model == VoiceSynthModel::Formant || used_neural_backend {
        match SUNG_PHRASE_CACHE
            .get_or_init(|| {
                std::sync::Mutex::new((
                    hashbrown::HashMap::new(),
                    alloc::collections::VecDeque::new(),
                ))
            })
            .lock()
        {
            Ok(mut store) => {
                if !store.0.contains_key(&phrase_hash) {
                    while store.0.len() >= MAX_SUNG_PHRASE_CACHE_ENTRIES {
                        let Some(oldest) = store.1.pop_front() else {
                            break;
                        };
                        store.0.remove(&oldest);
                    }
                    store.1.push_back(phrase_hash);
                }
                store.0.insert(phrase_hash, output.clone());
            }
            Err(poison_err) => {
                crate::logging::warn!("SUNG_PHRASE_CACHE mutex poisoned on write: {poison_err}");
            }
        }
    }
    output
}

pub(crate) fn effective_tract_scale(config: &VoiceSynthConfig) -> f32 {
    let shift_st = if config.formant_shift.abs() > 1e-4 {
        config.formant_shift
    } else {
        config.formant_shift_semitones
    };
    config.voice.formant_scale() * crate::fast_math::semitone_ratio(shift_st)
}

#[cfg(test)]
mod tests {
    use super::{
        td_psola::{TdPsolaSyllableParams, td_psola_single_pass_syllable},
        *,
    };
    use crate::pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin};

    #[test]
    fn test_parse_lyric_syllables_splits_words_hyphens_and_preserves_melisma() {
        assert_eq!(
            parse_lyric_syllables("Walk-ing through the ne-on rain _"),
            vec!["Walk", "ing", "through", "the", "ne", "on", "rain", "_"]
        );
    }

    #[test]
    fn test_synthesize_sung_phrase_four_note_pitch_accuracy_within_15_cents() {
        let sr = 44_100.0f32;
        let specs = [
            ("Walk", 53u8, 0.0f32, 174.614f32),
            ("ing", 56, 0.45, 207.652),
            ("through", 60, 0.90, 261.626),
            ("rain", 58, 1.35, 233.082),
        ];
        let notes: Vec<SungSyllableNote> = specs
            .iter()
            .map(|&(text, midi_note, start_sec, _)| SungSyllableNote {
                text: String::from(text),
                midi_note,
                start_sec,
                duration_sec: 0.45,
                velocity: 0.9,
            })
            .collect();
        let output = synthesize_sung_phrase(&VoiceSynthConfig::default(), &notes, 1.80, sr);
        let expected_frames = (1.80f32 * sr).ceil() as usize;
        assert_eq!(output.len(), expected_frames);
        assert_eq!(output.pcm.len(), expected_frames * 2);
        for (note, &(_, _, _, target_hz)) in notes.iter().zip(&specs) {
            let win_start = ((note.start_sec + 0.08) * sr) as usize;
            let win_end = ((note.start_sec + note.duration_sec - 0.06) * sr) as usize;
            let seg = &output.left[win_start..win_end];
            let rms = (seg.iter().map(|&s| s * s).sum::<f32>() / seg.len() as f32).sqrt();
            assert!(rms > 0.05, "Expected audible sung vowel for {}", note.text);
            let detected = detect_pitch_yin(seg, sr, 70.0, 600.0, DEFAULT_YIN_THRESHOLD)
                .expect("YIN should detect sung syllable pitch");
            let cents_err = (1200.0 * libm::log2f(detected / target_hz)).abs();
            assert!(
                cents_err <= 15.0,
                "Syllable '{}' expected {target_hz:.2} Hz, got {detected:.2} Hz ({cents_err:.2} cents)",
                note.text
            );
        }
    }

    #[test]
    fn test_td_psola_single_pass_locks_drifting_speech_to_target_pitch() {
        let sr = 44_100.0f32;
        let src_len = (0.32 * sr) as usize;
        let mut phase = 0.0f32;
        let spoken: Vec<f32> = (0..src_len)
            .map(|i| {
                let f0 = 235.0 - 70.0 * (i as f32 / src_len as f32);
                phase = (phase + f0 / sr).rem_euclid(1.0);
                rosenberg_glottal_pulse(phase) * 0.6
            })
            .collect();
        let target_hz = 261.6256f32;
        let rendered = td_psola_single_pass_syllable(&TdPsolaSyllableParams {
            src_slice: &spoken,
            syllable_text: "rain",
            is_melisma: false,
            dst_frames: (0.50 * sr) as usize,
            sr,
            start_hz: target_hz,
            target_hz,
            glide_dur_sec: 0.0,
            vibrato_st: 0.04,
            tract_scale: 1.0,
            velocity_gain: 0.9,
        });
        let vowel_seg = &rendered[(0.08 * sr) as usize..(0.42 * sr) as usize];
        let detected = detect_pitch_yin(vowel_seg, sr, 70.0, 600.0, DEFAULT_YIN_THRESHOLD)
            .expect("YIN should detect pitch of TD-PSOLA sung syllable");
        let cents_err = (1200.0 * libm::log2f(detected / target_hz)).abs();
        assert!(
            cents_err <= 15.0,
            "got {detected:.2} Hz ({cents_err:.2} cents)"
        );
    }

    #[test]
    fn test_synthesize_sung_phrase_in_memory_cache_returns_identical_output() {
        let sr = 44_100.0f32;
        let config = VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::Formant,
            vowel: Some(String::from("aah")),
            ..VoiceSynthConfig::default()
        };
        let notes = vec![
            SungSyllableNote {
                text: String::from("Mid"),
                midi_note: 60,
                start_sec: 0.0,
                duration_sec: 0.45,
                velocity: 0.9,
            },
            SungSyllableNote {
                text: String::from("night"),
                midi_note: 63,
                start_sec: 0.45,
                duration_sec: 0.45,
                velocity: 0.85,
            },
        ];
        let first = synthesize_sung_phrase(&config, &notes, 0.90, sr);
        let second = synthesize_sung_phrase(&config, &notes, 0.90, sr);
        assert_ne!(first.pcm.len(), 0);
        assert_eq!(first.pcm.len(), second.pcm.len());
        for (a, b) in first.pcm.iter().zip(second.pcm.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
        assert_eq!(first.slices, second.slices);
        assert_eq!(first.syllables, second.syllables);
        #[cfg(feature = "std")]
        {
            let expected_hash =
                compute_sung_phrase_cache_hash(&config, &notes, first.left.len(), sr);
            let mut syl_dur_config = config.clone();
            syl_dur_config.syllable_duration_secs = 0.64;
            assert_ne!(
                expected_hash,
                compute_sung_phrase_cache_hash(&syl_dur_config, &notes, first.left.len(), sr),
                "syllable_duration_secs must participate in compute_sung_phrase_cache_hash"
            );
            let mut breath_ovr_config = config;
            breath_ovr_config.breathiness_override = Some(0.42);
            assert_ne!(
                expected_hash,
                compute_sung_phrase_cache_hash(&breath_ovr_config, &notes, first.left.len(), sr),
                "breathiness_override must participate in compute_sung_phrase_cache_hash"
            );
            let has_hash = SUNG_PHRASE_CACHE
                .get()
                .expect("SUNG_PHRASE_CACHE should be initialized")
                .lock()
                .expect("SUNG_PHRASE_CACHE lock should succeed")
                .0
                .contains_key(&expected_hash);
            assert!(
                has_hash,
                "Expected SUNG_PHRASE_CACHE to contain phrase_hash {expected_hash:016x}"
            );
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_trim_speech_preserves_leading_and_internal_unvoiced_fricatives() {
        let sr = 24_000.0_f32;
        let warmup_len = (0.700 * sr) as usize;
        let fric_lead_len = (0.075 * sr) as usize;
        let vow1_len = (0.220 * sr) as usize;
        let fric_mid_len = (0.080 * sr) as usize;
        let vow2_len = (0.240 * sr) as usize;

        let mut mono =
            Vec::with_capacity(warmup_len + fric_lead_len + vow1_len + fric_mid_len + vow2_len);
        for i in 0..warmup_len {
            let t = (i as f32) / sr;
            mono.push(
                0.0022 * libm::sinf(core::f32::consts::TAU * 3_400.0 * t)
                    + 0.0014 * libm::sinf(core::f32::consts::TAU * 420.0 * t),
            );
        }
        for i in 0..fric_lead_len {
            let t = (i as f32) / sr;
            mono.push(0.0074 * libm::sinf(core::f32::consts::TAU * 5_200.0 * t));
        }
        for i in 0..vow1_len {
            let t = (i as f32) / sr;
            let env = libm::sinf(core::f32::consts::PI * (i as f32) / (vow1_len as f32));
            mono.push(0.24 * env * libm::sinf(core::f32::consts::TAU * 220.0 * t));
        }
        for i in 0..fric_mid_len {
            let t = (i as f32) / sr;
            mono.push(0.0068 * libm::sinf(core::f32::consts::TAU * 4_800.0 * t));
        }
        for i in 0..vow2_len {
            let t = (i as f32) / sr;
            let env = libm::sinf(core::f32::consts::PI * (i as f32) / (vow2_len as f32));
            mono.push(0.24 * env * libm::sinf(core::f32::consts::TAU * 220.0 * t));
        }

        let trimmed = trim_speech_active_window(&mono, sr);
        let expected_active_len = fric_lead_len + vow1_len + fric_mid_len + vow2_len;
        assert!(
            trimmed.len() >= expected_active_len,
            "trim_speech_active_window chopped leading /f/ or internal /fl/ fricative: trimmed={} < expected_active={expected_active_len}",
            trimmed.len()
        );
        assert!(
            trimmed.len() <= expected_active_len + (0.14 * sr) as usize,
            "trim_speech_active_window failed to strip 700 ms warmup hiss: trimmed={}",
            trimmed.len()
        );
    }

    #[test]
    fn test_formant_engine_handles_non_finite_and_low_sample_rates_without_panic() {
        let base_note = SungSyllableNote {
            text: String::from("stay"),
            midi_note: 64,
            start_sec: 0.0,
            duration_sec: 0.25,
            velocity: 0.9,
        };
        for sr in [0.0_f32, -44_100.0, 100.0, f32::NAN, f32::INFINITY] {
            let cfg = VoiceSynthConfig {
                model: VoiceSynthModel::Formant,
                sample_rate: sr,
                vibrato_depth: f32::NAN,
                breathiness: f32::INFINITY,
                formant_shift: f32::NAN,
                ..VoiceSynthConfig::default()
            };
            let out = synthesize_sung_phrase(&cfg, core::slice::from_ref(&base_note), 0.35, sr);
            assert!(
                out.left.iter().chain(&out.right).all(|s| s.is_finite()),
                "non-finite output on sample_rate={sr}"
            );
            let mut left = vec![0.0_f32; 64];
            let mut right = vec![0.0_f32; 64];
            let mut slices = Vec::new();
            let mut syllables = Vec::new();
            render_notes_with_formant_engine(
                &cfg,
                core::slice::from_ref(&base_note),
                sr,
                &mut left,
                &mut right,
                &mut slices,
                &mut syllables,
            );
            assert!(left.iter().chain(&right).all(|s| s.is_finite()));
        }
        let nan_note = SungSyllableNote {
            text: String::from("fire"),
            midi_note: 67,
            start_sec: f32::NAN,
            duration_sec: f32::NAN,
            velocity: f32::NAN,
        };
        let cfg = VoiceSynthConfig {
            model: VoiceSynthModel::Formant,
            ..VoiceSynthConfig::default()
        };
        let out = synthesize_sung_phrase(&cfg, &[base_note, nan_note], 0.6, 44_100.0);
        assert!(out.left.iter().chain(&out.right).all(|s| s.is_finite()));
    }
}
