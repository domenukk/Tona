//! Multi-stem separation and bar-aligned reference audio comparator (`drums`, `bass`, `lead`, `pads`).
//!
//! Provides:
//! - Optional ONNX-backed stem separation (`tract-onnx` feature)
//! - Zero-latency multi-channel DSP stem separation ([`crate::stem_separation::separate_stems_dsp`], [`crate::stem_separation::separate_functional_stems`])
//! - Constant-Q Goertzel pitch-class chroma, 10-band ISO octave spectral profiling, and bar-aligned
//!   multi-stem reference comparison ([`crate::stem_separation::compare_master_buffers_by_bar`],
//!   [`crate::stem_separation::compare_master_buffers_by_bar_with_config`], [`crate::stem_separation::compare_master_buffers_by_windows`]) verified
//!   against independent analytical signals so no common-mode synthesis bug in [`crate`] can mask itself.

mod comparison;
#[cfg(test)]
mod tests;
mod types;

use alloc::vec::Vec;
use core::f32::consts::TAU;

pub use comparison::{
    compare_master_buffers_by_bar, compare_master_buffers_by_bar_with_config,
    compare_master_buffers_by_bar_with_options, compare_master_buffers_by_windows,
    compute_iso_octave_band_levels_db,
};
use serde::{Deserialize, Serialize};
#[cfg(feature = "tract-onnx")]
use tract_onnx::prelude::*;
pub use types::{
    ACTIVE_LEAD_BAR_REL_GATE_DB, ACTIVE_STEM_ABS_FLOOR_DB, ACTIVE_STEM_REL_GATE_DB,
    ACTIVE_STEP_REL_GATE_DB, BarSampleWindow, BarStemComparison, DEFAULT_COMPARE_BPM,
    DEFAULT_MAX_SXS_WINDOWS, DEFAULT_SXS_WINDOW_BARS, EIGHTH_NOTES_PER_BEAT,
    GEN_LEAD_DROP_LIMIT_DB, ISO_OCTAVE_BAND_COUNT, ISO_OCTAVE_CENTERS_HZ, MAX_BEATS_PER_BAR,
    MIN_BEATS_PER_BAR, MIN_COMPARE_BPM, MIN_SUBSTEP_CQT_SAMPLES, SXS_LABEL_ANCHOR_PREFIX,
    SXS_LABEL_LOWEST_SCORING, StemCompareConfig, StemComparisonReport, SuggestedSxsWindow,
};

use crate::dsp::{
    biquad::{BiquadCoeffs, Df2tBiquadState},
    filter::BUTTERWORTH_Q,
};

/// Default sample rate in Hz when none is supplied to legacy [`separate_stems_dsp`].
pub const DEFAULT_STEM_SAMPLE_RATE_HZ: f32 = 44100.0;
/// Minimum sanitized sample rate in Hz for DSP stem analysis.
pub const MIN_ANALYSIS_SAMPLE_RATE_HZ: f32 = 8000.0;
/// Number of semitone pitch classes per octave.
pub const PITCH_CLASS_COUNT: usize = 12;
/// Beats per standard 4/4 bar.
pub const BEATS_PER_BAR: f64 = 4.0;
/// Seconds per minute.
pub const SECONDS_PER_MINUTE: f64 = 60.0;
/// Minimum samples required in a bar window to perform comparison.
pub const MIN_BAR_WINDOW_SAMPLES: usize = 1024;
/// Minimum Constant-Q window length in samples for high notes.
pub const MIN_CQT_WINDOW_SAMPLES: usize = 1024;
/// Maximum Constant-Q window length in samples for low bass notes (~0.37s @ 44.1 kHz, ~2.7 Hz bin width).
pub const MAX_CQT_WINDOW_SAMPLES: usize = 16384;
/// Constant-Q quality factor (`f / bw ~= 17.0`, giving ~1/3-semitone selectivity across all octaves).
pub const CONSTANT_Q_FACTOR: f32 = 17.0;
/// Maximum number of CQT windows averaged per bar per MIDI pitch.
pub const MAX_CQT_WINDOWS_PER_BAR: usize = 6;
/// Concert A4 reference frequency in Hz.
pub const CONCERT_A4_HZ: f32 = 440.0;
/// Concert A4 MIDI note number.
pub const CONCERT_A4_MIDI: f32 = 69.0;
/// Semitones per octave as `f32`.
pub const SEMITONES_PER_OCTAVE_F32: f32 = 12.0;

