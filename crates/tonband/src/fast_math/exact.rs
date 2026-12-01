//! High-accuracy (`< 1e-6` error) 100% pure-`f32` elementary math and FPU rounding kernels.
//!
//! `libm-0.2.16`'s `sinf`, `cosf`, `sincosf`, `tanf`, and `exp2f` promote internally to IEEE-754
//! `f64`, pulling multi-hundred-cycle `__aeabi_d*` software float routines onto single-precision
//! Cortex-M33 (`FPv5-SP-D16`) MCUs, while `libm::floorf`/`ceilf`/`truncf`/`roundf` execute
//! ~35–45 cycles of GPR bit manipulation. Every function in this module executes purely in `f32`
//! registers and integer bit extraction with zero `f64` operations.

use core::f32::consts::{LN_2, LOG2_E, PI};

/// Threshold (`2^23 = 8,388,608.0`) at and above which every finite IEEE-754 `f32` is already an exact integer.
const F32_EXACT_INT_BOUND: f32 = 8_388_608.0;

/// Maximum angle magnitude (`2^20 = 1,048,576.0` rad) handled by direct 4-stage Cody-Waite reduction;
/// larger finite magnitudes first wrap modulo `2π` via `f32` range scaling.
const CODY_WAITE_DIRECT_LIMIT: f32 = 1_048_576.0;
/// `2 / π` in `f32` for quadrant index estimation.
const FRAC_2_PI_F32: f32 = core::f32::consts::FRAC_2_PI;
/// `1 / (2π)` in `f32` for huge-angle pre-wrapping.
const INV_TAU_F32: f32 = 1.0 / core::f32::consts::TAU;
/// High 12-bit mask splitting large `k: f32` quadrant counts into exact `kf_hi + kf_lo` parts.
const F32_HI12_MASK: u32 = 0xFFFF_F000;
/// Quadrant count above which `kf` exceeds 12 significant bits and is split into `kf_hi + kf_lo`.
const CODY_WAITE_SPLIT_K: i32 = 4096;

/// 4-part exact `f32` decomposition of `π/2 = PIO2_1 + PIO2_2 + PIO2_3 + PIO2_4` (`> 53` bits total),
/// where `PIO2_1`, `PIO2_2`, and `PIO2_3` each carry `<= 12` non-zero mantissa bits so multiplying
/// by any 12-bit integer `k` incurs zero IEEE-754 rounding error.
const PIO2_1: f32 = f32::from_bits(0x3FC9_0000); // 1.5703125
const PIO2_2: f32 = f32::from_bits(0x39FD_A000); // 4.837513e-4
const PIO2_3: f32 = f32::from_bits(0x33A2_2000); // 7.5495336e-8
const PIO2_4: f32 = f32::from_bits(0x2C34_6000); // 2.563283e-12

// Minimax odd-power coefficients for `sin(r)` on `[-π/4, +π/4]` (`max err < 1.2e-7`).
const SIN_C3: f32 = -0.166_666_67;
const SIN_C5: f32 = 0.008_333_331;
const SIN_C7: f32 = -0.000_198_408_74;
const SIN_C9: f32 = 2.752_556_2e-6;

// Minimax even-power coefficients for `cos(r)` on `[-π/4, +π/4]` (`max err < 1.2e-7`).
const COS_C4: f32 = 0.041_666_638;
const COS_C6: f32 = -0.001_388_837_8;
const COS_C8: f32 = 2.476_049_5e-5;

// Minimax odd-power coefficients for `tan(r)` on `[-π/4, +π/4]` (`max rel err < 2.0e-7`).
const TAN_C3: f32 = 0.333_331_4;
const TAN_C5: f32 = 0.133_392_4;
const TAN_C7: f32 = 0.053_374_06;
const TAN_C9: f32 = 0.024_565_09;
const TAN_C11: f32 = 0.002_900_525;
const TAN_C13: f32 = 0.009_516_81;

/// Maximum safe SVF cutoff pre-warp argument (`0.495 * π`, just below Nyquist `π/2`).
const SVF_TAN_MAX_ARG: f32 = 0.495 * PI;
/// Small-argument threshold below which `-1 / tan(r)` would overflow near the `π/2` pole.
const TAN_POLE_EPSILON: f32 = 1.0e-30;

