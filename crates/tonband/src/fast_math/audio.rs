use crate::fast_math::{exp::fast_exp, ext::FastMathExt};

// ── MIDI / Pitch ─────────────────────────────────────────────────────────────

/// Base frequencies for MIDI notes `0..12` (`C-1..B-1`, where `A-1 = 13.75 Hz = 440 / 32`).
///
/// Multiplying by exact powers of `2.0` only increments the IEEE-754 exponent with zero rounding,
/// yielding exact equal-temperament `440 * 2^((n - 69) / 12)` across all 128 MIDI notes.
const MIDI_OCTAVE_BASE_HZ: [f32; 12] = [
    8.175_799,
    8.661_957,
    9.177_024,
    9.722_718,
    10.300_861,
    10.913_383,
    11.562_325_5,
    12.249_857,
    12.978_271_5,
    13.75,
    14.567_617,
    15.433_853,
];

/// Precomputed MIDI note to frequency table (A4 = 440 Hz).
///
/// `MIDI_FREQ_TABLE[n] = 440 * 2^((n - 69) / 12)` for n in 0..128.
const MIDI_FREQ_TABLE: [f32; 128] = {
    let mut table = [0.0_f32; 128];
    let mut i = 0;
    while i < 128 {
        let octave = (i / 12) as u32;
        let semitone = i % 12;
        table[i] = MIDI_OCTAVE_BASE_HZ[semitone] * ((1_u32 << octave) as f32);
        i += 1;
    }
    table
};

/// Convert a MIDI note number (0–127) to frequency using a precomputed table.
///
/// Returns the exact equal-temperament frequency for the given note.
#[inline]
#[must_use]
pub fn midi_note_to_freq(note: u8) -> f32 {
    MIDI_FREQ_TABLE[(note as usize).min(127)]
}

/// Convert a fractional MIDI note to frequency with geometric (log-Hz) interpolation.
///
/// Supports pitch bend and fractional note values with `< 0.001 cents` error across `[0, 127]`.
/// For integer notes, this is equivalent to `midi_note_to_freq`.
#[inline]
#[must_use]
pub fn midi_note_to_freq_f32(note: f32) -> f32 {
    const LN2_OVER_12: f32 = core::f32::consts::LN_2 / 12.0;
    const INV_6: f32 = 1.0 / 6.0;
    const MAX_MIDI_NOTE: f32 = 127.0;
    const MAX_MIDI_INDEX: u32 = 127;

    let clamped = if note.is_nan() {
        0.0
    } else {
        note.clamp(0.0, MAX_MIDI_NOTE)
    };
    let idx = clamped as u32;
    if idx >= MAX_MIDI_INDEX {
        return MIDI_FREQ_TABLE[MAX_MIDI_INDEX as usize];
    }
    let frac = clamped - idx as f32;
    let u = frac * LN2_OVER_12;
    let ratio = 1.0 + u * (1.0 + u * (0.5 + u * INV_6));
    MIDI_FREQ_TABLE[idx as usize] * ratio
}

/// Approximate `2^(semitones/12)` for pitch ratio computation.
///
/// Used for pitch bend, detune, and transposition.
#[inline]
#[must_use]
pub fn semitone_ratio(semitones: f32) -> f32 {
    crate::fast_math::exp::fast_exp2(semitones * (1.0 / 12.0))
}

// ── dB conversion ────────────────────────────────────────────────────────────

/// Convert decibels to linear gain: `10^(db/20)`.
///
/// Uses `fast_exp` internally: `10^(db/20) = exp(db * ln10/20)`.
#[inline]
#[must_use]
pub fn db_to_linear(db: f32) -> f32 {
    // 10^(db/20) = exp(db * ln(10)/20)
    // ln(10)/20 = 0.1151292546497023
    fast_exp(db * 0.115_129_254)
}