/// Lowest MIDI note for bass chroma evaluation (`E1 = 28`, ~41.2 Hz).
pub const BASS_MIDI_MIN: i32 = 28;
/// Highest MIDI note for bass chroma evaluation (`G#3 = 56`, ~207.7 Hz).
pub const BASS_MIDI_MAX: i32 = 56;
/// Lowest MIDI note for full harmonic chroma evaluation (`E2 = 40`, ~82.4 Hz).
pub const HARM_MIDI_MIN: i32 = 40;
/// Highest MIDI note for full harmonic chroma evaluation (`C6 = 84`, ~1046.5 Hz).
pub const HARM_MIDI_MAX: i32 = 84;
/// Lowest MIDI note for lead chroma evaluation (`F#4 = 66`, ~370.0 Hz).
pub const LEAD_MIDI_MIN: i32 = 66;
/// Highest MIDI note for lead chroma evaluation (`E6 = 88`, ~1318.5 Hz).
pub const LEAD_MIDI_MAX: i32 = 88;
/// Lowest MIDI note for pad chroma evaluation (`C3 = 48`, ~130.8 Hz).
pub const PAD_MIDI_MIN: i32 = 48;
/// Highest MIDI note for pad chroma evaluation (`F4 = 65`, ~349.2 Hz).
pub const PAD_MIDI_MAX: i32 = 65;

/// Bass low-pass crossover frequency in Hz.
pub const BASS_LOWPASS_CUTOFF_HZ: f32 = 220.0;
/// Upper harmonic high-pass crossover frequency in Hz.
pub const UPPER_HIGHPASS_CUTOFF_HZ: f32 = 195.0;
/// LTI crossover frequency separating mid-register pad body from upper melodic lead in Hz.
pub const LEAD_HIGHPASS_CUTOFF_HZ: f32 = 365.0;
/// Two-pole high-pass cutoff in Hz for transient onset detection (`1100 Hz`).
pub const PERC_DETECTOR_HIGHPASS_HZ: f32 = 1100.0;
/// Block duration in seconds for cycle-free RMS envelope analysis (`5 ms`).
pub const ENV_BLOCK_DURATION_SECS: f32 = 0.005;
/// Half-window radius in 5 ms blocks for percussive median filtering (`4` blocks = `±20 ms`, `45 ms` total window).
pub const PERC_MEDIAN_RADIUS_BLOCKS: usize = 4;
/// Fixed stack capacity for the percussive median window (`2 * radius + 1 = 9` blocks).
pub const PERC_MEDIAN_WINDOW_CAP: usize = 2 * PERC_MEDIAN_RADIUS_BLOCKS + 1;
/// Ratio of block RMS to local median RMS required to classify energy as a percussive transient.
pub const TRANSIENT_MEDIAN_RATIO: f32 = 1.42;

/// Weight of bar-by-bar harmonic chroma similarity in overall score.
pub const WEIGHT_HARMONIC: f32 = 0.25;
/// Weight of bar-by-bar bass stem chroma similarity in overall score.
pub const WEIGHT_BASS: f32 = 0.22;
/// Weight of bar-by-bar lead stem chroma similarity in overall score.
pub const WEIGHT_LEAD: f32 = 0.20;
/// Weight of bar-by-bar pad stem chroma similarity in overall score.
pub const WEIGHT_PAD: f32 = 0.10;
/// Weight of bar-by-bar spectral band similarity in overall score.
pub const WEIGHT_SPECTRAL: f32 = 0.13;
/// Weight of bar-by-bar drum envelope accuracy in overall score.
pub const WEIGHT_DRUMS: f32 = 0.10;

