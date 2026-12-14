use crate::fast_math::{exp::fast_exp, ext::FastMathExt};

mod q_fixed;
pub use q_fixed::*;

#[cfg(test)]
mod tests;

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
    crate::fast_math::exp2_exact_f32(semitones * (1.0 / 12.0))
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
pub(super) const F32_SIGN_BIT: u32 = 0x8000_0000;
pub(super) const F32_EXP_MASK: u32 = 0xFF;
pub(super) const F32_MANTISSA_BITS: u32 = 23;
pub(super) const F32_MANTISSA_MASK: u32 = 0x007F_FFFF;
pub(super) const F32_IMPLICIT_ONE: u32 = 0x0080_0000;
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
pub(super) const F64_EXP_SHIFT: u32 = 52;
pub(super) const F64_EXP_MASK: u64 = 0x7FF;
pub(super) const F64_EXP_INF_NAN: i32 = 0x7FF;
pub(super) const F64_MANT_MASK: u64 = 0x000F_FFFF_FFFF_FFFF;
pub(super) const F64_IMPLICIT_ONE: u64 = 0x0010_0000_0000_0000;
pub(super) const F64_TO_F32_EXP_REBIAS: i32 = 1023 - 127;
const F64_TO_F32_MAX_NORMAL_EXP: i32 = 254;
const F64_TO_F32_MIN_SUBNORMAL_EXP: i32 = -23;
const F64_TO_F32_SUBNORMAL_SHIFT_BASE: i32 = 30;
pub(super) const F64_TO_F32_MANT_SHIFT: u32 = 29;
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
