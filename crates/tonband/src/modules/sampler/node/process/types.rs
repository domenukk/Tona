//! Shared types and constants for sampler voice processing.

use super::super::{SampleZone, SamplerVoice};
use crate::graph::ProcessContext;

// ── Constants ──

pub const TIME_STRETCH_THRESHOLD: f32 = 0.5;
pub const MS_TO_SECONDS: f32 = 1000.0;
pub const GRAIN_OVERLAP: f32 = 2.0;
pub const FALLBACK_GRAIN_SAMPLES: f32 = 10.0;
pub const MIN_RELEASE_TIME: f32 = 0.005;
pub const FILTER_BYPASS_LOWPASS: f32 = 0.999;
pub const FILTER_BYPASS_HIGHPASS: f32 = 0.001;
pub const LADDER_RESONANCE_SCALING: f32 = 3.95;
/// Largest Sampler `cutoff` value read as a normalized amount (`1.0` =
/// [`NORMALIZED_CUTOFF_FULL_SCALE_HZ`]). Larger values are already Hz, so a script's
/// `cutoff: 800.hz` and a normalized `0.5` both set the filter.
pub const NORMALIZED_CUTOFF_CEILING: f32 = 1.5;
/// Filter cutoff (Hz) that a normalized Sampler `cutoff` of `1.0` stands for.
pub const NORMALIZED_CUTOFF_FULL_SCALE_HZ: f32 = 18_000.0;
/// Right-shift from Q0.32 fractional bits to Q0.24 exact `f32` mantissa (`< 1.0` guaranteed).
pub const Q32_FRAC_TO_Q24_SHIFT: u32 = 8;
/// Inverse scale `2^-24` converting top 24 fractional bits of Q31.32 into `[0.0, 1.0)`.
pub const Q24_INV_SCALE: f32 = 1.0 / 16_777_216.0;
/// Maximum safe signed Q31.32 playback speed (frames per output sample).
pub const MAX_Q32_SAFE_SPEED: f32 = 512.0;
/// Maximum frame count representable in signed Q31.32 without overflowing `i64`.
pub const MAX_Q32_SIGNED_FRAMES: u32 = i32::MAX as u32;
const MIN_SMOOTHER_TIME_CONSTANT_S: f32 = 1.0e-6;
const MIN_SMOOTHER_SAMPLE_RATE_HZ: f32 = 1.0;

// ── Utility functions ──

/// Computes one-pole `ParameterSmoother` alpha from `(time_constant_s, sample_rate_hz)` in pure `f32`
/// (`0` `f64`, `0` soft-float calls on Cortex-M33).
#[inline]
#[must_use]
pub fn compute_smoother_alpha_f32(time_constant_s: f32, sample_rate_hz: f32) -> f32 {
    let tc = if time_constant_s.is_finite() {
        time_constant_s.max(MIN_SMOOTHER_TIME_CONSTANT_S)
    } else {
        super::super::OUTPUT_PARAM_SMOOTH_TIME_S
    };
    let sr = if sample_rate_hz.is_finite() {
        sample_rate_hz.max(MIN_SMOOTHER_SAMPLE_RATE_HZ)
    } else {
        crate::constants::DEFAULT_SAMPLE_RATE
    };
    (1.0 - libm::expf(-1.0 / (tc * sr))).clamp(0.0, 1.0)
}

/// Updates a `ParameterSmoother`'s `alpha` and `beta_pow` table in pure `f32` (`0` soft-float calls).
#[inline]
pub fn update_smoother_time_constant_f32(
    smoother: &mut crate::dsp::ParameterSmoother,
    time_constant_s: f32,
    sample_rate_hz: f32,
) {
    let alpha = compute_smoother_alpha_f32(time_constant_s, sample_rate_hz);
    let beta = 1.0 - alpha;
    smoother.alpha = alpha;
    let mut p = 1.0_f32;
    for slot in &mut smoother.beta_pow {
        p *= beta;
        *slot = p;
    }
}

