//! Fixed-point Q31.32 grain cursor, windowing, and spawn parameter types for [`super::GranularNode`].

use serde::{Deserialize, Serialize};

/// Reciprocal of `12.0` semitones per octave for pure-`f32` `exp2_exact_f32` pitch scaling.
pub(super) const INV_SEMITONES_PER_OCTAVE: f32 = 1.0 / 12.0;
/// Scale factor (`2^-24`) converting the top 24 fractional bits of `pos_q32` into `[0.0, 1.0)`.
pub(super) const INV_Q24_F32: f32 = 1.0 / 16_777_216.0;
/// Bit shift (`32`) separating integer frame index and fractional bits in Q31.32 fixed-point.
pub(super) const Q32_FRAME_SHIFT: u32 = 32;
/// Bit shift (`8`) mapping 32 fractional bits down to an exact 24-bit `f32` mantissa integer.
pub(super) const Q32_FRAC_TO_U24_SHIFT: u32 = 8;

const F32_SIGN_MASK: u32 = 0x8000_0000;
const F32_MANT_BITS: u32 = 23;
const F32_EXP_FIELD_MASK: u32 = 0xFF;
const F32_MANT_FIELD_MASK: u32 = 0x007F_FFFF;
const F32_HIDDEN_BIT: u32 = 0x0080_0000;
/// Biased exponent (`127 + 31 = 158`) at which `|val| >= 2^31` overflows signed Q31.32 `i64`.
const F32_Q32_OVERFLOW_EXP: i32 = 158;
/// Minimum biased exponent (`127 - 33 = 94`) whose Q31.32 magnitude can round to `>= 1`.
const F32_Q32_MIN_NONZERO_EXP: i32 = 94;
/// Shift offset (`127 + 23 - 32 = 118`) mapping `mant * 2^(exp - 150)` to `mant * 2^(exp - 118)` (`* 2^32`).
const F32_TO_Q32_SHIFT_BIAS: i32 = 118;

/// Converts an `f32` frame position or step into signed Q31.32 fixed-point (`i64`) using pure
/// integer IEEE-754 bit extraction (`0` `f64` and `0` `__aeabi_f2lz` soft-float calls).
///
/// Maps `NaN`, `-Inf`, and `<= -2^31` to `i64::MIN`, and `+Inf` / `>= +2^31` to `i64::MAX`.
#[inline]
#[must_use]
pub(super) const fn f32_to_q32_i64(value: f32) -> i64 {
    let bits = value.to_bits();
    let sign = (bits & F32_SIGN_MASK) != 0;
    let exp_raw = ((bits >> F32_MANT_BITS) & F32_EXP_FIELD_MASK) as i32;
    let mant_bits = bits & F32_MANT_FIELD_MASK;
    if exp_raw == (F32_EXP_FIELD_MASK as i32) {
        return if mant_bits != 0 || sign {
            i64::MIN
        } else {
            i64::MAX
        };
    }
    if exp_raw < F32_Q32_MIN_NONZERO_EXP {
        return 0;
    }
    if exp_raw >= F32_Q32_OVERFLOW_EXP {
        return if sign { i64::MIN } else { i64::MAX };
    }
    let mant = (mant_bits | F32_HIDDEN_BIT) as u64;
    let shift = exp_raw - F32_TO_Q32_SHIFT_BIAS;
    let mag = if shift >= 0 {
        (mant << (shift as u32)) as i64
    } else {
        let rshift = (-shift) as u32;
        ((mant + (1_u64 << (rshift - 1))) >> rshift) as i64
    };
    if sign { -mag } else { mag }
}

/// Parameters required to initialize a newly spawned granular cloud grain.
pub(super) struct GrainSpawnParams<'a> {
    pub(super) pos_pct: f32,
    pub(super) spray_pct: f32,
    pub(super) size_ms: f32,
    pub(super) pitch_shift: f32,
    pub(super) velocity_gain: f32,
    pub(super) channel: u8,
    pub(super) pan_spray: f32,
    pub(super) sample_len: f32,
    pub(super) asset_sr: f32,
    pub(super) grain_limit: usize,
    pub(super) sample_data: &'a [f32],
    pub(super) sample_channels: u32,
}

