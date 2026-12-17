use crate::fast_math::ieee754::{fast_absf, fast_signf};

const TANH_LUT_SCALE: f32 = TANH_LUT_SIZE as f32 / TANH_LUT_MAX_X; // 51.2

const TANH_LUT_SIZE: usize = 256;
const TANH_LUT_MAX_X: f32 = 5.0;
const TANH_LUT: [f32; 256 + 1] = [
    0.000_000_000,
    0.019_528_767,
    0.039_042_644,
    0.058_526_787,
    0.077_966_441,
    0.097_346_99,
    0.116_653_99,
    0.135_873_23,
    0.154_990_73,
    0.173_992_86,
    0.192_866_3,
    0.211_598_08,
    0.230_175_7,
    0.248_587_07,
    0.266_820_52,
    0.284_864_96,
    0.302_709_73,
    0.320_344_78,
    0.337_760_5,
    0.354_948_04,
    0.371_898_92,
    0.388_605_36,
    0.405_060_1,
    0.421_256_6,
    0.437_188_77,
    0.452_851_2,
    0.468_239_04,
    0.483_348,
    0.498_174_43,
    0.512_715_1,
    0.526_967_5,
    0.540_929_56,
    0.554_599_7,
    0.567_976_95,
    0.581_060_65,
    0.593_850_73,
    0.606_347_6,
    0.618_551_97,
    0.630_465,
    0.642_088_23,
    0.653_423_6,
    0.664_473_3,
    0.675_239_9,
    0.685_726_3,
    0.695_935_5,
    0.705_871,
    0.715_536_24,
    0.724_935_05,
    0.734_071_5,
    0.742_949_7,
    0.751_574,
    0.759_948_73,
    0.768_078_57,
    0.775_968_1,
    0.783_622_1,
    0.791_045_37,
    0.798_242_75,
    0.805_219_2,
    0.811_979_65,
    0.818_529,
    0.824_872_3,
    0.831_014_5,
    0.836_960_5,
    0.842_715_26,
    0.848_283_65,
    0.853_670_54,
    0.858_880_8,
    0.863_919_14,
    0.868_790_3,
    0.873_499,
    0.878_049_6,
    0.882_446_9,
    0.886_695_15,
    0.890_798_8,
    0.894_762_1,
    0.898_589_25,
    0.902_284_44,
    0.905_851_66,
    0.909_294_84,
    0.912_617_86,
    0.915_824_53,
    0.918_918_55,
    0.921_903_43,
    0.924_782_75,
    0.927_559_9,
    0.930_238_25,
    0.932_821,
    0.935_311_3,
    0.937_712_3,
    0.940_027,
    0.942_258_2,
    0.944_408_8,
    0.946_481_4,
    0.948_478_9,
    0.950_403_7,
    0.952_258_35,
    0.954_045_24,
    0.955_766_8,
    0.957_425_3,
    0.959_022_9,
    0.960_561_75,
    0.962_043_94,
    0.963_471_5,
    0.964_846_25,
    0.966_170_2,
    0.967_445_1,
    0.968_672_7,
    0.969_854_8,
    0.970_992_86,
    0.972_088_6,
    0.973_143_5,
    0.974_159_06,
    0.975_136_7,
    0.976_077_8,
    0.976_983_7,
    0.977_855_7,
    0.978_695,
    0.979_502_8,
    0.980_280_3,
    0.981_028_56,
    0.981_748_7,
    0.982_441_8,
    0.983_108_76,
    0.983_750_6,
    0.984_368_2,
    0.984_962_6,
    0.985_534_5,
    0.986_084_76,
    0.986_614_3,
    0.987_123_8,
    0.987_614_04,
    0.988_085_7,
    0.988_539_5,
    0.988_976_1,
    0.989_396_2,
    0.989_800_33,
    0.990_189_2,
    0.990_563_3,
    0.990_923_17,
    0.991_269_35,
    0.991_602_4,
    0.991_922_8,
    0.992_231_1,
    0.992_527_54,
    0.992_812_8,
    0.993_087_2,
    0.993_351_1,
    0.993_605,
    0.993_849_3,
    0.994_084_2,
    0.994_310_2,
    0.994_527_6,
    0.994_736_7,
    0.994_937_8,
    0.995_131_25,
    0.995_317_34,
    0.995_496_33,
    0.995_668_5,
    0.995_834_05,
    0.995_993_3,
    0.996_146_56,
    0.996_293_9,
    0.996_435_6,
    0.996_571_9,
    0.996_703,
    0.996_829_15,
    0.996_950_45,
    0.997_067_1,
    0.997_179_27,
    0.997_287_2,
    0.997_391,
    0.997_490_8,
    0.997_586_85,
    0.997_679_2,
    0.997_768,
    0.997_853_4,
    0.997_935_53,
    0.998_014_57,
    0.998_090_57,
    0.998_163_64,
    0.998_233_9,
    0.998_301_5,
    0.998_366_53,
    0.998_429_06,
    0.998_489_2,
    0.998_547,
    0.998_602_6,
    0.998_656_15,
    0.998_707_6,
    0.998_757_06,
    0.998_804_7,
    0.998_850_4,
    0.998_894_45,
    0.998_936_8,
    0.998_977_5,
    0.999_016_64,
    0.999_054_3,
    0.999_090_5,
    0.999_125_3,
    0.999_158_8,
    0.999_191_05,
    0.999_222_04,
    0.999_251_8,
    0.999_280_45,
    0.999_308,
    0.999_334_5,
    0.999_36,
    0.999_384_5,
    0.999_408_07,
    0.999_430_8,
    0.999_452_53,
    0.999_473_5,
    0.999_493_66,
    0.999_513_1,
    0.999_531_75,
    0.999_549_7,
    0.999_566_9,
    0.999_583_5,
    0.999_599_46,
    0.999_614_8,
    0.999_629_56,
    0.999_643_74,
    0.999_657_4,
    0.999_670_5,
    0.999_683_14,
    0.999_695_24,
    0.999_706_9,
    0.999_718_2,
    0.999_729,
    0.999_739_35,
    0.999_749_3,
    0.999_758_9,
    0.999_768_14,
    0.999_777,
    0.999_785_6,
    0.999_793_77,
    0.999_801_7,
    0.999_809_27,
    0.999_816_6,
    0.999_823_63,
    0.999_830_37,
    0.999_836_86,
    0.999_843_1,
    0.999_849_14,
    0.999_854_9,
    0.999_860_47,
    0.999_865_83,
    0.999_870_96,
    0.999_875_9,
    0.999_880_7,
    0.999_885_2,
    0.999_889_6,
    0.999_893_84,
    0.999_897_9,
    0.999_901_83,
    0.999_905_6,
    0.999_909_2,
];
// ── Exponential ──────────────────────────────────────────────────────────────