/// Converts a frame count (`u32`) to signed Q31.32 fixed-point without shift overflow.
#[inline]
#[must_use]
pub const fn frames_u32_to_q32(frames: u32) -> i64 {
    let clamped = if frames > MAX_Q32_SIGNED_FRAMES {
        MAX_Q32_SIGNED_FRAMES
    } else {
        frames
    };
    (clamped as i64) << crate::fast_math::Q32_SHIFT
}

/// Converts a frame count (`usize`) to signed Q31.32 fixed-point without shift overflow.
#[inline]
#[must_use]
pub const fn frames_usize_to_q32(frames: usize) -> i64 {
    let max_u = MAX_Q32_SIGNED_FRAMES as usize;
    let clamped = if frames > max_u { max_u } else { frames };
    (clamped as i64) << crate::fast_math::Q32_SHIFT
}

/// Extracts the exact floored integer frame index from a signed Q31.32 playhead (`floor(pos)`).
#[inline]
#[must_use]
pub const fn q32_to_frame_isize(pos_q32: i64) -> isize {
    (pos_q32 >> crate::fast_math::Q32_SHIFT) as isize
}

/// Extracts the non-negative floored integer frame index as `u32` (saturating negative to `0`).
#[inline]
#[must_use]
pub const fn q32_to_frame_u32(pos_q32: i64) -> u32 {
    let frame = pos_q32 >> crate::fast_math::Q32_SHIFT;
    if frame <= 0 {
        0
    } else if frame >= (u32::MAX as i64) {
        u32::MAX
    } else {
        frame as u32
    }
}

/// Extracts the fractional phase `[0.0, 1.0)` (strictly `< 1.0`, exact 24-bit mantissa) from Q31.32.
#[inline]
#[must_use]
pub const fn q32_to_frac_f32(pos_q32: i64) -> f32 {
    ((pos_q32 as u32) >> Q32_FRAC_TO_Q24_SHIFT) as f32 * Q24_INV_SCALE
}

/// Sanitizes a normalized `[0.0, 1.0]` bound, falling back to `default` when non-finite.
#[inline]
#[must_use]
const fn sanitize_unit_bound(val: f32, default: f32) -> f32 {
    if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        default
    }
}

/// Computes the effective `(l_start_q32, l_end_q32)` loop/slice bounds for a voice in Q31.32.
#[inline]
#[must_use]
pub fn compute_voice_loop_bounds_q32(
    static_ctx: &SamplerStaticContext<'_>,
    v: &SamplerVoice,
    zone: &SampleZone,
    total_frames: usize,
) -> (i64, i64) {
    if let Some((s, e)) = v.slice_range {
        return (frames_u32_to_q32(s), frames_u32_to_q32(e));
    }
    let is_pad_zone = zone.note_range.0 == zone.note_range.1;
    let is_reverse_one_shot = zone.loop_mode == crate::graph::LoopMode::Reverse
        && v.clip_env
            .reverse_one_shot
            .unwrap_or(static_ctx.reverse_play_mode == super::super::ReversePlayMode::OneShot);
    let total_f = total_frames.min(MAX_Q32_SIGNED_FRAMES as usize) as f32;
    let eff_start = if is_reverse_one_shot {
        sanitize_unit_bound(zone.offset, 0.0)
    } else if is_pad_zone {
        if zone.loop_mode == crate::graph::LoopMode::Off {
            sanitize_unit_bound(zone.offset, 0.0)
        } else {
            sanitize_unit_bound(zone.loop_start, 0.0)
        }
    } else if zone.loop_mode == crate::graph::LoopMode::Off {
        if static_ctx.sample_start.is_finite() && static_ctx.sample_start > 0.0 {
            static_ctx.sample_start.clamp(0.0, 1.0)
        } else {
            sanitize_unit_bound(zone.offset, 0.0)
        }
    } else if static_ctx.loop_start.is_finite() && static_ctx.loop_start > 0.0 {
        static_ctx.loop_start.clamp(0.0, 1.0)
    } else if static_ctx.sample_start.is_finite() && static_ctx.sample_start > 0.0 {
        static_ctx.sample_start.clamp(0.0, 1.0)
    } else {
        sanitize_unit_bound(zone.loop_start, 0.0)
    };

    let eff_end = if is_pad_zone {
        if zone.loop_mode == crate::graph::LoopMode::Off || is_reverse_one_shot {
            sanitize_unit_bound(zone.end, 1.0)
        } else {
            sanitize_unit_bound(zone.loop_end, 1.0)
        }
    } else if zone.loop_mode == crate::graph::LoopMode::Off || is_reverse_one_shot {
        if static_ctx.sample_end.is_finite() && static_ctx.sample_end < 1.0 {
            static_ctx.sample_end.clamp(0.0, 1.0)
        } else {
            sanitize_unit_bound(zone.end, 1.0)
        }
    } else if static_ctx.loop_end.is_finite() && static_ctx.loop_end < 1.0 {
        static_ctx.loop_end.clamp(0.0, 1.0)
    } else if static_ctx.sample_end.is_finite() && static_ctx.sample_end < 1.0 {
        static_ctx.sample_end.clamp(0.0, 1.0)
    } else {
        sanitize_unit_bound(zone.loop_end, 1.0)
    };

    (
        crate::fast_math::f32_to_i64_q32_32_soft_free(eff_start * total_f),
        crate::fast_math::f32_to_i64_q32_32_soft_free(eff_end * total_f),
    )
}