/// Tolerance in dB before drum stem level error is penalized.
pub const DRUM_ERROR_TOLERANCE_DB: f32 = 3.5;
/// Full-scale drum error span in dB used to normalize drum score.
pub const DRUM_ERROR_SPAN_DB: f32 = 18.0;
/// Per-bar penalty slope for drum level mismatch above tolerance.
pub const BAR_DRUM_PENALTY_SLOPE: f32 = 0.015;
/// Maximum number of worst bars retained in diagnostic report.
pub const MAX_WORST_BARS: usize = 10;
/// Number of octave bands used in bar spectral profile (`63 Hz .. 8000 Hz`).
pub const BAR_SPECTRAL_BAND_COUNT: usize = 8;
/// Octave band center frequencies (`63 Hz .. 8000 Hz`, excluding MP3 16 kHz rolloff).
pub const BAR_SPECTRAL_CENTERS_HZ: [f32; BAR_SPECTRAL_BAND_COUNT] =
    [63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];

/// Canonical pitch-class names (`C` through `B`).
pub const PITCH_CLASS_NAMES: [&str; PITCH_CLASS_COUNT] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
/// Sentinel string when a bar has no measurable pitch class above floor.
pub const REST_PITCH_CLASS_NAME: &str = "_";
/// Lowercase stem name for drums.
pub const STEM_NAME_DRUMS: &str = "drums";
/// Lowercase stem name for bass.
pub const STEM_NAME_BASS: &str = "bass";
/// Lowercase stem name for lead.
pub const STEM_NAME_LEAD: &str = "lead";
/// Lowercase stem name for pads.
pub const STEM_NAME_PADS: &str = "pads";

pub(crate) const EPSILON: f32 = 1e-12;
pub(crate) const DB_FLOOR: f32 = -120.0;
pub(crate) const AMP_TO_DB_SCALE: f32 = 20.0;
pub(crate) const POW_TO_DB_SCALE: f32 = 10.0;

const MIN_ENV_BLOCK_SAMPLES: usize = 32;
const HARMONIC_TRANSIENT_DUCK: f32 = 0.85;
const CQT_NYQUIST_RATIO: f32 = 0.48;
const SPECTRAL_NYQUIST_RATIO: f32 = 0.47;
const MIN_SPECTRAL_SAMPLES: usize = 256;
const THIRD_OCTAVE_PROBE_RATIOS: [f32; 3] = [0.84, 1.0, 1.19];
const PINK_POWER_FLOOR: f32 = 1e-18;
/// Minimum in-band CQT power norm (`~ -44 dBFS` sinusoid) below which a stem window is a rest,
/// preventing out-of-band filter-skirt leakage on muted stems from normalizing to unit chroma.
const MIN_CHROMA_TONAL_POWER: f32 = 2.5e-6;

/// Four-stem decomposition output (`vocals`/lead, `drums`, `bass`, `other`/pads).
#[derive(Debug, Clone, PartialEq)]
pub struct Stems {
    pub vocals: Vec<f32>,
    pub drums: Vec<f32>,
    pub bass: Vec<f32>,
    pub other: Vec<f32>,
}

/// Functional stem category separated by [`separate_functional_stems`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StemKind {
    Drums,
    Bass,
    Lead,
    Pads,
}

impl StemKind {
    /// Canonical lowercase identifier for this stem.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Drums => STEM_NAME_DRUMS,
            Self::Bass => STEM_NAME_BASS,
            Self::Lead => STEM_NAME_LEAD,
            Self::Pads => STEM_NAME_PADS,
        }
    }
}

/// Separated mono stem signals for a stereo buffer.
#[derive(Debug, Clone)]
pub struct SeparatedStems {
    pub mono_full: Vec<f32>,
    pub drums: Vec<f32>,
    pub bass: Vec<f32>,
    pub lead: Vec<f32>,
    pub pads: Vec<f32>,
}

