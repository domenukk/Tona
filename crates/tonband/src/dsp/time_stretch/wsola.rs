//! Multi-channel phase-coherent Waveform Similarity Overlap-Add (WSOLA) time-stretching
//! (`no_std + alloc`).
//!
//! Aligns overlapping periodic-Hann grains using coarse-to-fine Normalized Cross-Correlation (NCC)
//! computed on a shared Mid/mono reference envelope so stereo/multi-channel phase relationships
//! stay locked without FFT pre-echo or phasiness on dialogue, speech, field audio, and percussion.

use alloc::{format, string::String, vec, vec::Vec};
use core::f32::consts::TAU;

/// Minimum supported playback speed multiplier (`0.25×` = 4× slow-motion).
pub const MIN_PLAYBACK_SPEED: f64 = 0.25;
/// Maximum supported playback speed multiplier (`4.0×` = 4× fast-forward).
pub const MAX_PLAYBACK_SPEED: f64 = 4.0;
/// Default unity playback speed (`1.0×`).
pub const DEFAULT_PLAYBACK_SPEED: f64 = 1.0;
/// Tolerance around `1.0×` treated as bit-exact passthrough.
pub const IDENTITY_SPEED_EPSILON: f64 = 5.0e-3;
/// Minimum supported sample rate (`8 kHz`).
pub const MIN_STRETCH_SAMPLE_RATE_HZ: u32 = 8_000;
/// Maximum supported sample rate (`192 kHz`).
pub const MAX_STRETCH_SAMPLE_RATE_HZ: u32 = 192_000;
/// Minimum supported audio channel count.
pub const MIN_STRETCH_CHANNELS: usize = 1;
/// Maximum supported audio channel count (`7.1` surround).
pub const MAX_STRETCH_CHANNELS: usize = 8;

const DEFAULT_WSOLA_WINDOW_MS: f32 = 26.0;
const DEFAULT_WSOLA_SEARCH_MS: f32 = 13.0;
const MIN_WSOLA_WINDOW_MS: f32 = 5.0;
const MAX_WSOLA_WINDOW_MS: f32 = 100.0;
const MIN_WINDOW_FRAMES: usize = 128;
const MAX_WINDOW_FRAMES: usize = 8_192;
const MIN_SEARCH_RADIUS_FRAMES: usize = 16;
const COARSE_SEARCH_STRIDE: usize = 4;
const CORRELATION_ENERGY_FLOOR: f32 = 1.0e-9;
const SILENCE_CORRELATION_THRESHOLD: f32 = 1.0e-4;
/// Gentle quadratic penalty preferring offsets closest to `ideal_start` on period ties / silence.
const DISTANCE_TIEBREAK_PENALTY: f32 = 0.015;
/// Ratio below which summed Mid is considered anti-phase cancelled (switch to dominant channel).
const ANTIPHASE_MID_ENERGY_RATIO: f32 = 0.05;
const OVERLAP_WEIGHT_FLOOR: f32 = 1.0e-5;
const PCM16_SCALE_IN: f32 = 1.0 / 32_768.0;
const PCM16_SCALE_OUT: f32 = 32_768.0;
const PCM16_MIN_F32: f32 = -32_768.0;
const PCM16_MAX_F32: f32 = 32_767.0;
/// Soft-limiter knee above which OLA constructive peaks saturate smoothly instead of hard-clipping.
const PCM16_SOFT_KNEE: f32 = 0.94;
const PCM16_SOFT_HEADROOM: f32 = 1.0 - PCM16_SOFT_KNEE;
const PCM16_DEFAULT_DITHER_SEED: u32 = 0x517C_C1B7;

/// Tuning parameters for multi-channel correlation-aligned WSOLA time-stretching.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WsolaConfig {
    /// Analysis/synthesis Hann window duration in milliseconds (`[5.0, 100.0]`, default `26.0`).
    pub window_ms: f32,
    /// Seam correlation search half-width in milliseconds (default `13.0`).
    pub search_ms: f32,
}