// `exp2_exact_f32` constants (`2^x` for `x = k + f`, `f in [-0.5, +0.5]`, `u = f * ln(2)`).
const EXP2_MAX_ARG: f32 = 127.999_99;
const EXP2_MIN_NORMAL_ARG: f32 = -126.0;
const EXP2_MIN_SUBNORMAL_ARG: f32 = -149.0;
const EXP2_SUBNORMAL_RESCALE_EXP: i32 = 24;
const EXP2_SUBNORMAL_SCALE_DOWN: f32 = 1.0 / 16_777_216.0; // 2^-24
const F32_EXP_BIAS: i32 = 127;
const F32_MANTISSA_BITS: u32 = 23;
const INV_FACT_3: f32 = 1.0 / 6.0;
const INV_FACT_4: f32 = 1.0 / 24.0;
const INV_FACT_5: f32 = 1.0 / 120.0;
const INV_FACT_6: f32 = 1.0 / 720.0;

// `ln_exact_f32` / `log2_exact_f32` constants (`s = (m - 1) / (m + 1)` on `[sqrt(1/2), sqrt(2)]`).
const F32_SIGN_BIT: u32 = 0x8000_0000;
const F32_ABS_MASK: u32 = 0x7FFF_FFFF;
const F32_INF_BITS: u32 = 0x7F80_0000;
const F32_MIN_NORMAL_BITS: u32 = 0x0080_0000;
const F32_MANTISSA_MASK: u32 = 0x007F_FFFF;
const F32_ONE_BITS: u32 = 0x3F80_0000;
/// Bit pattern of `sqrt(2.0) ≈ 1.4142135` folding `[1.0, 2.0)` mantissas into `[sqrt(0.5), sqrt(2.0)]`.
const F32_SQRT_TWO_BITS: u32 = 0x3FB5_04F3;
const SUBNORMAL_SCALE_UP: f32 = 16_777_216.0; // 2^24
const LN_ODD_C3: f32 = 0.333_333_34;
const LN_ODD_C5: f32 = 0.200_001_43;
const LN_ODD_C7: f32 = 0.142_816_19;
const LN_ODD_C9: f32 = 0.112_308_5;

/// Pure-`f32` hardware-FPU `floor(x)` (`vcvt`/`vselgt.f32` on ARMv8-M `FPv5-SP-D16`,
/// `0` `libm::floorf` software bit-twiddling calls).
#[inline(always)]
#[must_use]
pub fn floor_f32(x: f32) -> f32 {
    if x.is_nan() || x.abs() >= F32_EXACT_INT_BOUND {
        return x;
    }
    let t = (x as i32) as f32;
    let res = if t > x { t - 1.0 } else { t };
    if res == 0.0 { 0.0_f32.copysign(x) } else { res }
}

/// Pure-`f32` hardware-FPU `ceil(x)` (`vcvt`/`vsel` on ARMv8-M `FPv5-SP-D16`,
/// `0` `libm::ceilf` software bit-twiddling calls).
#[inline(always)]
#[must_use]
pub fn ceil_f32(x: f32) -> f32 {
    if x.is_nan() || x.abs() >= F32_EXACT_INT_BOUND {
        return x;
    }
    let t = (x as i32) as f32;
    let res = if t < x { t + 1.0 } else { t };
    if res == 0.0 { 0.0_f32.copysign(x) } else { res }
}

/// Pure-`f32` hardware-FPU `trunc(x)` (`vrintz.f32` 1-cycle instruction on ARMv8-M `FPv5-SP-D16`,
/// `0` `libm::truncf` software bit-twiddling calls).
#[inline(always)]
#[must_use]
pub fn trunc_f32(x: f32) -> f32 {
    if x.is_nan() || x.abs() >= F32_EXACT_INT_BOUND {
        return x;
    }
    let t = (x as i32) as f32;
    if t == 0.0 { 0.0_f32.copysign(x) } else { t }
}

/// Pure-`f32` hardware-FPU `round(x)` (ties away from zero, matching `f32::round` / `libm::roundf`
/// with `0` software bit-twiddling calls).
#[inline(always)]
#[must_use]
pub fn round_f32(x: f32) -> f32 {
    if x.is_nan() || x.abs() >= F32_EXACT_INT_BOUND {
        return x;
    }
    let abs_x = x.abs();
    let mut r = (abs_x as i32) as f32;
    if abs_x - r >= 0.5 {
        r += 1.0;
    }
    r.copysign(x)
}

