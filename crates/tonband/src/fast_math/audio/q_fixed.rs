use super::{
    F32_EXP_MASK, F32_IMPLICIT_ONE, F32_MANTISSA_BITS, F32_MANTISSA_MASK, F32_SIGN_BIT,
    F64_EXP_INF_NAN, F64_EXP_MASK, F64_EXP_SHIFT, F64_IMPLICIT_ONE, F64_MANT_MASK,
    F64_TO_F32_EXP_REBIAS, F64_TO_F32_MANT_SHIFT,
};

// ── Soft-Float-Free IEEE-754 & Fixed-Point Musical Timing Helpers ────────────

const F64_SIGN_BIT: u64 = 0x8000_0000_0000_0000;
const F64_ABS_MASK: u64 = 0x7FFF_FFFF_FFFF_FFFF;
const F64_INF_BITS: u64 = 0x7FF0_0000_0000_0000;
const F64_QNAN_BITS: u64 = 0x7FF8_0000_0000_0000;
const F64_EXP_BIAS: u64 = 1023;
const F32_SUBNORMAL_EXP_BIAS: u32 = 126;
const F32_EXP_BIAS_WITH_MANT: i32 = 150;
const F32_MANT_LEAD_ZEROS_OFFSET: u32 = 8;
const INV_2_POW_32_F32: f32 = 1.0 / 4_294_967_296.0;
const SECONDS_PER_MINUTE_U64: u64 = 60;
const SECONDS_PER_STEP_AT_1BPM_U128: u128 = 15;

/// Bit shift for Q32.32 / Q31.32 fixed-point values (`1.0 == 1 << 32`).
pub const Q32_SHIFT: u32 = 32;
/// Unsigned Q32.32 unit constant (`1.0`).
pub const Q32_ONE_U64: u64 = 1_u64 << Q32_SHIFT;
/// Signed Q31.32 unit constant (`1.0`).
pub const Q32_ONE_I64: i64 = 1_i64 << Q32_SHIFT;
/// Signed Q31.32 half-unit constant (`0.5`).
pub const Q32_HALF_I64: i64 = 1_i64 << (Q32_SHIFT - 1);
/// Bit shift for signed Q63.64 fixed-point values (`1.0 == 1 << 64`).
pub const Q64_SHIFT: u32 = 64;
/// Signed Q63.64 unit constant (`1.0`).
pub const Q64_ONE_I128: i128 = 1_i128 << Q64_SHIFT;

/// Bit-exact IEEE-754 `f32 -> f64` widening using pure integer bit operations (`0` `__aeabi_f2d`).
#[inline]
#[must_use]
pub const fn f32_to_f64_soft_free(value: f32) -> f64 {
    let bits = value.to_bits();
    let sign64 = ((bits & F32_SIGN_BIT) as u64) << 32;
    let exp32 = (bits >> F32_MANTISSA_BITS) & F32_EXP_MASK;
    let mant32 = bits & F32_MANTISSA_MASK;

    if exp32 == F32_EXP_MASK {
        return if mant32 == 0 {
            f64::from_bits(sign64 | F64_INF_BITS)
        } else {
            f64::from_bits(sign64 | F64_QNAN_BITS | ((mant32 as u64) << F64_TO_F32_MANT_SHIFT))
        };
    }
    if exp32 == 0 {
        if mant32 == 0 {
            return f64::from_bits(sign64);
        }
        let norm_shift = mant32.leading_zeros() - F32_MANT_LEAD_ZEROS_OFFSET;
        let exp64 = F64_EXP_BIAS - (F32_SUBNORMAL_EXP_BIAS as u64) - (norm_shift as u64);
        let mant64 = (((mant32 << norm_shift) & F32_MANTISSA_MASK) as u64) << F64_TO_F32_MANT_SHIFT;
        return f64::from_bits(sign64 | (exp64 << F64_EXP_SHIFT) | mant64);
    }
    let exp64 = (exp32 as u64) + (F64_TO_F32_EXP_REBIAS as u64);
    let mant64 = (mant32 as u64) << F64_TO_F32_MANT_SHIFT;
    f64::from_bits(sign64 | (exp64 << F64_EXP_SHIFT) | mant64)
}

/// Returns `true` iff `value` is finite (`0` `__aeabi_dcmp*` calls).
#[inline]
#[must_use]
pub const fn f64_is_finite_soft_free(value: f64) -> bool {
    (value.to_bits() & F64_INF_BITS) != F64_INF_BITS
}