/// Overflow-free Q31.32 triangle-wave reflection of `pos` into `[start, end]` (`0` `f64`, `0` soft-float).
///
/// Uses exact unsigned `abs_diff` arithmetic so arbitrary `(i64, i64, i64)` inputs never overflow or panic.
#[inline]
#[must_use]
pub const fn ping_pong_reflect_q32(pos: i64, start: i64, end: i64) -> (i64, bool) {
    if end <= start {
        return (start, false);
    }
    let len = end.abs_diff(start);
    if pos >= start {
        let rel = pos.abs_diff(start);
        if rel < len {
            return (pos, false);
        }
        let periods = rel / len;
        let frac = rel % len;
        if (periods & 1) == 0 {
            (start.wrapping_add_unsigned(frac), false)
        } else {
            (end.wrapping_sub_unsigned(frac), true)
        }
    } else {
        let neg_dist = start.abs_diff(pos);
        let q = (neg_dist - 1) / len;
        let r = (neg_dist - 1) % len;
        let frac = (len - 1) - r;
        if (q & 1) == 0 {
            (end.wrapping_sub_unsigned(frac), true)
        } else {
            (start.wrapping_add_unsigned(frac), false)
        }
    }
}

/// Wraps a Q31.32 voice playhead against `[l_start_q32, l_end_q32]` according to `loop_mode`
/// and `reverse_play_mode` (`0` `f64`, `0` `fmod`, `0` overflow panics).
#[inline]
#[must_use]
pub fn wrap_voice_loop_bounds_q32_with_reverse_mode(
    pos_q32: i64,
    v: &mut SamplerVoice,
    loop_mode: crate::graph::LoopMode,
    reverse_play_mode: super::super::ReversePlayMode,
    l_start_q32: i64,
    l_end_q32: i64,
) -> i64 {
    let is_reverse_one_shot = loop_mode == crate::graph::LoopMode::Reverse
        && v.clip_env
            .reverse_one_shot
            .unwrap_or(reverse_play_mode == super::super::ReversePlayMode::OneShot);
    if pos_q32 >= l_end_q32 {
        match loop_mode {
            crate::graph::LoopMode::Forward => {
                if l_end_q32 > l_start_q32 {
                    let len = l_end_q32.abs_diff(l_start_q32);
                    let over = pos_q32.abs_diff(l_end_q32);
                    let rem = if over < len { over } else { over % len };
                    l_start_q32.wrapping_add_unsigned(rem)
                } else {
                    l_start_q32
                }
            }
            crate::graph::LoopMode::Reverse if !is_reverse_one_shot => {
                if l_end_q32 > l_start_q32 {
                    let len = l_end_q32.abs_diff(l_start_q32);
                    let over = pos_q32.abs_diff(l_end_q32);
                    let rem = if over < len { over } else { over % len };
                    l_start_q32.wrapping_add_unsigned(rem)
                } else {
                    l_start_q32
                }
            }
            crate::graph::LoopMode::PingPong => {
                let (new_pos, reversed) = ping_pong_reflect_q32(pos_q32, l_start_q32, l_end_q32);
                v.ping_pong_reverse = reversed;
                new_pos
            }
            crate::graph::LoopMode::Off | crate::graph::LoopMode::Reverse => {
                if v.env.state != crate::dsp::EnvelopeState::Release
                    && v.env.state != crate::dsp::EnvelopeState::Idle
                {
                    v.env.release();
                    v.filter_env.release();
                }
                pos_q32
            }
        }
    } else if pos_q32 < l_start_q32 {
        match loop_mode {
            crate::graph::LoopMode::Forward => {
                if l_end_q32 > l_start_q32 {
                    let len = l_end_q32.abs_diff(l_start_q32);
                    let under = l_start_q32.abs_diff(pos_q32);
                    let rem = if under < len { under } else { under % len };
                    l_end_q32.wrapping_sub_unsigned(rem)
                } else {
                    l_end_q32
                }
            }
            crate::graph::LoopMode::Reverse if !is_reverse_one_shot => {
                if l_end_q32 > l_start_q32 {
                    let len = l_end_q32.abs_diff(l_start_q32);
                    let under = l_start_q32.abs_diff(pos_q32);
                    let rem = if under < len { under } else { under % len };
                    l_end_q32.wrapping_sub_unsigned(rem)
                } else {
                    l_end_q32
                }
            }
            crate::graph::LoopMode::PingPong => {
                let (new_pos, reversed) = ping_pong_reflect_q32(pos_q32, l_start_q32, l_end_q32);
                v.ping_pong_reverse = !reversed;
                new_pos
            }
            crate::graph::LoopMode::Off | crate::graph::LoopMode::Reverse => {
                if v.env.state != crate::dsp::EnvelopeState::Release
                    && v.env.state != crate::dsp::EnvelopeState::Idle
                {
                    v.env.release();
                    v.filter_env.release();
                }
                pos_q32
            }
        }
    } else {
        pos_q32
    }
}