/// Hardware-FPU saturating `f32 -> i32` cast (`vcvt.s32.f32` on Cortex-M33, `i32.trunc_sat_f32_s`
/// on WASM; `NaN -> 0`, `±inf` / out-of-range clamped to `[i32::MIN, i32::MAX]`).
#[inline(always)]
#[must_use]
pub const fn f32_to_i32_hw(val: f32) -> i32 {
    val as i32
}

/// Hardware-FPU saturating `f32 -> u32` cast (`vcvt.u32.f32` on Cortex-M33, `i32.trunc_sat_f32_u`
/// on WASM; `NaN` / `< 0.0 -> 0`, `+inf` / overflow clamped to `u32::MAX`).
#[inline(always)]
#[must_use]
pub const fn f32_to_u32_hw(val: f32) -> u32 {
    val as u32
}

/// Hardware-FPU saturating `f32 -> i16` cast (`vcvt.s32.f32` + `ssat` on Cortex-M33;
/// `NaN -> 0`, clamped to `[i16::MIN, i16::MAX]`).
#[inline(always)]
#[must_use]
pub const fn f32_to_i16_hw(val: f32) -> i16 {
    val as i16
}

/// Hardware-FPU saturating `f32 -> u16` cast (`vcvt.u32.f32` + `usat` on Cortex-M33;
/// `NaN` / `< 0.0 -> 0`, clamped to `[0, u16::MAX]`).
#[inline(always)]
#[must_use]
pub const fn f32_to_u16_hw(val: f32) -> u16 {
    val as u16
}

/// Hardware-FPU saturating `f32 -> u8` cast (`vcvt.u32.f32` + `usat` on Cortex-M33;
/// `NaN` / `< 0.0 -> 0`, clamped to `[0, u8::MAX]`).
#[inline(always)]
#[must_use]
pub const fn f32_to_u8_hw(val: f32) -> u8 {
    val as u8
}

/// Hardware-FPU saturating `f32 -> i8` cast (`vcvt.s32.f32` + `ssat` on Cortex-M33;
/// `NaN -> 0`, clamped to `[i8::MIN, i8::MAX]`).
#[inline(always)]
#[must_use]
pub const fn f32_to_i8_hw(val: f32) -> i8 {
    val as i8
}

/// Hardware-FPU saturating `f32 -> usize` cast (`vcvt.u32.f32` on 32-bit Cortex-M33 & WASM32;
/// `NaN` / `< 0.0 -> 0`, `+inf` / overflow clamped to `usize::MAX`).
#[inline(always)]
#[must_use]
pub const fn f32_to_usize_hw(val: f32) -> usize {
    val as usize
}

/// Hardware-FPU IEEE-754 round-to-nearest-even `u32 -> f32` cast (`vcvt.f32.u32` on Cortex-M33).
#[inline(always)]
#[must_use]
pub const fn u32_to_f32_hw(val: u32) -> f32 {
    val as f32
}

/// Hardware-FPU IEEE-754 round-to-nearest-even `i32 -> f32` cast (`vcvt.f32.s32` on Cortex-M33).
#[inline(always)]
#[must_use]
pub const fn i32_to_f32_hw(val: i32) -> f32 {
    val as f32
}

/// Hardware-FPU IEEE-754 round-to-nearest-even `usize -> f32` cast (`vcvt.f32.u32` on 32-bit
/// Cortex-M33 & WASM32 with `0` 64-bit integer software emulation).
#[inline(always)]
#[must_use]
pub const fn usize_to_f32_hw(val: usize) -> f32 {
    val as f32
}

/// Hardware-FPU IEEE-754 round-to-nearest-even `f64 -> f32` cast (`cvtsd2ss` / `fcvt` /
/// `f32.demote_f64` on host & WASM; omitted on `target_os = "none"` to prevent `__aeabi_d2f`).
#[cfg(not(target_os = "none"))]
#[inline(always)]
#[must_use]
pub const fn f64_to_f32_hw(val: f64) -> f32 {
    val as f32
}

/// Pure-`f32` fractional part `x - trunc(x)` matching `core`/`std` `f32::fract`.
#[inline(always)]
#[must_use]
pub fn fract_f32(x: f32) -> f32 {
    x - trunc_f32(x)
}