/// Convert linear gain to decibels: `20 * log10(linear)`.
///
/// Uses `fast_log2` internally. Returns `NEG_INFINITY` for `linear <= 0.0`.
#[inline]
#[must_use]
pub fn fast_linear_to_db(linear: f32) -> f32 {
    linear.fast_log2() * 6.020_6
}

// ── Zero-f64 u64 Phase Accumulator Helpers ───────────────────────────────────

/// Scale factor (`2^-24`) mapping the top 24 bits of a `u64` phase accumulator into `[0.0, 1.0)`.
const INV_24BIT_PHASE_SCALE: f32 = 1.0 / 16_777_216.0;
/// Right-shift extracting the top 24 fractional cycle bits from a `u64` phase accumulator.
const U64_PHASE_TO_24BIT_SHIFT: u32 = 40;
/// Upper bound below `1.0` in `f32` (`1.0 - 2^-24`) keeping normalized ratios strictly in `[0.0, 1.0)`.
const MAX_UNIT_PHASE_RATIO_F32: f32 = 0.999_999_94;
const F32_SIGN_BIT: u32 = 0x8000_0000;
const F32_EXP_MASK: u32 = 0xFF;
const F32_MANTISSA_BITS: u32 = 23;
const F32_MANTISSA_MASK: u32 = 0x007F_FFFF;
const F32_IMPLICIT_ONE: u32 = 0x0080_0000;
/// Bias offset (`150 - 64 = 86`) converting `m * 2^(exp - 150)` into `m * 2^(exp - 86)` (`* 2^64`).
const F32_UNIT_TO_U64_EXP_BIAS: i32 = 86;
/// Precomputed dividend (`2^62`) for `SampleRatePhaseScale` so `inv_mant_q62 <= 2^39` and
/// `m_freq (24-bit) * inv_mant_q62` never overflows `u64` while retaining 39-bit pitch precision.
const SR_RECIP_NUMERATOR_Q62: u64 = 1_u64 << 62;

/// Converts a wrapping `u64` phase accumulator to an exact 24-bit mantissa `f32` in `[0.0, 1.0)`.
///
/// Compiles to 3 Cortex-M33 instructions (`lsr` + `vcvt.f32.u32` + `vmul.f32`) with zero `f64`,
/// zero `floor`/`fmod`, and zero soft-float library calls.
#[inline]
#[must_use]
pub const fn phase_u64_to_unit_f32(phase: u64) -> f32 {
    ((phase >> U64_PHASE_TO_24BIT_SHIFT) as u32) as f32 * INV_24BIT_PHASE_SCALE
}

/// Converts any finite signed `f32` cycle ratio (wrapping modulo `1.0`) into its `u64` phase.
///
/// Uses IEEE-754 bit extraction across `[0, 2^64)` with zero `f64` and zero `__aeabi_f2ulz`
/// library calls; non-finite or zero inputs map to `0`.
#[inline]
#[must_use]
pub const fn unit_f32_to_phase_u64(unit_ratio: f32) -> u64 {
    let bits = unit_ratio.to_bits();
    let exp = ((bits >> F32_MANTISSA_BITS) & F32_EXP_MASK) as i32;
    if exp == 0 || exp == (F32_EXP_MASK as i32) {
        return 0;
    }
    let mant = ((bits & F32_MANTISSA_MASK) | F32_IMPLICIT_ONE) as u64;
    let shift = exp - F32_UNIT_TO_U64_EXP_BIAS;
    let mag = if shift >= 64 {
        0
    } else if shift >= 0 {
        mant << (shift as u32)
    } else if shift > -64 {
        let rshift = (-shift) as u32;
        (mant + (1_u64 << (rshift - 1))) >> rshift
    } else {
        0
    };
    if (bits & F32_SIGN_BIT) != 0 {
        mag.wrapping_neg()
    } else {
        mag
    }
}