/// Finds a phase-aligned WSOLA grain start position in Q31.32 near `target_pos_q32` matching the
/// waveform phase of the most recently active grain (`prev_pos_q32`), eliminating comb-filtering
/// pitch pull during granular `#beats` time-stretching (`0` heap allocs, `0` soft-float).
#[must_use]
pub fn find_wsola_grain_start_q32(
    zone: &SampleZone,
    target_pos_q32: i64,
    prev_pos_q32: Option<i64>,
    l_start_q32: i64,
    l_end_q32: i64,
) -> i64 {
    const MAX_SEARCH_LAG: isize = 128;
    const SEARCH_STEP: isize = 2;
    const CORR_TAPS: isize = 4;
    const CORR_STRIDE: isize = 4;
    const CORR_SPAN: isize = CORR_TAPS * CORR_STRIDE;
    const MIN_PREV_ENERGY: f32 = 1.0e-6;

    let Some(prev_q32) = prev_pos_q32 else {
        return target_pos_q32;
    };
    let crate::modules::sampler::types::SampleData::Ram(ref pcm) = zone.data else {
        return target_pos_q32;
    };
    let channels = (zone.channels as usize).max(1);
    let total_frames = (pcm.len() / channels) as isize;
    if total_frames <= CORR_SPAN + 2 {
        return target_pos_q32;
    }
    let min_f = q32_to_frame_isize(l_start_q32).clamp(0, total_frames - 1);
    let max_f = q32_to_frame_isize(l_end_q32).clamp(min_f, total_frames);
    let prev_f = q32_to_frame_isize(prev_q32);
    let target_f = q32_to_frame_isize(target_pos_q32);
    if prev_f < min_f || prev_f + CORR_SPAN >= max_f {
        return target_pos_q32;
    }

    let mut ref_samples = [0.0_f32; 4];
    let mut ref_energy = 0.0_f32;
    for (k, slot) in ref_samples.iter_mut().enumerate() {
        let s = pcm[((prev_f + (k as isize) * CORR_STRIDE) as usize) * channels];
        *slot = s;
        ref_energy += s * s;
    }
    if ref_energy < MIN_PREV_ENERGY {
        return target_pos_q32;
    }

    let search_lo = (target_f - MAX_SEARCH_LAG).max(min_f);
    let search_hi = (target_f + MAX_SEARCH_LAG).min(max_f - CORR_SPAN - 1);
    if search_lo >= search_hi {
        return target_pos_q32;
    }

    let mut best_f = target_f.clamp(search_lo, search_hi);
    let mut best_err = f32::MAX;
    let mut cand = search_lo;
    while cand <= search_hi {
        let mut err = 0.0_f32;
        for (k, &ref_s) in ref_samples.iter().enumerate() {
            let s = pcm[((cand + (k as isize) * CORR_STRIDE) as usize) * channels];
            let d = s - ref_s;
            err += d * d;
        }
        if err < best_err {
            best_err = err;
            best_f = cand;
        }
        cand += SEARCH_STEP;
    }
    frames_usize_to_q32(best_f as usize)
}