/// Separates an interleaved audio buffer into stems using an ONNX model.
///
/// # Errors
///
/// Returns an error if the model cannot be loaded from `model_path`, if the
/// input tensor cannot be constructed, or if model inference fails.
#[cfg(feature = "tract-onnx")]
pub fn separate_stems(
    model_path: &str,
    input_audio: &[f32],
    channels: usize,
) -> TractResult<Stems> {
    let ch = channels.max(1);
    let frames = input_audio.len() / ch;
    let model = tract_onnx::onnx()
        .model_for_path(model_path)?
        .with_input_fact(0, f32::fact([1, ch, frames]).into())?
        .into_optimized()?
        .into_runnable()?;

    let tensor = tract_ndarray::Array3::from_shape_vec(
        (1, ch, frames),
        input_audio[..frames * ch].to_vec(),
    )?
    .into_tensor();

    let result = model.run(tvec!(tensor.into()))?;

    let extract_output = |index: usize| -> TractResult<Vec<f32>> {
        if let Some(view) = result.get(index) {
            let slice = view.to_plain_array_view::<f32>()?;
            Ok(slice.iter().copied().collect())
        } else {
            Ok(alloc::vec![0.0; input_audio.len()])
        }
    };

    Ok(Stems {
        vocals: extract_output(0)?,
        drums: extract_output(1)?,
        bass: extract_output(2)?,
        other: extract_output(3)?,
    })
}

/// Separates interleaved audio into 4 stems (`vocals`/lead, `drums`, `bass`, `other`/pads)
/// using per-channel biquad crossover filters and 5 ms block-RMS median transient separation.
#[must_use]
pub fn separate_stems_dsp(input_audio: &[f32], channels: usize) -> Stems {
    let ch = channels.max(1);
    let frames = input_audio.len() / ch;
    if frames == 0 {
        return Stems {
            vocals: Vec::new(),
            drums: Vec::new(),
            bass: Vec::new(),
            other: Vec::new(),
        };
    }

    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for f in 0..frames {
        let l = input_audio[f * ch];
        let r = if ch >= 2 { input_audio[f * ch + 1] } else { l };
        left.push(l);
        right.push(r);
    }

    let sep = separate_functional_stems(&left, &right, DEFAULT_STEM_SAMPLE_RATE_HZ);
    let total_out = frames * ch;
    let mut vocals = Vec::with_capacity(total_out);
    let mut drums = Vec::with_capacity(total_out);
    let mut bass = Vec::with_capacity(total_out);
    let mut other = Vec::with_capacity(total_out);

    for f in 0..frames {
        for _ in 0..ch {
            vocals.push(sep.lead[f]);
            drums.push(sep.drums[f]);
            bass.push(sep.bass[f]);
            other.push(sep.pads[f]);
        }
    }

    Stems {
        vocals,
        drums,
        bass,
        other,
    }
}

/// Separates audio into stems using a DSP filter-bank when `tract-onnx` is disabled.
///
/// # Errors
///
/// This implementation is infallible and returns `Ok(Stems)` to match the ONNX-backed signature.
#[cfg(not(feature = "tract-onnx"))]
pub fn separate_stems(
    _model_path: &str,
    input_audio: &[f32],
    channels: usize,
) -> Result<Stems, &'static str> {
    Ok(separate_stems_dsp(input_audio, channels))
}

/// Loads an audio file and separates it into stems using an ONNX model.
///
/// # Errors
///
/// Returns an error if the file cannot be opened or decoded, if it has no
/// channels, or if the stem-separation model fails to run.
#[cfg(all(feature = "tract-onnx", feature = "symphonia-web", feature = "std"))]
pub fn separate_stems_from_file(audio_path: &str, model_path: &str) -> Result<Stems, &'static str> {
    let reader = crate::io::AudioFileReader::open(audio_path).map_err(|err| {
        crate::logging::warn!("Failed to open or decode audio file '{audio_path}': {err:?}");
        "Failed to open or decode audio file"
    })?;

    let samples = reader.read_samples();
    let channels = reader.channels as usize;
    if channels == 0 {
        return Err("Audio file has no channels");
    }

    let frames = samples.len() / channels;
    let mut deinterleaved = alloc::vec![0.0; samples.len()];
    for (i, &sample) in samples.iter().enumerate() {
        let frame = i / channels;
        let channel = i % channels;
        deinterleaved[channel * frames + frame] = sample;
    }

    separate_stems(model_path, &deinterleaved, channels).map_err(|err| {
        crate::logging::warn!("Stem separation model '{model_path}' failed: {err}");
        "Stem separation model execution failed"
    })
}