/// Returns `true` iff `value` is `NaN` (`0` `__aeabi_dcmp*` calls).
#[inline]
#[must_use]
pub const fn f64_is_nan_soft_free(value: f64) -> bool {
    (value.to_bits() & F64_ABS_MASK) > F64_INF_BITS
}

/// Returns `true` iff `value > 0.0` (`0` `__aeabi_dcmp*` calls).
#[inline]
#[must_use]
pub const fn f64_is_pos_soft_free(value: f64) -> bool {
    let bits = value.to_bits();
    let abs = bits & F64_ABS_MASK;
    (bits & F64_SIGN_BIT) == 0 && abs > 0 && abs <= F64_INF_BITS
}

/// Bit-exact IEEE-754 `a == b` for `f64` (`0` `__aeabi_dcmpeq` calls).
#[inline]
#[must_use]
pub const fn f64_eq_soft_free(a: f64, b: f64) -> bool {
    let ab = a.to_bits();
    let bb = b.to_bits();
    let abs_a = ab & F64_ABS_MASK;
    let abs_b = bb & F64_ABS_MASK;
    if abs_a > F64_INF_BITS || abs_b > F64_INF_BITS {
        return false;
    }
    ab == bb || (abs_a | abs_b) == 0
}

/// Bit-exact IEEE-754 `PartialOrd::partial_cmp` for `f64` (`0` `__aeabi_dcmp*` calls).
#[inline]
#[must_use]
pub const fn f64_partial_cmp_soft_free(a: f64, b: f64) -> Option<core::cmp::Ordering> {
    let ab = a.to_bits();
    let bb = b.to_bits();
    let abs_a = ab & F64_ABS_MASK;
    let abs_b = bb & F64_ABS_MASK;
    if abs_a > F64_INF_BITS || abs_b > F64_INF_BITS {
        return None;
    }
    if (abs_a | abs_b) == 0 {
        return Some(core::cmp::Ordering::Equal);
    }
    let ka = if (ab & F64_SIGN_BIT) != 0 {
        !ab
    } else {
        ab ^ F64_SIGN_BIT
    };
    let kb = if (bb & F64_SIGN_BIT) != 0 {
        !bb
    } else {
        bb ^ F64_SIGN_BIT
    };
    if ka < kb {
        Some(core::cmp::Ordering::Less)
    } else if ka > kb {
        Some(core::cmp::Ordering::Greater)
    } else {
        Some(core::cmp::Ordering::Equal)
    }
}

/// Converts a positive `u128` magnitude scaled by `2^(exp_bias - 1023)` into round-to-nearest-even `f64`.
#[inline]
#[must_use]
const fn u128_scaled_to_f64_soft_free(mag: u128, exp_bias: u64) -> f64 {
    if mag == 0 {
        return f64::from_bits(0);
    }
    let msb = mag.ilog2();
    let exp = exp_bias + (msb as u64);
    if msb <= F64_EXP_SHIFT {
        let mant = ((mag as u64) << (F64_EXP_SHIFT - msb)) & F64_MANT_MASK;
        return f64::from_bits((exp << F64_EXP_SHIFT) | mant);
    }
    let rshift = msb - F64_EXP_SHIFT;
    let shifted = (mag >> rshift) as u64;
    let guard = ((mag >> (rshift - 1)) & 1) as u64;
    let sticky = if rshift > 1 {
        ((mag & ((1_u128 << (rshift - 1)) - 1)) != 0) as u64
    } else {
        0
    };
    let round_up = guard & (sticky | (shifted & 1));
    f64::from_bits(((exp << F64_EXP_SHIFT) | (shifted & F64_MANT_MASK)) + round_up)
}

#[inline]
#[must_use]
const fn signed_u128_to_f64_soft_free(neg: bool, mag: u128, exp_bias: u64) -> f64 {
    let f = u128_scaled_to_f64_soft_free(mag, exp_bias);
    if neg && mag != 0 {
        f64::from_bits(f.to_bits() | F64_SIGN_BIT)
    } else {
        f
    }
}

#[inline]
#[must_use]
const fn signed_u128_to_i128_sat(neg: bool, mag: u128) -> i128 {
    if neg {
        if mag >= (1_u128 << 127) {
            i128::MIN
        } else {
            -(mag as i128)
        }
    } else if mag >= (i128::MAX as u128) {
        i128::MAX
    } else {
        mag as i128
    }
}