#[inline]
const fn frame_mono_sample(sample_data: &[f32], frame_idx: usize, stride: usize) -> f32 {
    let base = frame_idx * stride;
    if stride >= 2 {
        f32::midpoint(sample_data[base], sample_data[base + 1])
    } else {
        sample_data[base]
    }
}

/// Scans backward up to `MAX_ZC_SCAN` frames (wrapping across `sample_limit`) for a rising zero-crossing
/// on the symmetric mono sum (`0.5 * (L + R)` for stereo) and returns its sub-sample frame index in `[0.0, sample_limit)`.
#[inline]
#[must_use]
fn find_recent_rising_zc(
    sample_data: &[f32],
    stride: usize,
    sample_limit: usize,
    start_idx: usize,
) -> Option<f32> {
    const MAX_ZC_SCAN: usize = 256;
    const MIN_SLOPE_EPS: f32 = 1.0e-6;
    let scan_len = MAX_ZC_SCAN.min(sample_limit.saturating_sub(2));
    let mut cur = start_idx % sample_limit;
    for _ in 0..scan_len {
        let prev = if cur > 0 { cur - 1 } else { sample_limit - 1 };
        let s0 = frame_mono_sample(sample_data, prev, stride);
        let s1 = frame_mono_sample(sample_data, cur, stride);
        if s0 <= 0.0 && s1 > 0.0 {
            let slope = s1 - s0;
            let frac = if slope > MIN_SLOPE_EPS {
                (-s0 / slope).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut zc = (prev as f32) + frac;
            if zc >= (sample_limit as f32) {
                zc -= sample_limit as f32;
            }
            return Some(zc);
        }
        cur = prev;
    }
    None
}

/// Phase-locks a newly spawned forward grain (`step_q32 > 0`) to any active sibling grain sharing
/// the same playback step by matching sub-sample offset from the local rising zero-crossing.
#[must_use]
pub(super) fn align_forward_grain_phase(
    grains: &[Grain],
    sample_data: &[f32],
    sample_channels: u32,
    raw_pos_frames: f32,
    step_q32: i64,
    travel_frames: f32,
) -> f32 {
    const MIN_PHASE_LOCK_FRAMES: usize = 128;
    const STEP_TOLERANCE_Q32: i64 = 1_i64 << 20;
    let stride = (sample_channels.max(1)) as usize;
    let sample_limit = sample_data.len() / stride;
    if step_q32 <= 0 || sample_limit < MIN_PHASE_LOCK_FRAMES {
        return raw_pos_frames;
    }
    let Some(ref_grain) = grains.iter().find(|g| {
        g.active && g.pos_q32 >= 0 && (g.step_q32 - step_q32).abs() <= STEP_TOLERANCE_Q32
    }) else {
        return raw_pos_frames;
    };

    let ref_idx = (((ref_grain.pos_q32 as u64) >> Q32_FRAME_SHIFT) as usize) % sample_limit;
    let ref_frac = (((ref_grain.pos_q32 as u32) >> Q32_FRAC_TO_U24_SHIFT) as f32) * INV_Q24_F32;
    let ref_pos = (ref_idx as f32) + ref_frac;

    let Some(ref_zc) = find_recent_rising_zc(sample_data, stride, sample_limit, ref_idx) else {
        return raw_pos_frames;
    };
    let target_idx = (raw_pos_frames.max(0.0) as usize) % sample_limit;
    let Some(target_zc) = find_recent_rising_zc(sample_data, stride, sample_limit, target_idx)
    else {
        return raw_pos_frames;
    };

    let len_f = sample_limit as f32;
    let mut phase_offset = ref_pos - ref_zc;
    if phase_offset < 0.0 {
        phase_offset += len_f;
    }
    let mut aligned = target_zc + phase_offset;
    if aligned >= len_f {
        aligned -= len_f;
    }
    if len_f > travel_frames + 2.0
        && aligned + travel_frames >= len_f - 1.0
        && let Some(earlier_zc) = find_recent_rising_zc(
            sample_data,
            stride,
            sample_limit,
            ((len_f - travel_frames - 2.0).max(0.0)) as usize,
        )
    {
        let candidate = earlier_zc + phase_offset;
        if candidate >= 0.0 && candidate + travel_frames < len_f {
            return candidate;
        }
    }
    aligned.clamp(0.0, (len_f - 1.0).max(0.0))
}

/// `GrainEnvelope` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum GrainEnvelope {
    #[default]
    Hann,
    Triangular,
    Gaussian,
}