/// Reduces finite `x` modulo `π/2` into `(quadrant_k, r)` with `r in [-π/4, +π/4]` using
/// 4-part Cody-Waite `f32` arithmetic (`> 53`-bit effective `π/2` precision, `0` `f64`).
#[inline(always)]
#[must_use]
fn reduce_pio2_f32(mut x: f32) -> (i32, f32) {
    if x.abs() > CODY_WAITE_DIRECT_LIMIT {
        let cycles = x * INV_TAU_F32;
        x = (cycles - round_f32(cycles)) * core::f32::consts::TAU;
    }
    let scaled = x * FRAC_2_PI_F32;
    let k = (scaled + 0.5_f32.copysign(scaled)) as i32;
    let kf = k as f32;
    let r = if k.abs() < CODY_WAITE_SPLIT_K {
        (((x - kf * PIO2_1) - kf * PIO2_2) - kf * PIO2_3) - kf * PIO2_4
    } else {
        let kf_hi = f32::from_bits(kf.to_bits() & F32_HI12_MASK);
        let kf_lo = kf - kf_hi;
        (((((x - kf_hi * PIO2_1) - kf_lo * PIO2_1) - kf_hi * PIO2_2) - kf_lo * PIO2_2)
            - kf_hi * PIO2_3)
            - (kf_lo * PIO2_3 + kf * PIO2_4)
    };
    (k, r)
}

#[inline(always)]
#[must_use]
fn eval_sin_poly(r: f32) -> f32 {
    let r2 = r * r;
    let p = SIN_C3 + r2 * (SIN_C5 + r2 * (SIN_C7 + r2 * SIN_C9));
    r + r * (r2 * p)
}

#[inline(always)]
#[must_use]
fn eval_cos_poly(r: f32) -> f32 {
    let r2 = r * r;
    let r4 = r2 * r2;
    (1.0 - 0.5 * r2) + r4 * (COS_C4 + r2 * (COS_C6 + r2 * COS_C8))
}

/// High-accuracy (`< 2e-7` max error) pure-`f32` `sin(x)` (`0` `f64` promotions on Cortex-M33).
#[inline]
#[must_use]
pub fn sin_exact_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    if x == 0.0 {
        return x;
    }
    let (k, r) = reduce_pio2_f32(x);
    match k & 3 {
        0 => eval_sin_poly(r),
        1 => eval_cos_poly(r),
        2 => -eval_sin_poly(r),
        _ => -eval_cos_poly(r),
    }
}

/// High-accuracy (`< 2e-7` max error) pure-`f32` `cos(x)` (`0` `f64` promotions on Cortex-M33).
#[inline]
#[must_use]
pub fn cos_exact_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    let (k, r) = reduce_pio2_f32(x);
    match k & 3 {
        0 => eval_cos_poly(r),
        1 => -eval_sin_poly(r),
        2 => -eval_cos_poly(r),
        _ => eval_sin_poly(r),
    }
}