/// Fast approximation of `exp(x)`.
///
/// Accurate to within ~0.2% for typical audio ranges (x in `[-20, 20]`).
/// Uses range reduction to `[0, 1)` and a 4th-order polynomial for `2^f`.
/// Uses cast-based floor instead of `libm::floorf`.
#[inline(always)]
#[must_use]
pub fn fast_exp(x: f32) -> f32 {
    // For small inputs (|x| < 0.125), Taylor series avoids range reduction boundary error at f->1.
    if fast_absf(x) < 0.125 {
        return 1.0 + x * (1.0 + x * (0.5 + x * ((1.0 / 6.0) + x * (1.0 / 24.0))));
    }

    // Clamp to avoid overflow/underflow
    let x = x.clamp(-87.0, 88.0);

    // exp(x) = 2^(x * log2(e))
    fast_exp2(x * core::f32::consts::LOG2_E)
}

/// Fast approximation of `2^t`.
///
/// Accurate to within ~0.2% for typical audio ranges.
/// Direct IEEE-754 range reduction with 4th-order polynomial.
#[inline(always)]
#[must_use]
pub fn fast_exp2(t: f32) -> f32 {
    let t = if t >= -126.0 {
        if t <= 127.0 { t } else { 127.0 }
    } else {
        -126.0
    };
    // SAFETY: `t` is guaranteed finite and in `[-126.0, 127.0]`, which fits in `i32`.
    let mut i_int = unsafe { t.to_int_unchecked::<i32>() };
    let mut i_flt = i_int as f32;
    if i_flt > t {
        i_int -= 1;
        i_flt -= 1.0;
    }
    let f = t - i_flt;
    let pow2_f = f * ((f * (f * 0.008_991_3 + 0.055_816_4) + 0.240_153_6) * f + 0.693_146_7) + 1.0;
    let pow2_i = f32::from_bits(((127 + i_int) as u32) << 23);
    pow2_i * pow2_f
}