/// Computes the sliding median around `index` within `±PERC_MEDIAN_RADIUS_BLOCKS` using a
/// fixed stack buffer and `O(1)`-stack insertion sort (zero heap allocations and zero
/// `driftsort_main` stack frames on embedded `no_std` targets).
#[must_use]
pub(crate) fn sliding_median_perc(values: &[f32], index: usize) -> f32 {
    let lo = index.saturating_sub(PERC_MEDIAN_RADIUS_BLOCKS);
    let hi = (index + PERC_MEDIAN_RADIUS_BLOCKS + 1).min(values.len());
    let count = hi.saturating_sub(lo).min(PERC_MEDIAN_WINDOW_CAP);
    if count == 0 {
        return 0.0;
    }
    let mut scratch = [0.0_f32; PERC_MEDIAN_WINDOW_CAP];
    scratch[..count].copy_from_slice(&values[lo..lo + count]);
    for i in 1..count {
        let key = scratch[i];
        let mut j = i;
        while j > 0 && scratch[j - 1].total_cmp(&key).is_gt() {
            scratch[j] = scratch[j - 1];
            j -= 1;
        }
        scratch[j] = key;
    }
    scratch[count / 2]
}

/// Separates a stereo buffer into 4 functional mono stems (`drums`, `bass`, `lead`, `pads`).
///
/// Uses LTI biquad crossovers (preventing amplitude-modulation sideband leakage between
/// pads and lead) and 5 ms block-RMS median filtering for percussive transient separation.
#[must_use]
pub fn separate_functional_stems(left: &[f32], right: &[f32], sample_rate: f32) -> SeparatedStems {
    let n = left.len().min(right.len());
    let mut mono_full = Vec::with_capacity(n);
    let mut bass_band = Vec::with_capacity(n);
    let mut pad_band = Vec::with_capacity(n);
    let mut lead_band = Vec::with_capacity(n);
    let mut perc_det_band = Vec::with_capacity(n);

    let sr = if sample_rate.is_finite() {
        sample_rate.max(MIN_ANALYSIS_SAMPLE_RATE_HZ)
    } else {
        DEFAULT_STEM_SAMPLE_RATE_HZ
    };
    let lp_bass_coeffs = BiquadCoeffs::lowpass(sr, BASS_LOWPASS_CUTOFF_HZ, BUTTERWORTH_Q);
    let hp_upper_coeffs = BiquadCoeffs::highpass(sr, UPPER_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q);
    let lp_pad_coeffs = BiquadCoeffs::lowpass(sr, LEAD_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q);
    let hp_lead_coeffs = BiquadCoeffs::highpass(sr, LEAD_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q);
    let hp_perc_coeffs = BiquadCoeffs::highpass(sr, PERC_DETECTOR_HIGHPASS_HZ, BUTTERWORTH_Q);

    let mut bass_state = Df2tBiquadState::new();
    let mut upper_state = Df2tBiquadState::new();
    let mut pad_state = Df2tBiquadState::new();
    let mut lead_state = Df2tBiquadState::new();
    let mut perc_state = Df2tBiquadState::new();

    for i in 0..n {
        let m = f32::midpoint(left[i], right[i]);
        mono_full.push(m);
        bass_band.push(bass_state.process(m, &lp_bass_coeffs));
        let u_val = upper_state.process(m, &hp_upper_coeffs);
        pad_band.push(pad_state.process(u_val, &lp_pad_coeffs));
        lead_band.push(lead_state.process(u_val, &hp_lead_coeffs));
        perc_det_band.push(perc_state.process(u_val, &hp_perc_coeffs));
    }

    let block_samples =
        (libm::roundf(sr * ENV_BLOCK_DURATION_SECS) as usize).max(MIN_ENV_BLOCK_SAMPLES);
    let num_blocks = n.div_ceil(block_samples);
    let mut block_perc_rms = Vec::with_capacity(num_blocks);
    for b in 0..num_blocks {
        let i0 = b * block_samples;
        let i1 = (i0 + block_samples).min(n);
        let inv_len = 1.0 / ((i1 - i0).max(1) as f32);
        let sum_sq_p: f32 = perc_det_band[i0..i1].iter().map(|&x| x * x).sum();
        block_perc_rms.push(libm::sqrtf(sum_sq_p * inv_len));
    }

    let mut perc_masks = Vec::with_capacity(num_blocks);
    for b in 0..num_blocks {
        let p_curr = block_perc_rms[b];
        let p_med = sliding_median_perc(&block_perc_rms, b);
        let perc_excess = (p_curr - TRANSIENT_MEDIAN_RATIO * p_med).max(0.0);
        let p_mask = if p_curr > EPSILON {
            (perc_excess / p_curr).clamp(0.0, 1.0)
        } else {
            0.0
        };
        perc_masks.push(p_mask);
    }

    let mut drums = Vec::with_capacity(n);
    let mut bass = Vec::with_capacity(n);
    let mut lead = Vec::with_capacity(n);
    let mut pads = Vec::with_capacity(n);

    for i in 0..n {
        let b_idx = (i / block_samples).min(num_blocks.saturating_sub(1));
        let p_mask = perc_masks.get(b_idx).copied().unwrap_or(0.0);
        let harm_weight = 1.0 - HARMONIC_TRANSIENT_DUCK * p_mask;
        drums.push(mono_full[i] * p_mask);
        bass.push(bass_band[i] * harm_weight);
        lead.push(lead_band[i] * harm_weight);
        pads.push(pad_band[i] * harm_weight);
    }

    SeparatedStems {
        mono_full,
        drums,
        bass,
        lead,
        pads,
    }
}