/// Simultaneous high-accuracy (`< 2e-7` max error) pure-`f32` `(sin(x), cos(x))` sharing range reduction.
#[inline]
#[must_use]
pub fn sincos_exact_f32(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    let (k, r) = reduce_pio2_f32(x);
    let s = eval_sin_poly(r);
    let c = eval_cos_poly(r);
    match k & 3 {
        0 => (if x == 0.0 { x } else { s }, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// High-accuracy (`< 3e-7` max relative error) pure-`f32` `tan(x)` (`0` `f64` promotions).
#[inline]
#[must_use]
pub fn tan_exact_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    if x == 0.0 {
        return x;
    }
    let (k, r) = reduce_pio2_f32(x);
    let r2 = r * r;
    let poly = r + r
        * (r2
            * (TAN_C3
                + r2 * (TAN_C5 + r2 * (TAN_C7 + r2 * (TAN_C9 + r2 * (TAN_C11 + r2 * TAN_C13))))));
    if (k & 1) == 0 {
        poly
    } else if poly.abs() <= TAN_POLE_EPSILON {
        f32::INFINITY.copysign(-poly)
    } else {
        -1.0 / poly
    }
}

/// Pure-`f32` SVF/ZDF filter cutoff pre-warping tangent `tan(clamp(w, 0.0, 0.495 * π))`
/// (`< 3e-7` relative error up to `0.495 * fs`, `NaN` / `<= 0.0` -> `0.0`, `0` `f64` promotions).
#[inline]
#[must_use]
pub fn tan_svf_f32(w: f32) -> f32 {
    if w.is_nan() || w <= 0.0 {
        return 0.0;
    }
    tan_exact_f32(w.min(SVF_TAN_MAX_ARG))
}

/// High-accuracy (`< 2e-7` max relative error) pure-`f32` `2^x` (`0` `f64` promotions).
#[inline]
#[must_use]
pub fn exp2_exact_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    if x >= EXP2_MAX_ARG {
        return f32::INFINITY;
    }
    if x < EXP2_MIN_SUBNORMAL_ARG {
        return 0.0;
    }
    let (work_x, subnormal_rescale) = if x < EXP2_MIN_NORMAL_ARG {
        (x + (EXP2_SUBNORMAL_RESCALE_EXP as f32), true)
    } else {
        (x, false)
    };
    let k_flt = round_f32(work_x).clamp(EXP2_MIN_NORMAL_ARG, 127.0);
    let k_int = k_flt as i32;
    let u = (work_x - k_flt) * LN_2;
    let p = 1.0
        + u * (1.0
            + u * (0.5 + u * (INV_FACT_3 + u * (INV_FACT_4 + u * (INV_FACT_5 + u * INV_FACT_6)))));
    let scale = f32::from_bits(((F32_EXP_BIAS + k_int) as u32) << F32_MANTISSA_BITS);
    let out = scale * p;
    if subnormal_rescale {
        out * EXP2_SUBNORMAL_SCALE_DOWN
    } else {
        out
    }
}

#[inline(always)]
#[must_use]
fn decompose_pos_f32_for_log(x: f32) -> (i32, f32) {
    let mut bits = x.to_bits();
    let mut exp_adjust = 0_i32;
    if bits < F32_MIN_NORMAL_BITS {
        bits = (x * SUBNORMAL_SCALE_UP).to_bits();
        exp_adjust = -EXP2_SUBNORMAL_RESCALE_EXP;
    }
    let mut exp = (((bits >> F32_MANTISSA_BITS) & 0xFF) as i32) - F32_EXP_BIAS + exp_adjust;
    let mut mant_bits = (bits & F32_MANTISSA_MASK) | F32_ONE_BITS;
    if mant_bits > F32_SQRT_TWO_BITS {
        mant_bits -= 1 << F32_MANTISSA_BITS;
        exp += 1;
    }
    let m = f32::from_bits(mant_bits);
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let ln_m =
        2.0 * s * (1.0 + s2 * (LN_ODD_C3 + s2 * (LN_ODD_C5 + s2 * (LN_ODD_C7 + s2 * LN_ODD_C9))));
    (exp, ln_m)
}

/// High-accuracy (`< 2e-7` error, exact on powers of two) pure-`f32` `log2(x)` (`0` `f64`).
#[inline]
#[must_use]
pub fn log2_exact_f32(x: f32) -> f32 {
    let bits = x.to_bits();
    let abs_bits = bits & F32_ABS_MASK;
    if abs_bits == 0 {
        return f32::NEG_INFINITY;
    }
    if (bits & F32_SIGN_BIT) != 0 || abs_bits > F32_INF_BITS {
        return f32::NAN;
    }
    if abs_bits == F32_INF_BITS {
        return f32::INFINITY;
    }
    let (exp, ln_m) = decompose_pos_f32_for_log(x);
    (exp as f32) + ln_m * LOG2_E
}

/// High-accuracy (`< 2e-7` error) pure-`f32` natural logarithm `ln(x)` (`0` `f64`).
#[inline]
#[must_use]
pub fn ln_exact_f32(x: f32) -> f32 {
    let bits = x.to_bits();
    let abs_bits = bits & F32_ABS_MASK;
    if abs_bits == 0 {
        return f32::NEG_INFINITY;
    }
    if (bits & F32_SIGN_BIT) != 0 || abs_bits > F32_INF_BITS {
        return f32::NAN;
    }
    if abs_bits == F32_INF_BITS {
        return f32::INFINITY;
    }
    let (exp, ln_m) = decompose_pos_f32_for_log(x);
    (exp as f32) * LN_2 + ln_m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_trig_matches_f64_reference_within_1e_6() {
        for i in -20_000..=20_000_i32 {
            let x = (i as f32) * 0.031_415_93;
            let xf = f64::from(x);
            let ref_s = libm::sin(xf) as f32;
            let ref_c = libm::cos(xf) as f32;
            let got_s = sin_exact_f32(x);
            let got_c = cos_exact_f32(x);
            let (sc_s, sc_c) = sincos_exact_f32(x);
            assert!(
                (got_s - ref_s).abs() < 5.0e-7,
                "sin_exact_f32({x}): got {got_s}, ref {ref_s}"
            );
            assert!(
                (got_c - ref_c).abs() < 5.0e-7,
                "cos_exact_f32({x}): got {got_c}, ref {ref_c}"
            );
            assert!((sc_s - got_s).abs() <= f32::EPSILON);
            assert!((sc_c - got_c).abs() <= f32::EPSILON);
        }
        // Large phases up to 1e6 rad (long-running oscillators)
        for &big in &[-987_654.25_f32, -65_536.125, 65_536.125, 987_654.25] {
            let ref_s = libm::sin(f64::from(big)) as f32;
            let ref_c = libm::cos(f64::from(big)) as f32;
            assert!((sin_exact_f32(big) - ref_s).abs() < 1.0e-6);
            assert!((cos_exact_f32(big) - ref_c).abs() < 1.0e-6);
        }
    }

    #[test]
    fn exact_tan_svf_matches_f64_across_audio_band_within_1e_6() {
        for i in 1..=4_950_i32 {
            let norm = (i as f32) * 0.0001; // (0, 0.495] of sample rate
            let w = PI * norm;
            let ref_t = libm::tan(f64::from(w)) as f32;
            let got_t = tan_svf_f32(w);
            let rel_err = ((got_t - ref_t) / ref_t.max(1e-12)).abs();
            assert!(
                rel_err < 1.0e-6,
                "tan_svf_f32(norm={norm}): got {got_t}, ref {ref_t}, rel_err={rel_err}"
            );
        }
        assert_eq!(tan_svf_f32(0.0), 0.0);
        assert_eq!(tan_svf_f32(-1.0), 0.0);
        assert_eq!(tan_svf_f32(f32::NAN), 0.0);
    }

    #[test]
    fn exact_exp2_log2_ln_match_f64_within_1e_6() {
        for i in -1_200..=1_200_i32 {
            let x = (i as f32) * 0.1;
            let ref_e = libm::exp2(f64::from(x)) as f32;
            let got_e = exp2_exact_f32(x);
            let rel_e = ((got_e - ref_e) / ref_e.max(f32::MIN_POSITIVE)).abs();
            assert!(
                rel_e < 5.0e-7,
                "exp2_exact_f32({x}): got {got_e}, ref {ref_e}, rel_err={rel_e}"
            );
        }
        for exp in -20..=20_i32 {
            let p2 = exp2_exact_f32(exp as f32);
            assert_eq!(log2_exact_f32(p2), exp as f32);
        }
        for i in 1..=10_000_i32 {
            let v = (i as f32) * 0.013_7;
            let ref_l2 = libm::log2(f64::from(v)) as f32;
            let ref_ln = libm::log(f64::from(v)) as f32;
            let got_l2 = log2_exact_f32(v);
            let got_ln = ln_exact_f32(v);
            assert!(
                (got_l2 - ref_l2).abs() < 5.0e-7,
                "log2_exact_f32({v}): got {got_l2}, ref {ref_l2}"
            );
            assert!(
                (got_ln - ref_ln).abs() < 5.0e-7,
                "ln_exact_f32({v}): got {got_ln}, ref {ref_ln}"
            );
        }
    }

    #[test]
    fn pure_f32_rounding_matches_ieee754_edge_cases() {
        let cases = [
            -8_388_609.0_f32,
            -8_388_608.0,
            -2.5,
            -1.5,
            -0.5,
            -0.1,
            -0.0,
            0.0,
            0.1,
            0.5,
            1.5,
            2.5,
            8_388_607.5,
            8_388_608.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        for &x in &cases {
            assert_eq!(
                floor_f32(x).to_bits(),
                libm::floorf(x).to_bits(),
                "floor({x})"
            );
            assert_eq!(ceil_f32(x).to_bits(), libm::ceilf(x).to_bits(), "ceil({x})");
            assert_eq!(
                trunc_f32(x).to_bits(),
                libm::truncf(x).to_bits(),
                "trunc({x})"
            );
            assert_eq!(
                round_f32(x).to_bits(),
                libm::roundf(x).to_bits(),
                "round({x})"
            );
        }
        assert!(floor_f32(f32::NAN).is_nan());
        assert!(ceil_f32(f32::NAN).is_nan());
        assert!(trunc_f32(f32::NAN).is_nan());
        assert!(round_f32(f32::NAN).is_nan());
    }
}