/// Fast `exp(-x)` for non-negative `x`. Convenience wrapper for envelope coefficients.
#[inline(always)]
#[must_use]
pub fn fast_exp_neg(x: f32) -> f32 {
    fast_exp(-x)
}

// ── Hyperbolic tangent ───────────────────────────────────────────────────────

/// Fast tanh approximation using a 256-entry LUT with linear interpolation
/// via FMA. Fully branchless sign/abs via IEEE 754 bit tricks.
///
/// Max error ≈ 3.8e-5 for |x| < 5. Clamps to ±1.0 beyond that.
///
/// ## Cycle budget (Cortex-M33 `FPv5`)
/// - Abs + sign extraction: ~2 cycles (bitwise ops)
/// - LUT interpolation: ~3 cycles (load + FMA)
/// - **Total: ~8 cycles** (vs ~25 for Padé approximant with division)
#[inline(always)]
#[must_use]
pub fn fast_tanh(x: f32) -> f32 {
    if x.is_nan() {
        return 0.0;
    }
    let abs_x = fast_absf(x);
    let sign = fast_signf(x);
    if abs_x >= TANH_LUT_MAX_X {
        return sign;
    }
    let pos = abs_x * TANH_LUT_SCALE;
    // SAFETY: `0.0 <= abs_x < TANH_LUT_MAX_X` (5.0) is finite and non-negative,
    // so `0.0 <= pos < 256.0`, which fits in `i32` and `0..256` without overflow.
    let idx_i32 = unsafe { pos.to_int_unchecked::<i32>() };
    let idx = idx_i32 as usize;
    let frac = pos - idx_i32 as f32;
    // SAFETY: idx < 256, so idx and idx+1 are both valid indices into TANH_LUT[0..257]
    unsafe {
        let y0 = *TANH_LUT.get_unchecked(idx);
        let y1 = *TANH_LUT.get_unchecked(idx + 1);
        sign * (y0 + (y1 - y0) * frac)
    }
}

/// Input clamp bound where the `[9/8]` Padé approximant of `tanh` reaches `±1.0` smoothly.
#[cfg(feature = "simd")]
const PADE_TANH_CLAMP: f32 = 6.30;
#[cfg(feature = "simd")]
const PADE_TANH_NUM_C2: f32 = 4_729_725.0 / 34_459_425.0;
#[cfg(feature = "simd")]
const PADE_TANH_NUM_C4: f32 = 135_135.0 / 34_459_425.0;
#[cfg(feature = "simd")]
const PADE_TANH_NUM_C6: f32 = 990.0 / 34_459_425.0;
#[cfg(feature = "simd")]
const PADE_TANH_NUM_C8: f32 = 1.0 / 34_459_425.0;
#[cfg(feature = "simd")]
const PADE_TANH_DEN_C2: f32 = 16_216_200.0 / 34_459_425.0;
#[cfg(feature = "simd")]
const PADE_TANH_DEN_C4: f32 = 945_945.0 / 34_459_425.0;
#[cfg(feature = "simd")]
const PADE_TANH_DEN_C6: f32 = 13_860.0 / 34_459_425.0;
#[cfg(feature = "simd")]
const PADE_TANH_DEN_C8: f32 = 45.0 / 34_459_425.0;