/// Internal Constant-Q Goertzel pitch-class chroma evaluator supporting configurable minimum window size.
#[must_use]
pub(crate) fn compute_goertzel_chroma_with_min_win(
    signal: &[f32],
    sample_rate: f32,
    midi_min: i32,
    midi_max: i32,
    min_window_samples: usize,
) -> [f32; PITCH_CLASS_COUNT] {
    let mut chroma = [0.0_f32; PITCH_CLASS_COUNT];
    if signal.len() < min_window_samples || min_window_samples == 0 {
        return chroma;
    }
    let sr = if sample_rate.is_finite() {
        sample_rate.max(MIN_ANALYSIS_SAMPLE_RATE_HZ)
    } else {
        DEFAULT_STEM_SAMPLE_RATE_HZ
    };
    let max_win = MAX_CQT_WINDOW_SAMPLES
        .min(signal.len())
        .max(min_window_samples);

    for m in midi_min..=midi_max {
        let pc = m.rem_euclid(PITCH_CLASS_COUNT as i32) as usize;
        let freq = CONCERT_A4_HZ
            * libm::powf(2.0, (m as f32 - CONCERT_A4_MIDI) / SEMITONES_PER_OCTAVE_F32);
        if freq >= CQT_NYQUIST_RATIO * sr {
            continue;
        }
        let cqt_len = ((CONSTANT_Q_FACTOR * sr / freq) as usize).clamp(min_window_samples, max_win);
        let max_start = signal.len().saturating_sub(cqt_len);
        let step = if max_start == 0 {
            cqt_len
        } else {
            (max_start / MAX_CQT_WINDOWS_PER_BAR.max(1))
                .max(cqt_len / 2)
                .max(1)
        };

        let omega = TAU * freq / sr;
        let coeff = 2.0 * libm::cosf(omega);
        let inv_n = 1.0 / (cqt_len as f32);

        let mut start = 0;
        let mut total_power = 0.0_f32;
        let mut win_count = 0_usize;
        while start + cqt_len <= signal.len() && win_count < MAX_CQT_WINDOWS_PER_BAR {
            let chunk = &signal[start..start + cqt_len];
            let mut s1 = 0.0_f32;
            let mut s2 = 0.0_f32;
            for (idx, &sample) in chunk.iter().enumerate() {
                let w = 0.5 * (1.0 - libm::cosf(TAU * (idx as f32) * inv_n));
                let s0 = sample * w + coeff * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2) * inv_n * inv_n;
            total_power += power.max(0.0);
            win_count += 1;
            start += step;
        }
        if win_count > 0 {
            chroma[pc] += total_power / (win_count as f32);
        }
    }

    let norm_sq: f32 = chroma.iter().map(|&v| v * v).sum();
    let norm = libm::sqrtf(norm_sq);
    if norm > MIN_CHROMA_TONAL_POWER {
        for v in &mut chroma {
            *v /= norm;
        }
    } else {
        chroma.fill(0.0);
    }
    chroma
}