impl Default for WsolaConfig {
    fn default() -> Self {
        Self {
            window_ms: DEFAULT_WSOLA_WINDOW_MS,
            search_ms: DEFAULT_WSOLA_SEARCH_MS,
        }
    }
}

pub(crate) fn validate_common_stretch_args(
    input_len: usize,
    sample_rate_hz: u32,
    channels: usize,
    speed: f64,
) -> Result<(), String> {
    if !(MIN_STRETCH_CHANNELS..=MAX_STRETCH_CHANNELS).contains(&channels) {
        return Err(format!(
            "audio channel count must be in {MIN_STRETCH_CHANNELS}..={MAX_STRETCH_CHANNELS}, got {channels}"
        ));
    }
    if !(MIN_STRETCH_SAMPLE_RATE_HZ..=MAX_STRETCH_SAMPLE_RATE_HZ).contains(&sample_rate_hz) {
        return Err(format!(
            "audio sample rate must be in {MIN_STRETCH_SAMPLE_RATE_HZ}..={MAX_STRETCH_SAMPLE_RATE_HZ} Hz, got {sample_rate_hz}"
        ));
    }
    if !speed.is_finite() || !(MIN_PLAYBACK_SPEED..=MAX_PLAYBACK_SPEED).contains(&speed) {
        return Err(format!(
            "audio playback speed must be in {MIN_PLAYBACK_SPEED}..={MAX_PLAYBACK_SPEED}, got {speed}"
        ));
    }
    if !input_len.is_multiple_of(channels) {
        return Err(format!(
            "interleaved audio buffer length {input_len} is not divisible by {channels} channel(s)"
        ));
    }
    Ok(())
}

pub(crate) fn build_periodic_hann_window(window_frames: usize) -> Vec<f32> {
    let denom = window_frames as f32;
    (0..window_frames)
        .map(|idx| {
            let phase = TAU * (idx as f32) / denom;
            0.5 * (1.0 - libm::cosf(phase))
        })
        .collect()
}

pub(crate) fn build_mono_envelope(input: &[f32], channels: usize, in_frames: usize) -> Vec<f32> {
    if channels == 1 {
        return input
            .iter()
            .map(|&s| if s.is_finite() { s } else { 0.0 })
            .collect();
    }
    let inv_ch = 1.0 / (channels as f32);
    let mut mono = Vec::with_capacity(in_frames);
    let mut mid_energy = 0.0_f64;
    let mut ch_energy = vec![0.0_f64; channels];
    for frame in input.chunks_exact(channels) {
        let mut sum = 0.0_f32;
        for (c, &s) in frame.iter().enumerate() {
            if s.is_finite() {
                sum += s;
                let sf = f64::from(s);
                ch_energy[c] += sf * sf;
            }
        }
        let m = sum * inv_ch;
        let mf = f64::from(m);
        mid_energy += mf * mf;
        mono.push(m);
    }
    let mut best_ch = 0_usize;
    let mut best_e = 0.0_f64;
    for (c, &e) in ch_energy.iter().enumerate() {
        if e > best_e {
            best_e = e;
            best_ch = c;
        }
    }
    // If channels are anti-phase (e.g. L == -R), Mid cancels out; track the loudest channel instead.
    if best_e > f64::from(CORRELATION_ENERGY_FLOOR)
        && mid_energy < best_e * f64::from(ANTIPHASE_MID_ENERGY_RATIO)
    {
        for (dst, frame) in mono.iter_mut().zip(input.chunks_exact(channels)) {
            let s = frame[best_ch];
            *dst = if s.is_finite() { s } else { 0.0 };
        }
    }
    mono
}

fn normalized_cross_correlation(
    mono: &[f32],
    ref_start: usize,
    cand_start: usize,
    compare_len: usize,
    stride: usize,
) -> f32 {
    let mut dot = 0.0_f32;
    let mut ref_energy = 0.0_f32;
    let mut cand_energy = 0.0_f32;
    let mut idx = 0;
    while idx < compare_len {
        let r = mono[ref_start + idx];
        let c = mono[cand_start + idx];
        dot += r * c;
        ref_energy += r * r;
        cand_energy += c * c;
        idx += stride;
    }
    let denom = libm::sqrtf(ref_energy * cand_energy);
    if denom <= CORRELATION_ENERGY_FLOOR {
        0.0
    } else {
        dot / denom
    }
}