/// Attempts to spawn a new phase-aligned WSOLA grain when the grain timer expires.
pub fn try_spawn_wsola_grain(
    v: &mut SamplerVoice,
    zone: &SampleZone,
    grain_size_samples: f32,
    grain_overlap: f32,
    bounds_q32: (i64, i64),
) {
    v.next_grain_samples -= 1.0;
    if v.next_grain_samples <= 0.0 {
        let prev_pos = v
            .grains
            .iter()
            .filter(|g| g.active)
            .min_by_key(|g| g.phase)
            .map(crate::modules::sampler::types::WarpGrain::pos_q32);
        let aligned_pos =
            find_wsola_grain_start_q32(zone, v.pos_q32(), prev_pos, bounds_q32.0, bounds_q32.1);
        if let Some(grain) = v.grains.iter_mut().find(|g| !g.active) {
            grain.active = true;
            grain.set_pos_q32(aligned_pos);
            grain.phase = 0;
            grain.phase_inc = 1.0 / grain_size_samples;
            v.next_grain_samples = grain_size_samples / grain_overlap.max(1.0);
        } else {
            v.next_grain_samples = FALLBACK_GRAIN_SAMPLES;
        }
    }
}

/// Normalized amount (`1.0` = [`NORMALIZED_CUTOFF_FULL_SCALE_HZ`]) a Sampler `cutoff` value
/// stands for: values above [`NORMALIZED_CUTOFF_CEILING`] are Hz and are converted.
#[inline]
#[must_use]
pub fn normalized_cutoff(cutoff: f32) -> f32 {
    if cutoff > NORMALIZED_CUTOFF_CEILING {
        cutoff / NORMALIZED_CUTOFF_FULL_SCALE_HZ
    } else {
        cutoff
    }
}

/// Filter cutoff in Hz a Sampler `cutoff` value stands for (see [`normalized_cutoff`]).
#[inline]
#[must_use]
pub fn cutoff_hz(cutoff: f32) -> f32 {
    normalized_cutoff(cutoff) * NORMALIZED_CUTOFF_FULL_SCALE_HZ
}

// ── Arg structs ──