/// Computes the `u64` phase increment for `(freq_hz, inv_sample_rate)` in `[0.0, 1.0)` with zero `f64`.
#[inline]
#[must_use]
pub fn hz_to_phase_inc_u64(freq_hz: f32, inv_sample_rate: f32) -> u64 {
    let prod = freq_hz * inv_sample_rate;
    if !(prod > 0.0 && prod.is_finite()) {
        return 0;
    }
    unit_f32_to_phase_u64(prod.min(MAX_UNIT_PHASE_RATIO_F32))
}

/// Precomputed integer reciprocal of `sample_rate` (`f32`) enabling division-free, zero-`f64`
/// conversion from `freq_hz: f32` to `u64` phase increments with 39-bit accuracy (`< 0.0001°` over 300 s).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleRatePhaseScale {
    inv_mant_q62: u64,
    exp_bias: i32,
}

impl SampleRatePhaseScale {
    /// Precomputes the integer reciprocal for `sample_rate_hz` (`<= 0` or non-finite defaults to `44_100 Hz`).
    #[inline]
    #[must_use]
    pub const fn from_sample_rate(sample_rate_hz: f32) -> Self {
        let bits = sample_rate_hz.to_bits();
        let exp_raw = ((bits >> F32_MANTISSA_BITS) & F32_EXP_MASK) as i32;
        let is_valid_pos = (bits & F32_SIGN_BIT) == 0 && exp_raw > 0 && exp_raw < 255;
        let clean_bits = if is_valid_pos {
            bits
        } else {
            44_100.0_f32.to_bits()
        };
        let e_sr = ((clean_bits >> F32_MANTISSA_BITS) & F32_EXP_MASK) as i32;
        let m_sr = ((clean_bits & F32_MANTISSA_MASK) | F32_IMPLICIT_ONE) as u64;
        let inv_mant_q62 = (SR_RECIP_NUMERATOR_Q62 + (m_sr >> 1)) / m_sr;
        Self {
            inv_mant_q62,
            exp_bias: 2 - e_sr,
        }
    }

    /// Converts a signed frequency `freq_hz` (`f32`) into a wrapping `u64` phase increment
    /// (`(freq_hz / sample_rate) * 2^64`) using a single 64-bit integer multiply and shift (`0` `f64`, `0` divs).
    #[inline]
    #[must_use]
    pub const fn hz_to_inc_u64(self, freq_hz: f32) -> u64 {
        let bits = freq_hz.to_bits();
        let e_f = ((bits >> F32_MANTISSA_BITS) & F32_EXP_MASK) as i32;
        if e_f == 0 || e_f == (F32_EXP_MASK as i32) {
            return 0;
        }
        let m_f = ((bits & F32_MANTISSA_MASK) | F32_IMPLICIT_ONE) as u64;
        let prod = m_f * self.inv_mant_q62;
        let shift = e_f + self.exp_bias;
        let mag = if shift >= 64 {
            0
        } else if shift > 0 {
            prod << (shift as u32)
        } else if shift == 0 {
            prod
        } else if shift > -64 {
            let rshift = (-shift) as u32;
            (prod + (1_u64 << (rshift - 1))) >> rshift
        } else {
            0
        };
        if (bits & F32_SIGN_BIT) != 0 {
            mag.wrapping_neg()
        } else {
            mag
        }
    }
}