fn find_best_analysis_offset(
    mono: &[f32],
    ref_start: usize,
    ideal_start: usize,
    max_valid_start: usize,
    search_radius: usize,
    compare_len: usize,
) -> usize {
    if ref_start + compare_len > mono.len() || max_valid_start == 0 {
        return ideal_start.min(max_valid_start);
    }
    let lo = ideal_start.saturating_sub(search_radius);
    let hi = ideal_start
        .saturating_add(search_radius)
        .min(max_valid_start);
    if lo >= hi {
        return lo;
    }

    let clamped_ideal = ideal_start.clamp(lo, hi);
    let inv_radius = 1.0 / (search_radius.max(1) as f32);
    let penalized = |raw_ncc: f32, pos: usize| -> f32 {
        let d = (pos.abs_diff(clamped_ideal) as f32) * inv_radius;
        raw_ncc - DISTANCE_TIEBREAK_PENALTY * d * d
    };

    let mut best_pos = clamped_ideal;
    let mut best_raw = f32::NEG_INFINITY;
    let mut best_score = f32::NEG_INFINITY;
    let mut pos = lo;
    while pos <= hi {
        let raw =
            normalized_cross_correlation(mono, ref_start, pos, compare_len, COARSE_SEARCH_STRIDE);
        let score = penalized(raw, pos);
        if score > best_score {
            best_score = score;
            best_raw = raw;
            best_pos = pos;
        }
        pos = pos.saturating_add(COARSE_SEARCH_STRIDE);
    }
    if best_raw <= SILENCE_CORRELATION_THRESHOLD {
        return clamped_ideal;
    }

    let refine_lo = best_pos.saturating_sub(COARSE_SEARCH_STRIDE).max(lo);
    let refine_hi = best_pos.saturating_add(COARSE_SEARCH_STRIDE).min(hi);
    let mut refined_pos = best_pos;
    let mut refined_raw = f32::NEG_INFINITY;
    let mut refined_score = f32::NEG_INFINITY;
    for candidate in refine_lo..=refine_hi {
        let raw = normalized_cross_correlation(mono, ref_start, candidate, compare_len, 1);
        let score = penalized(raw, candidate);
        if score > refined_score {
            refined_score = score;
            refined_raw = raw;
            refined_pos = candidate;
        }
    }
    if refined_raw <= SILENCE_CORRELATION_THRESHOLD {
        clamped_ideal
    } else {
        refined_pos
    }
}

fn resolve_window_and_search(
    sample_rate_hz: u32,
    in_frames: usize,
    config: WsolaConfig,
) -> (usize, usize, usize) {
    let win_ms = if config.window_ms.is_finite() {
        config
            .window_ms
            .clamp(MIN_WSOLA_WINDOW_MS, MAX_WSOLA_WINDOW_MS)
    } else {
        DEFAULT_WSOLA_WINDOW_MS
    };
    let sr_f = sample_rate_hz as f32;
    let raw_win = (libm::roundf(sr_f * win_ms * 0.001) as usize)
        .clamp(MIN_WINDOW_FRAMES, MAX_WINDOW_FRAMES)
        .min(in_frames);
    let even_win = (raw_win & !1).max(2);
    let syn_hop = (even_win / 2).max(1);
    let search_ms = if config.search_ms.is_finite() && config.search_ms > 0.0 {
        config.search_ms
    } else {
        DEFAULT_WSOLA_SEARCH_MS
    };
    let search_radius =
        (libm::roundf(sr_f * search_ms * 0.001) as usize).clamp(MIN_SEARCH_RADIUS_FRAMES, syn_hop);
    (even_win, syn_hop, search_radius)
}