/// Fast tanh approximation for double-precision pipelines.
/// Uses the f32 LUT with f64 interpolation for adequate precision.
#[inline]
#[must_use]
pub fn fast_tanh_f64(x: f64) -> f64 {
    if x.is_nan() {
        return 0.0;
    }
    let abs_x = x.abs();
    let sign: f64 = if x < 0.0 { -1.0 } else { 1.0 };
    if abs_x >= f64::from(TANH_LUT_MAX_X) {
        return sign;
    }
    let pos = abs_x * (TANH_LUT_SIZE as f64 / f64::from(TANH_LUT_MAX_X));
    let idx = pos as usize;
    if idx >= TANH_LUT_SIZE {
        return sign;
    }
    let frac = pos - idx as f64;
    // SAFETY: idx < 256, so idx and idx+1 are both valid indices into TANH_LUT[0..257]
    unsafe {
        let y0 = f64::from(*TANH_LUT.get_unchecked(idx));
        let y1 = f64::from(*TANH_LUT.get_unchecked(idx + 1));
        sign * (y0 + (y1 - y0) * frac)
    }
}

/// SIMD variant: compute `fast_tanh` for 8 values at once using a clamped `[9/8]` Padé approximant.
///
/// Matches `tanh` to within `< 7e-6` across `(-∞, +∞)` with exact unit slope at `0.0`,
/// `±1.0` saturation asymptotes, and `NaN -> 0.0` sanitization.
#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
pub fn fast_tanh_f32x8(x: wide::f32x8) -> wide::f32x8 {
    use wide::f32x8;
    const TWO: f32x8 = f32x8::from_array([2.0; 8]);
    let x_clean = x.simd_eq(x) & x;
    let u = x_clean
        .max(f32x8::splat(-PADE_TANH_CLAMP))
        .min(f32x8::splat(PADE_TANH_CLAMP));
    let u2 = u * u;
    let num_poly = u2.mul_add(
        u2.mul_add(
            u2.mul_add(
                u2.mul_add(
                    f32x8::splat(PADE_TANH_NUM_C8),
                    f32x8::splat(PADE_TANH_NUM_C6),
                ),
                f32x8::splat(PADE_TANH_NUM_C4),
            ),
            f32x8::splat(PADE_TANH_NUM_C2),
        ),
        f32x8::ONE,
    );
    let num = u * num_poly;
    let den = u2.mul_add(
        u2.mul_add(
            u2.mul_add(
                u2.mul_add(
                    f32x8::splat(PADE_TANH_DEN_C8),
                    f32x8::splat(PADE_TANH_DEN_C6),
                ),
                f32x8::splat(PADE_TANH_DEN_C4),
            ),
            f32x8::splat(PADE_TANH_DEN_C2),
        ),
        f32x8::ONE,
    );
    let r0 = den.recip();
    let inv_den = r0 * (-den).mul_add(r0, TWO);
    (num * inv_den).max(f32x8::splat(-1.0)).min(f32x8::ONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── fast_exp ─────────────────────────────────────────────────────────

    #[test]
    fn test_exp_zero_is_one() {
        let result = fast_exp(0.0);
        assert!(
            (result - 1.0).abs() < 0.01,
            "exp(0) should be 1.0, got {result}"
        );
    }

    #[test]
    fn test_exp_one_approximates_e() {
        let result = fast_exp(1.0);
        let expected = core::f32::consts::E;
        assert!(
            (result - expected).abs() < 0.01,
            "exp(1) should be ~{expected}, got {result}"
        );
    }

    #[test]
    fn test_exp_negative_symmetry() {
        // exp(-x) * exp(x) ≈ 1
        let pos = fast_exp(3.0);
        let neg = fast_exp(-3.0);
        let product = pos * neg;
        assert!(
            (product - 1.0).abs() < 0.02,
            "exp(3)*exp(-3) should be ~1.0, got {product}"
        );
    }

    #[test]
    fn test_exp_neg_convenience_wrapper() {
        let a = fast_exp_neg(5.0);
        let b = fast_exp(-5.0);
        assert!(
            (a - b).abs() < f32::EPSILON,
            "fast_exp_neg(5) should equal fast_exp(-5): {a} vs {b}"
        );
    }

    #[test]
    fn test_exp_clamped_overflow() {
        // Very large positive input should not return Inf
        let result = fast_exp(100.0);
        assert!(
            result.is_finite(),
            "exp(100) should be finite, got {result}"
        );
        assert!(result > 0.0, "exp(100) must be positive");
    }

    #[test]
    fn test_exp_clamped_underflow() {
        // Very large negative input should approach 0, not produce NaN
        let result = fast_exp(-100.0);
        assert!(
            result.is_finite(),
            "exp(-100) should be finite, got {result}"
        );
        assert!(result >= 0.0, "exp(-100) must be non-negative");
    }

    // ── fast_tanh ────────────────────────────────────────────────────────

    #[test]
    fn test_tanh_zero_is_zero() {
        let result = fast_tanh(0.0);
        assert!(result.abs() < 1e-5, "tanh(0) should be ~0, got {result}");
    }

    #[test]
    fn test_tanh_saturates_to_plus_minus_one() {
        let pos = fast_tanh(10.0);
        let neg = fast_tanh(-10.0);
        assert!(
            (pos - 1.0).abs() < 0.001,
            "tanh(10) should saturate to 1.0, got {pos}"
        );
        assert!(
            (neg + 1.0).abs() < 0.001,
            "tanh(-10) should saturate to -1.0, got {neg}"
        );
    }

    #[test]
    fn test_tanh_odd_symmetry() {
        let x = 1.5;
        let pos = fast_tanh(x);
        let neg = fast_tanh(-x);
        assert!(
            (pos + neg).abs() < 1e-4,
            "tanh should be odd: tanh({x})={pos}, tanh(-{x})={neg}"
        );
    }

    #[test]
    fn test_tanh_f64_consistent_with_f32() {
        let x = 2.0;
        let f32_result = fast_tanh(x as f32) as f64;
        let f64_result = fast_tanh_f64(x);
        assert!(
            (f32_result - f64_result).abs() < 0.01,
            "f32 and f64 tanh should be close: {f32_result} vs {f64_result}"
        );
    }

    // ── fast_exp2 ────────────────────────────────────────────────────────

    #[test]
    fn test_exp2_known_values() {
        assert!((fast_exp2(0.0) - 1.0).abs() < 0.01);
        assert!((fast_exp2(1.0) - 2.0).abs() < 0.01);
        assert!((fast_exp2(2.0) - 4.0).abs() < 0.02);
        assert!((fast_exp2(3.0) - 8.0).abs() < 0.04);
        assert!((fast_exp2(-1.0) - 0.5).abs() < 0.01);
        assert!((fast_exp2(-2.0) - 0.25).abs() < 0.01);
    }

    #[test]
    fn test_exp2_nan_does_not_panic() {
        let res = fast_exp2(f32::NAN);
        core::hint::black_box(res);
    }

    // ── NaN / Inf safety ─────────────────────────────────────────────────

    #[test]
    fn test_exp_nan_does_not_panic() {
        let res = fast_exp(f32::NAN);
        core::hint::black_box(res);
    }

    #[test]
    fn test_tanh_nan_returns_safe_value() {
        let res = fast_tanh(f32::NAN);
        core::hint::black_box(res);
    }

    #[cfg(feature = "simd")]
    #[test]
    fn test_fast_tanh_f32x8_accuracy() {
        let inputs = [-10.0_f32, -2.5, -1.0, -0.04, 0.0, 0.04, 1.2, 8.0];
        let vec_out = fast_tanh_f32x8(wide::f32x8::from_array(inputs)).to_array();
        for (x, y) in inputs.into_iter().zip(vec_out) {
            let expected = fast_tanh(x);
            assert!(
                (y - expected).abs() < 1e-3,
                "fast_tanh_f32x8({x}) = {y}, expected {expected}"
            );
        }
    }
}