/// Discrete time-stretch / warp modes mapped from the normalized `[0.0, 1.0]` `time_stretch` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SamplerTimeStretchMode {
    /// Standard varispeed sample playback without BPM rate adjustment (`0.0`).
    Off,
    /// Classic turntable/tape BPM repitching: scales playback rate and pitch together by `bpm / base_bpm` (`~0.333`).
    Repitch,
    /// Time-domain transient-preserving granular overlap-add stretch (`~0.667`).
    Stretch,
    /// Spectral phase-vocoder (`ElastiqueStretch`) or high-overlap smooth warp (`1.0`).
    Warp,
}

const STRETCH_MODE_OFF_MAX: f32 = 0.167;
const STRETCH_MODE_STRETCH_MAX: f32 = 0.834;

impl SamplerTimeStretchMode {
    #[inline]
    #[must_use]
    pub fn from_param(value: f32) -> Self {
        if value < STRETCH_MODE_OFF_MAX {
            Self::Off
        } else if value < TIME_STRETCH_THRESHOLD {
            Self::Repitch
        } else if value < STRETCH_MODE_STRETCH_MAX {
            Self::Stretch
        } else {
            Self::Warp
        }
    }
}

pub struct SamplerStaticContext<'a> {
    pub engine_sample_rate: f32,
    pub storage: Option<&'a spin::Mutex<dyn crate::data_model::storage::Storage>>,
    pub sqrt_input_gain: f32,
    pub speed: f32,
    pub bpm_sync: f32,
    pub grain_size: f32,
    pub stretch_mode: SamplerTimeStretchMode,
    pub filter_type: crate::dsp::FilterType,
    pub release: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub filter_attack: f32,
    pub filter_decay: f32,
    pub filter_sustain: f32,
    pub filter_release: f32,
    pub filter_env_amount: f32,
    pub filter_keytrack: f32,
    pub sample_start: f32,
    pub sample_end: f32,
    pub loop_start: f32,
    pub loop_end: f32,
    pub linear_interpolation: bool,
    pub reverse_play_mode: super::super::ReversePlayMode,
    pub layer_b_cutoff: &'a [f32; 128],
    pub layer_b_resonance: &'a [f32; 128],
}

impl core::fmt::Debug for SamplerStaticContext<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SamplerStaticContext")
            .field("engine_sample_rate", &self.engine_sample_rate)
            .field("storage", &self.storage.map(|_| "Storage"))
            .field("sqrt_input_gain", &self.sqrt_input_gain)
            .field("speed", &self.speed)
            .field("bpm_sync", &self.bpm_sync)
            .field("grain_size", &self.grain_size)
            .field("filter_type", &self.filter_type)
            .field("release", &self.release)
            .field("attack", &self.attack)
            .field("decay", &self.decay)
            .field("sustain", &self.sustain)
            .field("filter_attack", &self.filter_attack)
            .field("filter_decay", &self.filter_decay)
            .field("filter_sustain", &self.filter_sustain)
            .field("filter_release", &self.filter_release)
            .field("filter_env_amount", &self.filter_env_amount)
            .field("filter_keytrack", &self.filter_keytrack)
            .finish()
    }
}

pub struct FilterCoeffsMut<'a> {
    pub gs: &'a mut [f32],
    pub ks: &'a mut [f32],
    pub a1s: &'a mut [f32],
    pub a2s: &'a mut [f32],
    pub a3s: &'a mut [f32],
    pub ladder_factors: &'a mut [f32],
}

pub struct FilterCoeffs<'a> {
    pub gs: &'a [f32],
    pub ks: &'a [f32],
    pub a1s: &'a [f32],
    pub a2s: &'a [f32],
    pub a3s: &'a [f32],
    pub ladder_factors: &'a [f32],
}

pub struct StandardVoiceArgs<'a> {
    pub chunk_frames: usize,
    pub chunk_start: usize,
    pub c_vals: &'a [f32],
    pub r_vals: &'a [f32],
    pub coeffs: &'a FilterCoeffs<'a>,
    pub out_channels: usize,
    pub out_raw: &'a mut [f32],

    pub vocoder_done: &'a [bool],
    pub voice_pitch_factors: &'a [f32],
    pub speed_in: f32,
    pub context: &'a ProcessContext<'a>,
}