/// Bit-exact IEEE-754 `u64 -> f64` (`0` `__aeabi_ul2d` calls).
#[inline]
#[must_use]
pub const fn u64_to_f64_soft_free(value: u64) -> f64 {
    u128_scaled_to_f64_soft_free(value as u128, F64_EXP_BIAS)
}

/// Bit-exact IEEE-754 `i64 -> f64` (`0` `__aeabi_l2d` calls).
#[inline]
#[must_use]
pub const fn i64_to_f64_soft_free(value: i64) -> f64 {
    signed_u128_to_f64_soft_free(value < 0, value.unsigned_abs() as u128, F64_EXP_BIAS)
}

/// Bit-exact round-to-nearest-even unsigned Q32.32 `u64 -> f64` (`0` soft-float calls).
#[inline]
#[must_use]
pub const fn u64_q32_32_to_f64_soft_free(q: u64) -> f64 {
    u128_scaled_to_f64_soft_free(q as u128, F64_EXP_BIAS - (Q32_SHIFT as u64))
}

/// Bit-exact round-to-nearest-even signed Q31.32 `i64 -> f64` (`0` soft-float calls).
#[inline]
#[must_use]
pub const fn i64_q32_32_to_f64_soft_free(q: i64) -> f64 {
    signed_u128_to_f64_soft_free(
        q < 0,
        q.unsigned_abs() as u128,
        F64_EXP_BIAS - (Q32_SHIFT as u64),
    )
}

/// Bit-exact round-to-nearest-even signed Q63.64 `i128 -> f64` (`0` soft-float calls).
#[inline]
#[must_use]
pub const fn i128_q64_to_f64_soft_free(q: i128) -> f64 {
    signed_u128_to_f64_soft_free(q < 0, q.unsigned_abs(), F64_EXP_BIAS - (Q64_SHIFT as u64))
}

/// Converts a non-negative `f64` bit pattern (sign already stripped) to round-to-nearest-even
/// `u128` scaled by `2^frac_bits` (`frac_bits <= 64`).
#[inline]
#[must_use]
const fn f64_abs_bits_to_u128_scaled(abs_bits: u64, frac_bits: i32) -> u128 {
    let exp = ((abs_bits >> F64_EXP_SHIFT) & F64_EXP_MASK) as i32;
    let mant = abs_bits & F64_MANT_MASK;
    if exp == 0 {
        return 0;
    }
    if exp == F64_EXP_INF_NAN {
        return if mant == 0 { u128::MAX } else { 0 };
    }
    let sig = F64_IMPLICIT_ONE | mant;
    let shift = exp - ((F64_EXP_BIAS as i32) + (F64_EXP_SHIFT as i32) - frac_bits);
    if shift >= 76 {
        return u128::MAX;
    }
    if shift >= 0 {
        return (sig as u128) << (shift as u32);
    }
    if shift > -54 {
        let rshift = (-shift) as u32;
        let quot = sig >> rshift;
        let guard = (sig >> (rshift - 1)) & 1;
        let sticky = if rshift > 1 {
            ((sig & ((1_u64 << (rshift - 1)) - 1)) != 0) as u64
        } else {
            0
        };
        return (quot + (guard & (sticky | (quot & 1)))) as u128;
    }
    0
}

/// Converts non-negative `f64` to Q32.32 `u64` (round-to-nearest-even; `<= 0`/NaN -> `0`, overflow -> `u64::MAX`).
#[inline]
#[must_use]
pub const fn f64_to_u64_q32_32_soft_free(value: f64) -> u64 {
    let bits = value.to_bits();
    if (bits & F64_SIGN_BIT) != 0 {
        return 0;
    }
    let mag = f64_abs_bits_to_u128_scaled(bits & F64_ABS_MASK, Q32_SHIFT as i32);
    if mag >= (u64::MAX as u128) {
        u64::MAX
    } else {
        mag as u64
    }
}

#[inline]
#[must_use]
const fn signed_u128_to_i64_sat(neg: bool, mag: u128) -> i64 {
    if neg {
        if mag >= (1_u128 << 63) {
            i64::MIN
        } else {
            -(mag as i64)
        }
    } else if mag >= (i64::MAX as u128) {
        i64::MAX
    } else {
        mag as i64
    }
}