pub(crate) fn linear_resample_interleaved_f32(
    input: &[f32],
    channels: usize,
    in_frames: usize,
    target_frames: usize,
) -> Vec<f32> {
    let mut out = vec![0.0_f32; target_frames * channels];
    if in_frames == 0 || target_frames == 0 {
        return out;
    }
    let scale =
        (in_frames.saturating_sub(1) as f64) / (target_frames.saturating_sub(1).max(1) as f64);
    for out_frame in 0..target_frames {
        let src_pos = (out_frame as f64) * scale;
        let idx1 = (libm::floor(src_pos) as usize).min(in_frames - 1);
        let idx0 = idx1.saturating_sub(1);
        let idx2 = (idx1 + 1).min(in_frames - 1);
        let idx3 = (idx1 + 2).min(in_frames - 1);
        let t = (src_pos - (idx1 as f64)) as f32;
        let t2 = t * t;
        let t3 = t2 * t;
        for ch in 0..channels {
            let load = |idx: usize| {
                let s = input[idx * channels + ch];
                if s.is_finite() { s } else { 0.0 }
            };
            let p0 = load(idx0);
            let p1 = load(idx1);
            let p2 = load(idx2);
            let p3 = load(idx3);
            // 4-point Catmull-Rom cubic interpolation preserving exact endpoint values.
            let c0 = p1;
            let c1 = 0.5 * (p2 - p0);
            let c2 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
            let c3 = 0.5 * (p3 - p0) + 1.5 * (p1 - p2);
            out[out_frame * channels + ch] = c0 + c1 * t + c2 * t2 + c3 * t3;
        }
    }
    out
}

/// Time-stretches interleaved `f32` audio by `speed` (`0.25..=4.0`) using multi-channel
/// phase-coherent WSOLA (`round(in_frames / speed).max(1)` output frames).
///
/// # Errors
///
/// Returns a descriptive error string when `channels`, `sample_rate_hz`, `speed`, or slice
/// alignment are outside supported bounds.
pub fn wsola_stretch_interleaved_f32(
    input: &[f32],
    sample_rate_hz: u32,
    channels: usize,
    speed: f64,
    config: WsolaConfig,
) -> Result<Vec<f32>, String> {
    validate_common_stretch_args(input.len(), sample_rate_hz, channels, speed)?;
    if input.is_empty() {
        return Ok(Vec::new());
    }
    if (speed - DEFAULT_PLAYBACK_SPEED).abs() <= IDENTITY_SPEED_EPSILON {
        return Ok(input.to_vec());
    }

    let in_frames = input.len() / channels;
    let target_frames = (libm::round((in_frames as f64) / speed).max(1.0)) as usize;
    if in_frames < MIN_WINDOW_FRAMES {
        return Ok(linear_resample_interleaved_f32(
            input,
            channels,
            in_frames,
            target_frames,
        ));
    }

    let (window_frames, syn_hop, search_radius) =
        resolve_window_and_search(sample_rate_hz, in_frames, config);
    let max_valid_start = in_frames.saturating_sub(window_frames);
    let hann = build_periodic_hann_window(window_frames);
    let mono = build_mono_envelope(input, channels, in_frames);
    let out_samples = target_frames
        .checked_mul(channels)
        .ok_or_else(|| String::from("WSOLA output buffer size overflow"))?;
    let mut accum = vec![0.0_f32; out_samples];
    let mut weights = vec![0.0_f32; target_frames];

    let mut out_pos = 0_usize;
    let mut prev_ana_pos = 0_usize;
    let mut first_grain = true;

    while out_pos < target_frames {
        // Center-align Hann windows (`out_pos + syn_hop` <-> `ideal_start + syn_hop`) to remove
        // the systematic `syn_hop * (1/speed - 1)` left-edge timing skew on transients.
        let ideal_center = ((out_pos + syn_hop) as f64) * speed;
        let ideal_start = if first_grain {
            0
        } else {
            (libm::round(ideal_center - (syn_hop as f64)).max(0.0) as usize).min(max_valid_start)
        };
        let ana_start = if first_grain {
            first_grain = false;
            ideal_start
        } else {
            let ref_start = prev_ana_pos.saturating_add(syn_hop);
            find_best_analysis_offset(
                &mono,
                ref_start,
                ideal_start,
                max_valid_start,
                search_radius,
                syn_hop,
            )
        };
        prev_ana_pos = ana_start;

        let copy_frames = window_frames
            .min(target_frames - out_pos)
            .min(in_frames - ana_start);
        for offset in 0..copy_frames {
            let w = hann[offset];
            weights[out_pos + offset] += w;
            let src_base = (ana_start + offset) * channels;
            let dst_base = (out_pos + offset) * channels;
            for ch in 0..channels {
                let s = input[src_base + ch];
                let clean = if s.is_finite() { s } else { 0.0 };
                accum[dst_base + ch] += clean * w;
            }
        }
        out_pos = out_pos.saturating_add(syn_hop);
    }

    for (frame, &w) in weights.iter().enumerate() {
        if w > OVERLAP_WEIGHT_FLOOR {
            let inv_w = 1.0 / w;
            let base = frame * channels;
            for ch in 0..channels {
                accum[base + ch] *= inv_w;
            }
        }
    }
    Ok(accum)
}