/// Evaluates a normalized 12-element pitch-class chroma vector over `midi_min..=midi_max`
/// using Constant-Q Goertzel second-order IIR resonators at each 12-TET semitone frequency.
#[must_use]
pub fn compute_goertzel_chroma(
    signal: &[f32],
    sample_rate: f32,
    midi_min: i32,
    midi_max: i32,
) -> [f32; PITCH_CLASS_COUNT] {
    compute_goertzel_chroma_with_min_win(
        signal,
        sample_rate,
        midi_min,
        midi_max,
        MIN_CQT_WINDOW_SAMPLES,
    )
}

/// Computes a zero-mean 8-band log-spectral profile (`63 Hz .. 8000 Hz`) for a bar segment.
#[must_use]
pub fn compute_bar_spectral_profile(
    signal: &[f32],
    sample_rate: f32,
) -> [f32; BAR_SPECTRAL_BAND_COUNT] {
    let mut profile = [0.0_f32; BAR_SPECTRAL_BAND_COUNT];
    if signal.len() < MIN_SPECTRAL_SAMPLES {
        return profile;
    }
    let sr = if sample_rate.is_finite() {
        sample_rate.max(MIN_ANALYSIS_SAMPLE_RATE_HZ)
    } else {
        DEFAULT_STEM_SAMPLE_RATE_HZ
    };
    let chunk_len = signal.len().min(MAX_CQT_WINDOW_SAMPLES);
    let chunk = &signal[..chunk_len];
    let inv_n = 1.0 / (chunk_len as f32);

    for (b_idx, &center_hz) in BAR_SPECTRAL_CENTERS_HZ.iter().enumerate() {
        let mut band_power = 0.0_f32;
        for &ratio in &THIRD_OCTAVE_PROBE_RATIOS {
            let freq = (center_hz * ratio).min(SPECTRAL_NYQUIST_RATIO * sr);
            let omega = TAU * freq / sr;
            let coeff = 2.0 * libm::cosf(omega);
            let mut s1 = 0.0_f32;
            let mut s2 = 0.0_f32;
            for &sample in chunk {
                let s0 = sample + coeff * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0) * inv_n * inv_n;
            band_power += power;
        }
        let pink_comp = (band_power / center_hz.max(1.0)).max(PINK_POWER_FLOOR);
        profile[b_idx] = POW_TO_DB_SCALE * libm::log10f(pink_comp);
    }

    let mean = profile.iter().sum::<f32>() / (BAR_SPECTRAL_BAND_COUNT as f32);
    for v in &mut profile {
        *v -= mean;
    }
    profile
}

/// Cosine similarity between two equal-length slices.
#[must_use]
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0_f32;
    let mut na = 0.0_f32;
    let mut nb = 0.0_f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = libm::sqrtf(na) * libm::sqrtf(nb);
    if denom > EPSILON {
        (dot / denom).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}