/// Converts signed `f64` to Q31.32 `i64` (round-to-nearest-even; NaN -> `0`, saturates to `i64::MIN..=i64::MAX`).
#[inline]
#[must_use]
pub const fn f64_to_i64_q32_32_soft_free(value: f64) -> i64 {
    let bits = value.to_bits();
    let mag = f64_abs_bits_to_u128_scaled(bits & F64_ABS_MASK, Q32_SHIFT as i32);
    signed_u128_to_i64_sat((bits & F64_SIGN_BIT) != 0, mag)
}

/// Converts signed `f64` to Q63.64 `i128` (exact for all 53 significand bits in musical ranges; `0` soft-float).
#[inline]
#[must_use]
pub const fn f64_to_i128_q64_soft_free(value: f64) -> i128 {
    let bits = value.to_bits();
    let mag = f64_abs_bits_to_u128_scaled(bits & F64_ABS_MASK, Q64_SHIFT as i32);
    signed_u128_to_i128_sat((bits & F64_SIGN_BIT) != 0, mag)
}

/// Converts `f32` to signed Q31.32 `i64` with zero soft-float calls.
#[inline]
#[must_use]
pub const fn f32_to_i64_q32_32_soft_free(value: f32) -> i64 {
    f64_to_i64_q32_32_soft_free(f32_to_f64_soft_free(value))
}

/// Converts non-negative `f32` to unsigned Q32.32 `u64` with zero soft-float calls.
#[inline]
#[must_use]
pub const fn f32_to_u64_q32_32_soft_free(value: f32) -> u64 {
    f64_to_u64_q32_32_soft_free(f32_to_f64_soft_free(value))
}

/// Fast hardware-FPU conversion from unsigned Q32.32 `u64` to `f32` (`0` soft-float calls).
#[inline]
#[must_use]
pub const fn u64_q32_32_to_f32_soft_free(q: u64) -> f32 {
    ((q >> Q32_SHIFT) as u32) as f32 + ((q as u32) as f32) * INV_2_POW_32_F32
}

/// Fast hardware-FPU conversion from signed Q31.32 `i64` to `f32` (`0` soft-float calls).
#[inline]
#[must_use]
pub const fn i64_q32_32_to_f32_soft_free(q: i64) -> f32 {
    ((q >> Q32_SHIFT) as i32) as f32 + ((q as u32) as f32) * INV_2_POW_32_F32
}

/// Multiplies two signed Q31.32 values with round-to-nearest and saturation.
#[inline]
#[must_use]
pub const fn q32_mul_i64(a: i64, b: i64) -> i64 {
    let prod = (a as i128) * (b as i128);
    let rounded_mag = (prod.unsigned_abs() + (Q32_HALF_I64 as u128)) >> Q32_SHIFT;
    signed_u128_to_i64_sat(prod < 0, rounded_mag)
}

/// Exact mathematical floor of a signed Q31.32 value.
#[inline]
#[must_use]
pub const fn q32_floor_int(q: i64) -> i64 {
    q >> Q32_SHIFT
}

/// Exact mathematical ceiling of a signed Q31.32 value.
#[inline]
#[must_use]
pub const fn q32_ceil_int(q: i64) -> i64 {
    q.saturating_add(Q32_ONE_I64 - 1) >> Q32_SHIFT
}

/// Exact round-half-away-from-zero (matching `libm::round`) of a signed Q31.32 value.
#[inline]
#[must_use]
pub const fn q32_round_int(q: i64) -> i64 {
    if q >= 0 {
        ((q as i128 + Q32_HALF_I64 as i128) >> Q32_SHIFT) as i64
    } else {
        -(((q.unsigned_abs() as u128 + Q32_HALF_I64 as u128) >> Q32_SHIFT) as i64)
    }
}

/// Extracts `(sign_neg, mantissa_u32, exp_unbiased_for_mant)` from a finite non-zero `f32`,
/// where `|x| == mant * 2^exp_unbiased`. Returns `None` for zero, infinity, or NaN.
#[inline]
#[must_use]
const fn decode_f32_exact(value: f32) -> Option<(bool, u32, i32)> {
    let bits = value.to_bits();
    let neg = (bits & F32_SIGN_BIT) != 0;
    let exp_raw = ((bits >> F32_MANTISSA_BITS) & F32_EXP_MASK) as i32;
    let mant_raw = bits & F32_MANTISSA_MASK;
    if exp_raw == (F32_EXP_MASK as i32) {
        return None;
    }
    if exp_raw == 0 {
        if mant_raw == 0 {
            return None;
        }
        return Some((neg, mant_raw, 1 - F32_EXP_BIAS_WITH_MANT));
    }
    Some((
        neg,
        mant_raw | F32_IMPLICIT_ONE,
        exp_raw - F32_EXP_BIAS_WITH_MANT,
    ))
}