const F32_INF_BITS: u32 = 0x7F80_0000;
const F32_QNAN_BITS: u32 = 0x7FC0_0000;
const F32_ONE_BITS: u32 = 0x3F80_0000;
const DEFAULT_FALLBACK_SAMPLE_RATE_HZ: f32 = 44_100.0;
const F64_EXP_SHIFT: u32 = 52;
const F64_EXP_MASK: u64 = 0x7FF;
const F64_EXP_INF_NAN: i32 = 0x7FF;
const F64_MANT_MASK: u64 = 0x000F_FFFF_FFFF_FFFF;
const F64_IMPLICIT_ONE: u64 = 0x0010_0000_0000_0000;
const F64_TO_F32_EXP_REBIAS: i32 = 1023 - 127;
const F64_TO_F32_MAX_NORMAL_EXP: i32 = 254;
const F64_TO_F32_MIN_SUBNORMAL_EXP: i32 = -23;
const F64_TO_F32_SUBNORMAL_SHIFT_BASE: i32 = 30;
const F64_TO_F32_MANT_SHIFT: u32 = 29;
const F64_TO_F32_GUARD_SHIFT: u32 = 28;
const F64_TO_F32_STICKY_MASK: u64 = 0x0FFF_FFFF;

/// Bit-exact IEEE-754 round-to-nearest-even `f64 -> f32` conversion using pure `u64`/`u32`
/// integer operations (`0` Cortex-M33 `__aeabi_d2f` / `__aeabi_dcmp*` soft-float calls).
///
/// Handles `±0.0`, normal numbers, subnormals, overflow to `±inf`, `±inf`, and `NaN`.
#[inline]
#[must_use]
pub const fn f64_to_f32_soft_free(value: f64) -> f32 {
    let bits = value.to_bits();
    let sign32 = ((bits >> 32) as u32) & F32_SIGN_BIT;
    let exp64 = ((bits >> F64_EXP_SHIFT) & F64_EXP_MASK) as i32;
    let mant64 = bits & F64_MANT_MASK;

    if exp64 == F64_EXP_INF_NAN {
        return if mant64 == 0 {
            f32::from_bits(sign32 | F32_INF_BITS)
        } else {
            f32::from_bits(F32_QNAN_BITS)
        };
    }
    if exp64 == 0 {
        return f32::from_bits(sign32);
    }

    let exp32 = exp64 - F64_TO_F32_EXP_REBIAS;
    if exp32 > F64_TO_F32_MAX_NORMAL_EXP {
        return f32::from_bits(sign32 | F32_INF_BITS);
    }
    if exp32 > 0 {
        let mant23 = (mant64 >> F64_TO_F32_MANT_SHIFT) as u32;
        let guard = ((mant64 >> F64_TO_F32_GUARD_SHIFT) & 1) as u32;
        let sticky = ((mant64 & F64_TO_F32_STICKY_MASK) != 0) as u32;
        let round_up = guard & (sticky | (mant23 & 1));
        return f32::from_bits(
            sign32 | (((exp32 as u32) << F32_MANTISSA_BITS) + mant23 + round_up),
        );
    }
    if exp32 < F64_TO_F32_MIN_SUBNORMAL_EXP {
        return f32::from_bits(sign32);
    }

    let sig53 = F64_IMPLICIT_ONE | mant64;
    let shift = (F64_TO_F32_SUBNORMAL_SHIFT_BASE - exp32) as u32;
    let sub_mant = (sig53 >> shift) as u32;
    let guard_shift = shift - 1;
    let guard = ((sig53 >> guard_shift) & 1) as u32;
    let sticky_mask = (1_u64 << guard_shift) - 1;
    let sticky = ((sig53 & sticky_mask) != 0) as u32;
    let round_up = guard & (sticky | (sub_mant & 1));
    f32::from_bits(sign32 | (sub_mant + round_up))
}

/// Converts `sample_rate` (`f64`) to `f32` without software double-precision calls, returning
/// `44_100.0` when `sample_rate` is non-finite or non-positive (`<= 0.0`).
#[inline]
#[must_use]
pub const fn sample_rate_f32(sample_rate: f64) -> f32 {
    let converted = f64_to_f32_soft_free(sample_rate);
    let bits = converted.to_bits();
    if bits > 0 && bits < F32_INF_BITS {
        converted
    } else {
        DEFAULT_FALLBACK_SAMPLE_RATE_HZ
    }
}