pub struct VoiceSpecificArgs<'a> {
    pub v: &'a mut SamplerVoice,
    pub zone: &'a SampleZone,
    pub pitch_factor: f32,
    pub sr_ratio: f32,
    pub db_gain: f32,
    pub left_pan: f32,
    pub right_pan: f32,
    pub total_frames: usize,
}

#[cfg(feature = "time-stretch")]
pub struct TimeStretchVoiceArgs<'a> {
    pub chunk_frames: usize,
    pub chunk_start: usize,
    pub c_vals: &'a [f32],
    pub r_vals: &'a [f32],
    pub coeffs: &'a FilterCoeffs<'a>,
    pub out_channels: usize,
    pub out_raw: &'a mut [f32],
    pub bpm: f32,
    pub vocoder_done: &'a mut [bool],
    pub voice_pitch_factors: &'a [f32],
    pub context: &'a ProcessContext<'a>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q32(v: f64) -> i64 {
        crate::fast_math::f64_to_i64_q32_32_soft_free(v)
    }

    #[test]
    fn test_ping_pong_reflect_within_bounds() {
        let (pos, reversed) = ping_pong_reflect_q32(q32(5.0), q32(0.0), q32(10.0));
        assert_eq!(pos, q32(5.0));
        assert!(!reversed);
    }

    #[test]
    fn test_ping_pong_reflect_overshoot_forward() {
        let (pos, reversed) = ping_pong_reflect_q32(q32(12.0), q32(0.0), q32(10.0));
        // 12 overshoots by 2, so should reflect: 10 - 2 = 8
        assert_eq!(pos, q32(8.0));
        assert!(reversed);
    }

    #[test]
    fn test_ping_pong_reflect_double_bounce() {
        let (pos, reversed) = ping_pong_reflect_q32(q32(22.0), q32(0.0), q32(10.0));
        // 22 = 2 full periods, so back to 2.0, forward direction
        assert_eq!(pos, q32(2.0));
        assert!(!reversed);
    }

    #[test]
    fn test_ping_pong_reflect_undershoot_and_extremes() {
        let (pos, reversed) = ping_pong_reflect_q32(q32(-2.0), q32(0.0), q32(10.0));
        assert_eq!(pos, q32(2.0));
        assert!(reversed);

        let (pos2, reversed2) = ping_pong_reflect_q32(q32(-12.0), q32(0.0), q32(10.0));
        assert_eq!(pos2, q32(8.0));
        assert!(!reversed2);

        // Extreme i64 values must never overflow or panic.
        let (ext_pos, _ext_rev) = ping_pong_reflect_q32(i64::MIN, 0, q32(10.0));
        assert!((0..=q32(10.0)).contains(&ext_pos));
        let (ext_pos2, _ext_rev2) = ping_pong_reflect_q32(i64::MAX, 0, q32(10.0));
        assert!((0..=q32(10.0)).contains(&ext_pos2));
    }

    #[test]
    fn test_ping_pong_reflect_zero_length() {
        let (pos, reversed) = ping_pong_reflect_q32(q32(5.0), q32(3.0), q32(3.0));
        assert_eq!(pos, q32(3.0));
        assert!(!reversed);
    }

    #[test]
    fn test_ping_pong_reflect_negative_length() {
        let (pos, reversed) = ping_pong_reflect_q32(q32(5.0), q32(10.0), q32(3.0));
        assert_eq!(pos, q32(10.0));
        assert!(!reversed);
    }

    #[test]
    fn test_constants_values() {
        assert!((TIME_STRETCH_THRESHOLD - 0.5).abs() < 1e-6);
        assert!((MS_TO_SECONDS - 1000.0).abs() < 1e-6);
        assert!((GRAIN_OVERLAP - 2.0).abs() < 1e-6);
        assert!((MIN_RELEASE_TIME - 0.005).abs() < 1e-6);
        assert!((LADDER_RESONANCE_SCALING - 3.95).abs() < 1e-6);
    }
}