/// Computes `round((num_scale * num_a * num_b / (den_scale * den)) * 2^64)` with `0.5 LSB` Q63.64
/// accuracy (`~2.7e-20` error) using pure integer `u128` arithmetic (`0` soft-float calls).
#[inline]
#[must_use]
pub const fn ratio_f32_to_q64_soft_free(
    num_scale: u128,
    num_a: f32,
    num_b: f32,
    den_scale: u64,
    den: f32,
) -> i128 {
    if num_scale == 0 || den_scale == 0 {
        return 0;
    }
    let Some((neg_a, ma, ea)) = decode_f32_exact(num_a) else {
        return 0;
    };
    let Some((neg_b, mb, eb)) = decode_f32_exact(num_b) else {
        return 0;
    };
    let Some((neg_d, md, ed)) = decode_f32_exact(den) else {
        return 0;
    };
    let neg = neg_a ^ neg_b ^ neg_d;
    let d = (den_scale as u128) * (md as u128);
    if d == 0 {
        return 0;
    }
    let m_ab = (ma as u64) * (mb as u64);
    let mut n = num_scale;
    let mut exp2 = ea + eb - ed + (Q64_SHIFT as i32);
    // Keep `n * m_ab` within u128 by shedding low bits only if `num_scale` is huge (> 2^79).
    while n > (u128::MAX / (m_ab as u128)) {
        n >>= 1;
        exp2 += 1;
    }
    let num = n * (m_ab as u128);
    let mut acc = num / d;
    let mut rem = num % d;

    if exp2 >= 0 {
        let mut left = exp2 as u32;
        while left > 0 {
            let lz = rem.leading_zeros();
            let capped = if lz > 64 { 64 } else { lz };
            let max_rem_shift = if capped < 1 { 1 } else { capped };
            let step = if left < max_rem_shift {
                left
            } else {
                max_rem_shift
            };
            if acc > (u128::MAX >> step) {
                return if neg { i128::MIN } else { i128::MAX };
            }
            let shifted_rem = rem << step;
            let q_part = shifted_rem / d;
            rem = shifted_rem % d;
            acc = (acc << step).saturating_add(q_part);
            left -= step;
        }
        if rem > (d >> 1) || (rem == (d >> 1) && (d & 1) == 0) {
            acc = acc.saturating_add(1);
        }
    } else {
        let rshift = (-exp2) as u32;
        if rshift >= 128 {
            return 0;
        }
        let half = 1_u128 << (rshift - 1);
        let mask = (1_u128 << rshift) - 1;
        let low = acc & mask;
        acc >>= rshift;
        if low > half || (low == half && rem > 0) || (low == half && (acc & 1) != 0) {
            acc = acc.saturating_add(1);
        }
    }

    signed_u128_to_i128_sat(neg, acc)
}

/// Exact Q63.64 samples-per-beat (`sample_rate * 60 / bpm`) with zero soft-float calls.
#[inline]
#[must_use]
pub const fn samples_per_beat_q64(sample_rate_hz: f32, bpm: f32) -> i128 {
    ratio_f32_to_q64_soft_free(SECONDS_PER_MINUTE_U64 as u128, sample_rate_hz, 1.0, 1, bpm)
}

/// Exact Q63.64 samples-per-16th-step (`sample_rate * 15 / bpm`) with zero soft-float calls.
#[inline]
#[must_use]
pub const fn samples_per_step_q64(sample_rate_hz: f32, bpm: f32) -> i128 {
    ratio_f32_to_q64_soft_free(SECONDS_PER_STEP_AT_1BPM_U128, sample_rate_hz, 1.0, 1, bpm)
}