/// Converts a positive normal `f64` sample rate (`>= 1.0 Hz`) to `f32` without software
/// double-precision calls, falling back to `default_hz` when `< 1.0` or non-finite.
#[inline]
#[must_use]
pub const fn sample_rate_f32_or(sample_rate: f64, default_hz: f32) -> f32 {
    let converted = f64_to_f32_soft_free(sample_rate);
    let bits = converted.to_bits();
    if bits >= F32_ONE_BITS && bits < F32_INF_BITS {
        converted
    } else {
        default_hz
    }
}

/// Converts a positive `f64` sample rate (`ProcessContext::sample_rate`) to `f32` via IEEE-754
/// integer bit manipulation (`0` Cortex-M33 `__aeabi_d2f` / `__aeabi_dcmp*` soft-float calls).
#[inline]
#[must_use]
pub const fn positive_f64_to_f32(val: f64) -> f32 {
    let converted = f64_to_f32_soft_free(val);
    let bits = converted.to_bits();
    if (bits & !F32_SIGN_BIT) > F32_INF_BITS {
        f32::NAN
    } else if (bits & F32_SIGN_BIT) != 0 || bits < F32_IMPLICIT_ONE {
        0.0
    } else {
        converted
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    // ── MIDI note to frequency ───────────────────────────────────────────

    #[test]
    fn test_midi_note_a4_is_440hz() {
        let freq = midi_note_to_freq(69);
        assert!(
            (freq - 440.0).abs() < 0.01,
            "A4 (MIDI 69) should be 440 Hz, got {freq}"
        );
    }

    #[test]
    fn test_midi_note_middle_c() {
        let freq = midi_note_to_freq(60);
        assert!(
            (freq - 261.626).abs() < 0.1,
            "Middle C (MIDI 60) should be ~261.63 Hz, got {freq}"
        );
    }

    #[test]
    fn test_midi_note_boundary_values() {
        // MIDI 0 → lowest note
        let low = midi_note_to_freq(0);
        assert!(
            low > 8.0 && low < 9.0,
            "MIDI 0 should be ~8.18 Hz, got {low}"
        );
        // MIDI 127 → highest note
        let high = midi_note_to_freq(127);
        assert!(
            high > 12000.0 && high < 13000.0,
            "MIDI 127 should be ~12544 Hz, got {high}"
        );
    }

    // ── Fractional MIDI interpolation ────────────────────────────────────

    #[test]
    fn test_midi_note_f32_integer_matches_table() {
        let table_val = midi_note_to_freq(69);
        let interp_val = midi_note_to_freq_f32(69.0);
        assert!(
            (table_val - interp_val).abs() < 0.001,
            "Integer note should match table: table={table_val}, interp={interp_val}"
        );
    }

    #[test]
    fn test_midi_note_f32_clamping() {
        // Values out of range should be clamped, not panic
        let below = midi_note_to_freq_f32(-10.0);
        let above = midi_note_to_freq_f32(200.0);
        assert!(below > 0.0, "Clamped below should be positive: {below}");
        assert!(above > 0.0, "Clamped above should be positive: {above}");
        // Clamped to note 127
        let at_127 = midi_note_to_freq_f32(127.0);
        assert!((above - at_127).abs() < 0.01);
    }

    // ── Semitone ratio ───────────────────────────────────────────────────

    #[test]
    fn test_semitone_ratio_octave() {
        // 12 semitones = 1 octave = frequency ratio of 2.0
        let ratio = semitone_ratio(12.0);
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "12 semitones should give ratio ~2.0, got {ratio}"
        );
    }

    #[test]
    fn test_semitone_ratio_zero_is_unity() {
        let ratio = semitone_ratio(0.0);
        assert!(
            (ratio - 1.0).abs() < 0.001,
            "0 semitones should give ratio ~1.0, got {ratio}"
        );
    }

    // ── dB conversion ────────────────────────────────────────────────────

    #[test]
    fn test_db_to_linear_zero_db_is_unity() {
        let gain = db_to_linear(0.0);
        assert!(
            (gain - 1.0).abs() < 0.01,
            "0 dB should be unity gain, got {gain}"
        );
    }

    #[test]
    fn test_db_to_linear_plus_6db() {
        // +6 dB ≈ 2× gain
        let gain = db_to_linear(6.0);
        assert!((gain - 2.0).abs() < 0.1, "+6 dB should be ~2.0, got {gain}");
    }

    #[test]
    fn test_linear_to_db_round_trip() {
        let db_in = -12.0_f32;
        let linear = db_to_linear(db_in);
        let db_out = fast_linear_to_db(linear);
        assert!(
            (db_in - db_out).abs() < 0.5,
            "round-trip -12 dB: got {db_out}"
        );
    }

    #[test]
    fn test_linear_to_db_zero_is_neg_infinity() {
        let db = fast_linear_to_db(0.0);
        assert!(
            db.is_infinite() && db < 0.0,
            "log(0) should be -inf, got {db}"
        );
    }

    #[test]
    fn test_phase_u64_to_unit_f32_monotonicity_and_strict_unit_bounds() {
        assert_eq!(phase_u64_to_unit_f32(0), 0.0);
        assert_eq!(phase_u64_to_unit_f32(1_u64 << 63), 0.5);
        assert_eq!(phase_u64_to_unit_f32(1_u64 << 62), 0.25);
        let max_val = phase_u64_to_unit_f32(u64::MAX);
        assert!(
            max_val < 1.0 && max_val > 0.999_999_8,
            "phase_u64_to_unit_f32(u64::MAX) must stay strictly < 1.0, got {max_val:.9}"
        );

        let mut prev = 0.0_f32;
        let step = u64::MAX / 4096;
        let mut acc = 0_u64;
        for _ in 0..4096 {
            let cur = phase_u64_to_unit_f32(acc);
            assert!(
                cur >= prev && cur < 1.0,
                "phase_u64_to_unit_f32 must be monotonic in [0, 1): prev={prev}, cur={cur}"
            );
            prev = cur;
            acc = acc.wrapping_add(step);
        }

        let sr = 48_000.0_f32;
        let inc = hz_to_phase_inc_u64(480.0, 1.0 / sr);
        let approx_cycles = (inc as f64) / 18_446_744_073_709_551_616.0;
        assert!(
            (approx_cycles - 0.01).abs() < 1e-7,
            "480 Hz @ 48 kHz should give ~0.01 cycle inc, got {approx_cycles}"
        );
        assert_eq!(hz_to_phase_inc_u64(-10.0, 1.0 / sr), 0);
        assert_eq!(hz_to_phase_inc_u64(f32::NAN, 1.0 / sr), 0);

        let scale = SampleRatePhaseScale::from_sample_rate(sr);
        let exact_inc = scale.hz_to_inc_u64(440.73);
        let horizon = 14_400_000_u64;
        let wrapped_u64 = exact_inc.wrapping_mul(horizon);
        let got_unit = (wrapped_u64 as f64) / 18_446_744_073_709_551_616.0;
        let ref_unit = ((horizon as f64) * f64::from(440.73_f32) / f64::from(sr)).fract();
        let diff = (got_unit - ref_unit).abs();
        let circ_deg = diff.min(1.0 - diff) * 360.0;
        assert!(
            circ_deg < 0.001,
            "SampleRatePhaseScale 300s drift must be < 0.001 deg, got {circ_deg:.6} deg"
        );
        assert_eq!(positive_f64_to_f32(48_000.0), 48_000.0_f32);
        assert_eq!(positive_f64_to_f32(44_100.0), 44_100.0_f32);
        assert_eq!(positive_f64_to_f32(-5.0), 0.0_f32);
    }

    #[test]
    fn test_f64_to_f32_soft_free_bit_exact_and_sample_rate_helpers() {
        let cases: [f64; 34] = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            44_100.0,
            48_000.0,
            96_000.0,
            192_000.0,
            -48_000.0,
            core::f64::consts::PI,
            -core::f64::consts::E,
            1.0 / 3.0,
            // Tie-to-even rounding (even LSB stays, odd LSB rounds up)
            f64::from_bits(0x3FF0_0000_1000_0000),
            f64::from_bits(0x3FF0_0000_3000_0000),
            f64::from_bits(0x3FF0_0000_1000_0001),
            f64::from_bits(0xBFF0_0000_1000_0000),
            f64::from_bits(0xBFF0_0000_3000_0000),
            // Mantissa carry into exponent and max-normal overflow to ±inf
            f64::from(f32::MAX),
            f64::from(f32::MAX) + f64::from_bits((1023 + 127 - 24) << 52),
            f64::from(f32::MAX) * 2.0,
            -f64::from(f32::MAX) * 2.0,
            1.0e300,
            -1.0e300,
            // Subnormals, boundary to MIN_POSITIVE, and tie-to-even at 2^-150
            f64::from(f32::MIN_POSITIVE),
            f64::from(f32::MIN_POSITIVE) * 0.5,
            f64::from(f32::MIN_POSITIVE) - f64::from_bits((1023 - 150) << 52),
            f64::from(f32::from_bits(1)),
            f64::from_bits((1023 - 150) << 52), // exact 2^-150 -> ties to even 0.0
            f64::from_bits(((1023 - 150) << 52) | 1), // > 2^-150 -> rounds up to min subnormal
            f64::from_bits(((1023 - 149) << 52) | (1_u64 << 51)), // 1.5 * 2^-149 -> ties to even 2
            -f64::from(f32::from_bits(1)),
            1.0e-300,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for x in cases {
            let got = f64_to_f32_soft_free(x);
            let expected = x as f32;
            assert_eq!(
                got.to_bits(),
                expected.to_bits(),
                "f64_to_f32_soft_free mismatch for {x:e} (0x{:016x}): got 0x{:08x}, expected 0x{:08x}",
                x.to_bits(),
                got.to_bits(),
                expected.to_bits()
            );
        }

        // NaN preservation (quiet bit set, sign preserved)
        let qnan = f64_to_f32_soft_free(f64::NAN);
        assert!(qnan.is_nan());
        assert_eq!(qnan.to_bits(), (f64::NAN as f32).to_bits());
        let neg_nan = f64_to_f32_soft_free(-f64::NAN);
        assert!(neg_nan.is_nan());
        assert_eq!(neg_nan.to_bits(), ((-f64::NAN) as f32).to_bits());
        let snan = f64_to_f32_soft_free(f64::from_bits(0x7FF0_0000_0000_0001));
        assert!(snan.is_nan());

        // sample_rate_f32 and sample_rate_f32_or fallback contracts
        assert_eq!(sample_rate_f32(44_100.0), 44_100.0_f32);
        assert_eq!(sample_rate_f32(48_000.0), 48_000.0_f32);
        assert_eq!(sample_rate_f32(96_000.0), 96_000.0_f32);
        assert_eq!(sample_rate_f32(192_000.0), 192_000.0_f32);
        assert_eq!(sample_rate_f32(0.0), 44_100.0_f32);
        assert_eq!(sample_rate_f32(-48_000.0), 44_100.0_f32);
        assert_eq!(sample_rate_f32(f64::NAN), 44_100.0_f32);
        assert_eq!(sample_rate_f32(f64::INFINITY), 44_100.0_f32);
        assert_eq!(sample_rate_f32_or(48_000.0, 44_100.0), 48_000.0_f32);
        assert_eq!(sample_rate_f32_or(0.5, 44_100.0), 44_100.0_f32);
        assert_eq!(sample_rate_f32_or(-1.0, 1.0), 1.0_f32);
    }
}