/// A single grain of audio in the Granular synthesis engine.
#[derive(Debug, Clone, Default)]
pub(super) struct Grain {
    pub(super) active: bool,
    /// Signed Q31.32 fixed-point sample frame cursor (`1 frame == 1 << 32`, zero `f64` soft-float).
    pub(super) pos_q32: i64,
    /// Signed Q31.32 fixed-point playback step (`speed * 2^32`, zero `f64` soft-float).
    pub(super) step_q32: i64,
    /// Current phase of the envelope (0.0 to 1.0).
    pub(super) phase: f32,
    /// Amount to advance phase per frame (`1.0 / length_in_samples`).
    pub(super) phase_inc: f32,
    /// Spatial coefficients (`Stereo: [L, R, 0, 0]`, `Ambisonics: [W, X, Y, Z]`).
    pub(super) spatial_coeffs: [f32; 4],
    /// Grain envelope shape.
    pub(super) envelope: GrainEnvelope,
    /// Owning MIDI channel (`0..=15`) for channel-scoped `CC 120` silencing.
    pub(super) channel: u8,
}

impl Grain {
    #[cfg(test)]
    #[inline]
    #[must_use]
    pub(super) fn speed_f32(&self) -> f32 {
        const INV_Q32_F32: f32 = 1.0 / 4_294_967_296.0;
        (self.step_q32 as f32) * INV_Q32_F32
    }

    /// Applies selected window based on the current phase using fast mathematical approximations.
    #[inline(always)]
    #[must_use]
    pub(super) fn window(&self) -> f32 {
        match self.envelope {
            GrainEnvelope::Hann => 0.5 * (1.0 - crate::fast_math::fast_cos_norm(self.phase)),
            GrainEnvelope::Triangular => 1.0 - 2.0 * (self.phase - 0.5).abs(),
            GrainEnvelope::Gaussian => {
                const GAUSS_SIGMA: f32 = 0.15;
                const GAUSS_INV_SIGMA: f32 = 1.0 / GAUSS_SIGMA;
                const GAUSS_HALF_SPAN: f32 = 0.5 * GAUSS_INV_SIGMA;
                const GAUSS_EDGE_ARG: f32 = -0.5 * GAUSS_HALF_SPAN * GAUSS_HALF_SPAN;
                let g0 = crate::fast_math::fast_exp(GAUSS_EDGE_ARG);
                let x = (self.phase - 0.5) * GAUSS_INV_SIGMA;
                ((crate::fast_math::fast_exp(-0.5 * x * x) - g0) / (1.0 - g0)).clamp(0.0, 1.0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::f32_to_q32_i64;
    use crate::fast_math::Q32_ONE_I64;

    #[test]
    fn test_f32_to_q32_i64_exactness_and_nonfinite_saturation() {
        assert_eq!(f32_to_q32_i64(0.0), 0);
        assert_eq!(f32_to_q32_i64(-0.0), 0);
        assert_eq!(f32_to_q32_i64(1.0), Q32_ONE_I64);
        assert_eq!(f32_to_q32_i64(-1.0), -Q32_ONE_I64);
        assert_eq!(f32_to_q32_i64(0.5), Q32_ONE_I64 / 2);
        assert_eq!(f32_to_q32_i64(-0.25), -(Q32_ONE_I64 / 4));
        assert_eq!(f32_to_q32_i64(f32::NAN), i64::MIN);
        assert_eq!(f32_to_q32_i64(f32::NEG_INFINITY), i64::MIN);
        assert_eq!(f32_to_q32_i64(f32::INFINITY), i64::MAX);
        assert_eq!(f32_to_q32_i64(1.0e12), i64::MAX);
        assert_eq!(f32_to_q32_i64(-1.0e12), i64::MIN);
        let ratio = 432.0_f32 / 440.0_f32;
        let q32 = f32_to_q32_i64(ratio);
        let roundtrip = (q32 as f64) / 4_294_967_296.0;
        assert!((roundtrip - f64::from(ratio)).abs() < 1.0e-9);
    }
}