/// Exact Q63.64 beat increment for `frames` at `(bpm, playback_speed, sample_rate_hz)` (`0` drift).
#[inline]
#[must_use]
pub const fn beats_delta_q64(
    frames: u64,
    bpm: f32,
    playback_speed: f32,
    sample_rate_hz: f32,
) -> i128 {
    ratio_f32_to_q64_soft_free(
        frames as u128,
        bpm,
        playback_speed,
        SECONDS_PER_MINUTE_U64,
        sample_rate_hz,
    )
}

/// Exact Q63.64 seconds for a signed sample count at `sample_rate_hz` (`0` soft-float calls).
#[inline]
#[must_use]
pub const fn samples_to_seconds_q64(samples: i64, sample_rate_hz: f32) -> i128 {
    let mag =
        ratio_f32_to_q64_soft_free(samples.unsigned_abs() as u128, 1.0, 1.0, 1, sample_rate_hz);
    if samples < 0 {
        mag.saturating_neg()
    } else {
        mag
    }
}

/// Multiplies two Q63.64 values and rounds the integer product half-away-from-zero to `i64`.
#[inline]
#[must_use]
pub const fn q64_mul_to_rounded_i64(a_q64: i128, b_q64: i128) -> i64 {
    let neg = (a_q64 < 0) ^ (b_q64 < 0);
    let ua = a_q64.unsigned_abs();
    let ub = b_q64.unsigned_abs();
    let a_hi = ua >> Q64_SHIFT;
    let a_lo = ua & (u64::MAX as u128);
    let b_hi = ub >> Q64_SHIFT;
    let b_lo = ub & (u64::MAX as u128);

    let lo_lo = (a_lo * b_lo) >> Q64_SHIFT;
    let mid_sum = a_hi * b_lo + a_lo * b_hi + lo_lo;
    let int_part = a_hi
        .saturating_mul(b_hi)
        .saturating_add(mid_sum.saturating_add(1_u128 << (Q64_SHIFT - 1)) >> Q64_SHIFT);
    signed_u128_to_i64_sat(neg, int_part)
}

/// Converts a Q63.64 beat position to rounded absolute samples (`round(beats * sr * 60 / bpm)`).
#[inline]
#[must_use]
pub const fn beats_q64_to_samples_round(beats_q64: i128, sample_rate_hz: f32, bpm: f32) -> i64 {
    q64_mul_to_rounded_i64(beats_q64, samples_per_beat_q64(sample_rate_hz, bpm))
}

/// Multiplies a signed Q63.64 value by a signed Q31.32 scale factor, returning Q63.64 (`0` soft-float).
#[inline]
#[must_use]
pub const fn q64_mul_q32(a_q64: i128, b_q32: i64) -> i128 {
    let hi = a_q64 >> Q32_SHIFT;
    let lo = a_q64 & ((1_i128 << Q32_SHIFT) - 1);
    let Some(hi_prod) = hi.checked_mul(b_q32 as i128) else {
        let neg = (a_q64 < 0) ^ (b_q32 < 0);
        return if neg { i128::MIN } else { i128::MAX };
    };
    hi_prod.saturating_add((lo * (b_q32 as i128)) >> Q32_SHIFT)
}

/// Divides two signed Q63.64 values and returns the exact Q63.64 quotient (`0` soft-float).
#[inline]
#[must_use]
pub const fn q64_div_to_q64(num_q64: i128, den_q64: i128) -> i128 {
    if den_q64 == 0 || num_q64 == 0 {
        return 0;
    }
    let neg = (num_q64 < 0) ^ (den_q64 < 0);
    let un = num_q64.unsigned_abs();
    let ud = den_q64.unsigned_abs();
    let int_part = un / ud;
    let mut rem = un % ud;
    let mut frac = 0_u128;
    let mut left = Q64_SHIFT;
    while left > 0 {
        if rem == 0 {
            frac <<= left;
            break;
        }
        let step = if left < rem.leading_zeros() {
            left
        } else {
            rem.leading_zeros()
        };
        let shifted = rem << step;
        frac = (frac << step) | (shifted / ud);
        rem = shifted % ud;
        left -= step;
    }
    if rem > (ud >> 1) || (rem == (ud >> 1) && (ud & 1) == 0 && (frac & 1) != 0) {
        frac = frac.saturating_add(1);
    }
    let mag = if int_part >= (1_u128 << 63) {
        u128::MAX
    } else {
        (int_part << Q64_SHIFT).saturating_add(frac)
    };
    signed_u128_to_i128_sat(neg, mag)
}