pub(crate) fn pcm16_to_f32_vec(input: &[i16]) -> Vec<f32> {
    input
        .iter()
        .map(|&s| f32::from(s) * PCM16_SCALE_IN)
        .collect()
}

#[inline]
fn soft_limit_unit(sample: f32) -> f32 {
    let abs = sample.abs();
    if abs <= PCM16_SOFT_KNEE {
        return sample;
    }
    let excess = (abs - PCM16_SOFT_KNEE) / PCM16_SOFT_HEADROOM;
    let shaped = PCM16_SOFT_KNEE + PCM16_SOFT_HEADROOM * libm::tanhf(excess);
    if sample < 0.0 { -shaped } else { shaped }
}

pub(crate) fn f32_to_pcm16_with_dither(input: &[f32], rng_state: &mut u32) -> Vec<i16> {
    let mut next_u = || -> f32 {
        let mut x = *rng_state;
        if x == 0 {
            x = PCM16_DEFAULT_DITHER_SEED;
        }
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *rng_state = x;
        (x as f32) / (u32::MAX as f32)
    };
    input
        .iter()
        .map(|&s| {
            let clean = if s.is_finite() {
                soft_limit_unit(s)
            } else {
                0.0
            };
            // Triangular PDF (TPDF) dither in [-0.5, +0.5] LSB eliminates quantization distortion
            // on quiet tails while keeping exact zero-signal silence below 1 LSB.
            let tpdf = (next_u() - next_u()) * 0.5;
            libm::roundf(clean * PCM16_SCALE_OUT + tpdf).clamp(PCM16_MIN_F32, PCM16_MAX_F32) as i16
        })
        .collect()
}

pub(crate) fn f32_to_pcm16_vec(input: &[f32]) -> Vec<i16> {
    let mut seed = PCM16_DEFAULT_DITHER_SEED;
    f32_to_pcm16_with_dither(input, &mut seed)
}

/// Time-stretches interleaved signed 16-bit PCM audio by `speed` (`0.25..=4.0`) via WSOLA.
///
/// # Errors
///
/// Returns an error string when `channels`, `sample_rate_hz`, `speed`, or slice alignment are invalid.
pub fn wsola_stretch_pcm16_interleaved(
    input: &[i16],
    sample_rate_hz: u32,
    channels: usize,
    speed: f64,
    config: WsolaConfig,
) -> Result<Vec<i16>, String> {
    validate_common_stretch_args(input.len(), sample_rate_hz, channels, speed)?;
    if input.is_empty() {
        return Ok(Vec::new());
    }
    if (speed - DEFAULT_PLAYBACK_SPEED).abs() <= IDENTITY_SPEED_EPSILON {
        return Ok(input.to_vec());
    }
    let f32_in = pcm16_to_f32_vec(input);
    let f32_out = wsola_stretch_interleaved_f32(&f32_in, sample_rate_hz, channels, speed, config)?;
    Ok(f32_to_pcm16_vec(&f32_out))
}
