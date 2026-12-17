use core::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::fast_math::ieee754::{fast_absf, fast_floorf_with_int};

/// Maximum absolute value of a signed 16-bit integer, used for fixed-point normalization.
const I16_MAX_ABS: i32 = i16::MAX as i32;

const INV_TAU: f32 = 1.0 / TAU;
/// Magnitude bit threshold (`2_097_151.0_f32.to_bits()`) catching `|phase| >= 2_097_151.0`, `±Inf`, and `NaN`.
const LUT_SAFE_PHASE_LIMIT_BITS: u32 = 2_097_151.0_f32.to_bits();
const F32_ABS_BITS_MASK: u32 = 0x7FFF_FFFF;
/// Normalized phase bound (`2^23`) beyond which `f32` has zero fractional bits (`sin(2π n) == 0`).
#[cfg(feature = "simd")]
const SIMD_SIN_PHASE_LIMIT: f32 = 8_388_608.0;
#[cfg(feature = "simd")]
const SIN_MINIMAX_C3: f32 = -0.166_666_6;
#[cfg(feature = "simd")]
const SIN_MINIMAX_C5: f32 = 0.008_333_07;
#[cfg(feature = "simd")]
const SIN_MINIMAX_C7: f32 = -0.000_198_1;
#[cfg(feature = "simd")]
const SIN_MINIMAX_C9: f32 = 0.000_002_606_728;

const QUARTER_WAVE_LUT_SIZE: usize = 256;
const QUARTER_WAVE_LUT_LEN: usize = QUARTER_WAVE_LUT_SIZE + 1;

const SIN_LUT: [f32; QUARTER_WAVE_LUT_LEN] = [
    0.000_000_000,
    0.006_135_885,
    0.012_271_538,
    0.018_406_73,
    0.024_541_229,
    0.030_674_803,
    0.036_807_223,
    0.042_938_26,
    0.049_067_674,
    0.055_195_244,
    0.061_320_736,
    0.067_443_92,
    0.073_564_57,
    0.079_682_44,
    0.085_797_31,
    0.091_908_956,
    0.098_017_14,
    0.104_121_63,
    0.110_222_207,
    0.116_318_63,
    0.122_410_68,
    0.128_498_1,
    0.134_580_7,
    0.140_658_24,
    0.146_730_47,
    0.152_797_19,
    0.158_858_15,
    0.164_913_12,
    0.170_961_89,
    0.177_004_22,
    0.183_039_89,
    0.189_068_66,
    0.195_090_32,
    0.201_104_64,
    0.207_111_37,
    0.213_110_31,
    0.219_101_24,
    0.225_083_92,
    0.231_058_1,
    0.237_023_6,
    0.242_980_18,
    0.248_927_61,
    0.254_865_65,
    0.260_794_1,
    0.266_712_75,
    0.272_621_36,
    0.278_519_7,
    0.284_407_53,
    0.290_284_66,
    0.296_150_9,
    0.302_005_95,
    0.307_849_65,
    0.313_681_75,
    0.319_502_03,
    0.325_310_3,
    0.331_106_3,
    0.336_889_86,
    0.342_660_73,
    0.348_418_68,
    0.354_163_53,
    0.359_895_05,
    0.365_612_98,
    0.371_317_2,
    0.377_007_42,
    0.382_683_43,
    0.388_345_03,
    0.393_992_04,
    0.399_624_2,
    0.405_241_3,
    0.410_843_16,
    0.416_429_55,
    0.422_000_26,
    0.427_555_08,
    0.433_093_82,
    0.438_616_25,
    0.444_122_14,
    0.449_611_34,
    0.455_083_58,
    0.460_538_72,
    0.465_976_5,
    0.471_396_74,
    0.476_799_22,
    0.482_183_78,
    0.487_550_17,
    0.492_898_2,
    0.498_227_66,
    0.503_538_37,
    0.508_830_13,
    0.514_102_76,
    0.519_356,
    0.524_589_66,
    0.529_803_63,
    0.534_997_64,
    0.540_171_44,
    0.545_325,
    0.550_457_95,
    0.555_570_24,
    0.560_661_55,
    0.565_731_8,
    0.570_780_75,
    0.575_808_17,
    0.580_813_94,
    0.585_797_85,
    0.590_759_7,
    0.595_699_3,
    0.600_616_46,
    0.605_511_07,
    0.610_382_8,
    0.615_231_6,
    0.620_057_2,
    0.624_859_5,
    0.629_638_25,
    0.634_393_3,
    0.639_124_45,
    0.643_831_55,
    0.648_514_4,
    0.653_172_85,
    0.657_806_7,
    0.662_415_8,
    0.666_999_94,
    0.671_559,
    0.676_092_7,
    0.680_601,
    0.685_083_7,
    0.689_540_57,
    0.693_971_46,
    0.698_376_24,
    0.702_754_74,
    0.707_106_77,
    0.711_432_2,
    0.715_730_85,
    0.720_002_53,
    0.724_247_1,
    0.728_464_37,
    0.732_654_3,
    0.736_816_6,
    0.740_951_1,
    0.745_057_76,
    0.749_136_4,
    0.753_186_8,
    0.757_208_8,
    0.761_202_4,
    0.765_167_24,
    0.769_103_35,
    0.773_010_43,
    0.776_888_5,
    0.780_737_2,
    0.784_556_57,
    0.788_346_4,
    0.792_106_57,
    0.795_836_9,
    0.799_537_24,
    0.803_207_5,
    0.806_847_6,
    0.810_457_17,
    0.814_036_3,
    0.817_584_8,
    0.821_102_5,
    0.824_589_3,
    0.828_045_07,
    0.831_469_6,
    0.834_862_9,
    0.838_224_7,
    0.841_555,
    0.844_853_6,
    0.848_120_33,
    0.851_355_2,
    0.854_558,
    0.857_728_6,
    0.860_866_96,
    0.863_972_84,
    0.867_046_24,
    0.870_086_97,
    0.873_095,
    0.876_070_1,
    0.879_012_2,
    0.881_921_3,
    0.884_797_1,
    0.887_639_64,
    0.890_448_75,
    0.893_224_3,
    0.895_966_23,
    0.898_674_5,
    0.901_348_8,
    0.903_989_3,
    0.906_595_7,
    0.909_168,
    0.911_706_03,
    0.914_209_8,
    0.916_679_1,
    0.919_113_9,
    0.921_514_03,
    0.923_879_5,
    0.926_210_2,
    0.928_506_1,
    0.930_766_94,
    0.932_992_8,
    0.935_183_5,
    0.937_339,
    0.939_459_2,
    0.941_544_06,
    0.943_593_44,
    0.945_607_3,
    0.947_585_6,
    0.949_528_16,
    0.951_435,
    0.953_306,
    0.955_141_2,
    0.956_940_35,
    0.958_703_46,
    0.960_430_5,
    0.962_121_4,
    0.963_776_05,
    0.965_394_44,
    0.966_976_46,
    0.968_522_1,
    0.970_031_26,
    0.971_503_9,
    0.972_939_97,
    0.974_339_37,
    0.975_702_1,
    0.977_028_13,
    0.978_317_4,
    0.979_569_8,
    0.980_785_25,
    0.981_963_9,
    0.983_105_5,
    0.984_210_1,
    0.985_277_65,
    0.986_308_1,
    0.987_301_4,
    0.988_257_6,
    0.989_176_5,
    0.990_058_2,
    0.990_902_66,
    0.991_709_77,
    0.992_479_56,
    0.993_211_9,
    0.993_907,
    0.994_564_6,
    0.995_184_7,
    0.995_767_4,
    0.996_312_6,
    0.996_820_3,
    0.997_290_43,
    0.997_723_04,
    0.998_118_1,
    0.998_475_55,
    0.998_795_45,
    0.999_077_74,
    0.999_322_4,
    0.999_529_4,
    0.999_698_8,
    0.999_830_6,
    0.999_924_7,
    0.999_981_16,
    1.000_000_000,
];
const FULL_WAVE_LUT_SIZE: usize = 1024;
const FULL_WAVE_LUT_LEN: usize = FULL_WAVE_LUT_SIZE + 1;
const FULL_WAVE_LUT_MASK: usize = FULL_WAVE_LUT_SIZE - 1;
const FULL_WAVE_LUT_SCALE: f32 = FULL_WAVE_LUT_SIZE as f32;
const QUARTER_WAVE_LUT_OFFSET: f32 = QUARTER_WAVE_LUT_SIZE as f32;

/// Constructs the full-wave 1024-entry lookup table at compile time from `SIN_LUT`.
/// Size: 1025 floats (4.1 KB), perfectly cached in L1 D-Cache with zero runtime allocations.
const fn generate_full_sin_lut() -> [f32; FULL_WAVE_LUT_LEN] {
    let mut lut = [0.0f32; FULL_WAVE_LUT_LEN];
    let mut i = 0;
    while i <= FULL_WAVE_LUT_SIZE {
        lut[i] = if i <= QUARTER_WAVE_LUT_SIZE {
            SIN_LUT[i]
        } else if i <= QUARTER_WAVE_LUT_SIZE * 2 {
            SIN_LUT[QUARTER_WAVE_LUT_SIZE * 2 - i]
        } else if i <= QUARTER_WAVE_LUT_SIZE * 3 {
            -SIN_LUT[i - QUARTER_WAVE_LUT_SIZE * 2]
        } else {
            -SIN_LUT[FULL_WAVE_LUT_SIZE - i]
        };
        i += 1;
    }
    lut
}

const FULL_SIN_LUT: [f32; FULL_WAVE_LUT_LEN] = generate_full_sin_lut();

// ── Sine / Cosine ────────────────────────────────────────────────────────────

/// Fast sine approximation for normalized phase where 1.0 corresponds to 2π (one full cycle).
///
/// Input: `phase` (any `f32`). Output is in `[-1.0, 1.0]`.
/// Max absolute error ≈ 2.3e-6.
/// Operates branchlessly via power-of-two table indexing in ~4-5 CPU cycles.
#[inline(always)]
#[must_use]
pub fn fast_sin_norm(mut phase: f32) -> f32 {
    if (phase.to_bits() & F32_ABS_BITS_MASK) >= LUT_SAFE_PHASE_LIMIT_BITS {
        if !phase.is_finite() {
            return 0.0;
        }
        phase -= crate::fast_math::floor_f32(phase);
    }
    let scaled = phase * FULL_WAVE_LUT_SCALE;
    let (floor_scaled, floor_int) = fast_floorf_with_int(scaled);
    let idx = (floor_int as usize) & FULL_WAVE_LUT_MASK;
    let frac = scaled - floor_scaled;
    // SAFETY: idx <= FULL_WAVE_LUT_MASK (1023) and FULL_SIN_LUT has FULL_WAVE_LUT_LEN (1025) entries, so idx and idx + 1 are guaranteed in-bounds.
    unsafe {
        let y0 = *FULL_SIN_LUT.get_unchecked(idx);
        let y1 = *FULL_SIN_LUT.get_unchecked(idx + 1);
        y0 + frac * (y1 - y0)
    }
}

/// Fast cosine approximation for normalized phase where 1.0 corresponds to 2π.
#[inline(always)]
#[must_use]
pub fn fast_cos_norm(mut phase: f32) -> f32 {
    if (phase.to_bits() & F32_ABS_BITS_MASK) >= LUT_SAFE_PHASE_LIMIT_BITS {
        if !phase.is_finite() {
            return 0.0;
        }
        phase -= crate::fast_math::floor_f32(phase);
    }
    let scaled = phase * FULL_WAVE_LUT_SCALE + QUARTER_WAVE_LUT_OFFSET;
    let (floor_scaled, floor_int) = fast_floorf_with_int(scaled);
    let idx = (floor_int as usize) & FULL_WAVE_LUT_MASK;
    let frac = scaled - floor_scaled;
    // SAFETY: idx <= FULL_WAVE_LUT_MASK (1023) and FULL_SIN_LUT has FULL_WAVE_LUT_LEN (1025) entries, so idx and idx + 1 are guaranteed in-bounds.
    unsafe {
        let y0 = *FULL_SIN_LUT.get_unchecked(idx);
        let y1 = *FULL_SIN_LUT.get_unchecked(idx + 1);
        y0 + frac * (y1 - y0)
    }
}

/// Fast sine and cosine approximation for normalized phase where 1.0 corresponds to 2π.
/// Shares range reduction and power-of-two table lookups.
#[inline(always)]
#[must_use]
pub fn fast_sin_cos_norm(mut phase: f32) -> (f32, f32) {
    if (phase.to_bits() & F32_ABS_BITS_MASK) >= LUT_SAFE_PHASE_LIMIT_BITS {
        if !phase.is_finite() {
            return (0.0, 0.0);
        }
        phase -= crate::fast_math::floor_f32(phase);
    }
    let scaled_s = phase * FULL_WAVE_LUT_SCALE;
    let (floor_s, floor_int_s) = fast_floorf_with_int(scaled_s);
    let idx_s = (floor_int_s as usize) & FULL_WAVE_LUT_MASK;
    let frac_s = scaled_s - floor_s;

    let idx_c = (idx_s + QUARTER_WAVE_LUT_SIZE) & FULL_WAVE_LUT_MASK;
    let frac_c = frac_s;

    // SAFETY: idx_s and idx_c <= FULL_WAVE_LUT_MASK (1023) and FULL_SIN_LUT has FULL_WAVE_LUT_LEN (1025) entries, so indices and index + 1 are guaranteed in-bounds.
    unsafe {
        let ys0 = *FULL_SIN_LUT.get_unchecked(idx_s);
        let ys1 = *FULL_SIN_LUT.get_unchecked(idx_s + 1);
        let yc0 = *FULL_SIN_LUT.get_unchecked(idx_c);
        let yc1 = *FULL_SIN_LUT.get_unchecked(idx_c + 1);
        (ys0 + frac_s * (ys1 - ys0), yc0 + frac_c * (yc1 - yc0))
    }
}

#[inline]
#[must_use]
pub fn fast_sin(x: f32) -> f32 {
    fast_sin_norm(x * INV_TAU)
}

/// Fast cosine approximation. Delegates to `fast_cos_norm(x * INV_TAU)`.
#[inline]
#[must_use]
pub fn fast_cos(x: f32) -> f32 {
    fast_cos_norm(x * INV_TAU)
}

/// Fast sine and cosine approximation. Shares range reduction overhead.
#[inline]
#[must_use]
pub fn fast_sin_cos(x: f32) -> (f32, f32) {
    fast_sin_cos_norm(x * INV_TAU)
}

/// Ultra-lightweight parabolic sine approximation using a 32-bit fixed-point phase accumulator.
///
/// Input: `phase` from `0` to `u32::MAX`, representing a full cycle from `0` to `2π`.
/// Output is a float in `[-1.0, 1.0]`. Max absolute error is roughly ~4% but requires
/// no float-to-float range reduction or complex polynomials, making it ideal for LFOs
/// or very cheap test tones on embedded targets.
#[inline]
#[must_use]
pub fn fast_sin_fixed(phase: u32) -> f32 {
    // Map phase (0 to u32::MAX) to a signed 32-bit integer (-2^31 to 2^31-1)
    let phase_normalized = phase as i32;

    // Shift down to a 16-bit signed range (-I16_MAX_ABS to I16_MAX_ABS)
    let x = (phase_normalized >> 16) as i16;
    let x_i32 = i32::from(x);

    // Parabolic approximation: 4 * x * (I16_MAX_ABS - |x|) / I16_MAX_ABS
    let abs_x = if x < 0 { -x_i32 } else { x_i32 };

    // The result is roughly bounded between -I16_MAX_ABS and I16_MAX_ABS. We divide by
    // I16_MAX_ABS as f32 to normalize back to a f32 in [-1.0, 1.0].
    ((4 * x_i32 * (I16_MAX_ABS - abs_x)) / I16_MAX_ABS) as f32 / I16_MAX_ABS as f32
}

// ── Tangent (for filters) ────────────────────────────────────────────────────

/// Fast approximation of `tan(x)` using a higher-order Padé approximant.
#[inline]
#[must_use]
pub fn fast_tan(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    x * (105.0 - 10.0 * x2) / (105.0 - 45.0 * x2 + x4)
}

/// Upper normalized cutoff ratio (`fc / sr`) for filter tangent domain clamping.
const FILTER_TAN_MAX_NYQUIST_FRAC_F32: f32 = 0.495;
/// Maximum `PI * fc / sr` radian argument keeping the `[3/4]` Padé denominator strictly positive.
const FILTER_TAN_MAX_ARG_F32: f32 = FILTER_TAN_MAX_NYQUIST_FRAC_F32 * PI;
/// Double-precision maximum `PI * fc / sr` radian argument (`0.495 * PI`).
const FILTER_TAN_MAX_ARG_F64: f64 = 0.495 * core::f64::consts::PI;

/// Fast approximation of `tan(PI * fc * sr_inv)` for SVF filter coefficient computation.
///
/// This is the *specific* form used by state-variable filters:
///   `g = tan(π · fc / sr)`
///
/// Uses a higher-order Padé approximant clamped to `[0.0, 0.495 * PI]` (`NaN -> 0.0`,
/// `+Inf -> 0.495 * PI`). Accurate to within 1% for `fc/sr < 0.49` (up to just below Nyquist).
///
/// # Arguments
/// * `fc` – cutoff frequency in Hz
/// * `sr_inv` – `1.0 / sample_rate`
#[inline]
#[must_use]
pub fn fast_tan_for_filter(fc: f32, sr_inv: f32) -> f32 {
    let raw_x = PI * fc * sr_inv;
    let x = if raw_x > 0.0 {
        raw_x.min(FILTER_TAN_MAX_ARG_F32)
    } else {
        0.0
    };
    fast_tan(x)
}

/// Fast approximation of `tan(PI * fc * sr_inv)` for double-precision pipelines,
/// clamped to `[0.0, 0.495 * PI]` (`NaN -> 0.0`, `+Inf -> 0.495 * PI`).
#[inline]
#[must_use]
pub fn fast_tan_for_filter_f64(fc: f64, sr_inv: f64) -> f64 {
    let raw_x = core::f64::consts::PI * fc * sr_inv;
    let x = if raw_x > 0.0 {
        raw_x.min(FILTER_TAN_MAX_ARG_F64)
    } else {
        0.0
    };
    let x2 = x * x;
    let x4 = x2 * x2;
    x * (105.0 - 10.0 * x2) / (105.0 - 45.0 * x2 + x4)
}

/// SIMD variant: compute `fast_tan_for_filter` for 8 cutoff frequencies at once.
///
/// Each lane of `fc_vec` is a cutoff frequency; `sr_inv` is `1.0 / sample_rate`.
#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
#[must_use]
pub fn fast_tan_for_filter_f32x4(raw_x: wide::f32x4) -> wide::f32x4 {
    let x =
        (raw_x.simd_gt(wide::f32x4::ZERO) & raw_x).min(wide::f32x4::splat(FILTER_TAN_MAX_ARG_F32));
    let c105 = wide::f32x4::splat(105.0);
    let c10 = wide::f32x4::splat(10.0);
    let c45 = wide::f32x4::splat(45.0);

    let x2 = x * x;
    let x4 = x2 * x2;

    let num = x * (c105 - c10 * x2);
    let den = (c105 - c45 * x2) + x4;

    num / den
}

#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
#[must_use]
pub fn fast_tan_for_filter_f32x8(fc_vec: wide::f32x8, sr_inv: f32) -> wide::f32x8 {
    use wide::f32x8;
    let x = (f32x8::splat(PI) * fc_vec) * f32x8::splat(sr_inv);
    let parts: [wide::f32x4; 2] = bytemuck::cast(x);
    let r0 = fast_tan_for_filter_f32x4(parts[0]);
    let r1 = fast_tan_for_filter_f32x4(parts[1]);
    bytemuck::cast([r0, r1])
}

#[cfg(all(
    feature = "simd",
    not(all(target_arch = "wasm32", target_feature = "simd128"))
))]
#[inline]
#[must_use]
pub fn fast_tan_for_filter_f32x8(fc_vec: wide::f32x8, sr_inv: f32) -> wide::f32x8 {
    use wide::f32x8;
    let raw_x = (f32x8::splat(PI) * fc_vec) * f32x8::splat(sr_inv);
    let x = (raw_x.simd_gt(f32x8::ZERO) & raw_x).min(f32x8::splat(FILTER_TAN_MAX_ARG_F32));
    let x2 = x * x;
    let x4 = x2 * x2;
    x * (f32x8::splat(105.0) - f32x8::splat(10.0) * x2)
        / (f32x8::splat(105.0) - f32x8::splat(45.0) * x2 + x4)
}
/// Branchless inline SIMD floor for `wide::f32x4` using hardware integer rounding (`cvtps2dq` + `cvtdq2ps`),
/// avoiding scalar `libm::floorf` calls on targets without SSE4.1.
#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
pub fn fast_floor_f32x4(x: wide::f32x4) -> wide::f32x4 {
    let rounded = x.round_int().round_float();
    let mask = rounded.simd_gt(x);
    rounded - (mask & wide::f32x4::ONE)
}

/// Branchless inline SIMD floor for `wide::f32x8` using hardware integer rounding (`cvtps2dq` + `cvtdq2ps`),
/// avoiding 8 scalar `libm::floorf` calls per vector on targets without SSE4.1.
#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
pub fn fast_floor_f32x8(x: wide::f32x8) -> wide::f32x8 {
    let rounded = x.round_int().round_float();
    let mask = rounded.simd_gt(x);
    rounded - (mask & wide::f32x8::ONE)
}

#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
#[inline(always)]
#[must_use]
pub fn fast_sin_norm_f32x4(p: wide::f32x4) -> wide::f32x4 {
    use wide::f32x4;
    let p_safe = p.abs().simd_lt(f32x4::splat(SIMD_SIN_PHASE_LIMIT)) & p;
    let q = p_safe - f32x4::splat(0.25);
    let u = q - fast_floor_f32x4(q);
    let w = (u - f32x4::splat(0.5)).abs() - f32x4::splat(0.25);
    let z = w * f32x4::splat(TAU);
    let z2 = z * z;
    let poly = z2.mul_add(
        z2.mul_add(
            z2.mul_add(
                z2.mul_add(f32x4::splat(SIN_MINIMAX_C9), f32x4::splat(SIN_MINIMAX_C7)),
                f32x4::splat(SIN_MINIMAX_C5),
            ),
            f32x4::splat(SIN_MINIMAX_C3),
        ),
        f32x4::ONE,
    );
    z * poly
}

#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
#[inline(always)]
#[must_use]
pub fn fast_sin_f32x4(x: wide::f32x4) -> wide::f32x4 {
    fast_sin_norm_f32x4(x * wide::f32x4::splat(INV_TAU))
}

/// SIMD variant: compute `fast_sin_norm` for 8 normalized phase values (`1.0 == 2π`) at once.
#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
#[inline(always)]
#[must_use]
pub fn fast_sin_norm_f32x8(p: wide::f32x8) -> wide::f32x8 {
    let parts: [wide::f32x4; 2] = bytemuck::cast(p);
    let r0 = fast_sin_norm_f32x4(parts[0]);
    let r1 = fast_sin_norm_f32x4(parts[1]);
    bytemuck::cast([r0, r1])
}

/// SIMD variant: compute `fast_sin_norm` for 8 normalized phase values (`1.0 == 2π`) at once.
#[cfg(all(
    feature = "simd",
    not(all(target_arch = "wasm32", target_feature = "simd128"))
))]
#[inline(always)]
#[must_use]
pub fn fast_sin_norm_f32x8(p: wide::f32x8) -> wide::f32x8 {
    use wide::f32x8;
    // Zero non-finite lanes and integer-only phases (`|p| >= 2^23` where `sin(2π n) == 0.0`),
    // then shift by -0.25 cycles, wrap to [0, 1), and triangle-fold to [-0.25, 0.25].
    let p_safe = p.abs().simd_lt(f32x8::splat(SIMD_SIN_PHASE_LIMIT)) & p;
    let q = p_safe - f32x8::splat(0.25);
    let u = q - fast_floor_f32x8(q);
    let w = (u - f32x8::splat(0.5)).abs() - f32x8::splat(0.25);
    let z = w * f32x8::splat(TAU);
    let z2 = z * z;
    let poly = z2.mul_add(
        z2.mul_add(
            z2.mul_add(
                z2.mul_add(f32x8::splat(SIN_MINIMAX_C9), f32x8::splat(SIN_MINIMAX_C7)),
                f32x8::splat(SIN_MINIMAX_C5),
            ),
            f32x8::splat(SIN_MINIMAX_C3),
        ),
        f32x8::ONE,
    );
    z * poly
}

/// SIMD variant: compute `fast_sin` for 8 values at once.
///
/// Each lane is an independent angle in radians.
#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
#[must_use]
pub fn fast_sin_f32x8(x: wide::f32x8) -> wide::f32x8 {
    let parts: [wide::f32x4; 2] = bytemuck::cast(x);
    let r0 = fast_sin_f32x4(parts[0]);
    let r1 = fast_sin_f32x4(parts[1]);
    bytemuck::cast([r0, r1])
}

#[cfg(all(
    feature = "simd",
    not(all(target_arch = "wasm32", target_feature = "simd128"))
))]
#[inline]
#[must_use]
pub fn fast_sin_f32x8(x: wide::f32x8) -> wide::f32x8 {
    fast_sin_norm_f32x8(x * wide::f32x8::splat(INV_TAU))
}

#[cfg(not(feature = "simd"))]
#[inline]
#[must_use]
pub fn fast_sin_f32x8(x: wide::f32x8) -> wide::f32x8 {
    let lanes: [f32; 8] = x.into();
    wide::f32x8::from_array(lanes.map(fast_sin))
}

// ── ArcTangent ───────────────────────────────────────────────────────────────

/// Fast approximation of `atan2(y, x)` using a rational approximation.
/// Max error ≈ 0.005 radians.
/// Handles (0,0) by returning 0.0.
#[inline]
#[must_use]
pub fn fast_atan2(y: f32, x: f32) -> f32 {
    let abs_y = fast_absf(y);
    let abs_x = fast_absf(x);

    if abs_x == 0.0 && abs_y == 0.0 {
        return 0.0;
    }

    let (min, max) = if abs_x > abs_y {
        (abs_y, abs_x)
    } else {
        (abs_x, abs_y)
    };
    let r = min / max;

    // High-accuracy polynomial approximation of atan(r) on [0, 1]
    // Max error ≈ 1e-5 radians.
    let r2 = r * r;
    let poly = (((-0.013_480_47 * r2 + 0.057_477_314) * r2 - 0.121_239_07) * r2 + 0.195_635_93)
        * r2
        - 0.332_994_6;
    let angle = (poly * r2 + 0.999_995_65) * r;

    let mut angle = if abs_y > abs_x {
        FRAC_PI_2 - angle
    } else {
        angle
    };

    if x < 0.0 {
        angle = PI - angle;
    }

    if y < 0.0 {
        angle = -angle;
    }

    angle
}

#[cfg(test)]
mod tests {
    use core::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

    use super::*;

    /// Tolerance for LUT-based approximations (max error ≈ 3.8e-5 per docs).
    const LUT_TOLERANCE: f32 = 1e-4;

    // ── fast_sin / fast_cos known values ─────────────────────────────────

    #[test]
    fn test_sin_known_values() {
        assert!(fast_sin(0.0).abs() < LUT_TOLERANCE);
        assert!((fast_sin(FRAC_PI_2) - 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_sin(PI).abs() < LUT_TOLERANCE);
        assert!((fast_sin(3.0 * FRAC_PI_2) + 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_sin(TAU).abs() < LUT_TOLERANCE);
    }

    #[test]
    fn test_sin_norm_known_values() {
        assert!(fast_sin_norm(0.0).abs() < LUT_TOLERANCE);
        assert!((fast_sin_norm(0.25) - 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_sin_norm(0.5).abs() < LUT_TOLERANCE);
        assert!((fast_sin_norm(0.75) + 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_sin_norm(1.0).abs() < LUT_TOLERANCE);
        assert!(fast_sin_norm(2.0).abs() < LUT_TOLERANCE);
        assert!((fast_sin_norm(2.25) - 1.0).abs() < LUT_TOLERANCE);
        assert!((fast_cos_norm(0.0) - 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_cos_norm(0.25).abs() < LUT_TOLERANCE);
        assert!((fast_cos_norm(0.5) + 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_cos_norm(0.75).abs() < LUT_TOLERANCE);
        let (s, c) = fast_sin_cos_norm(0.125);
        let expected = core::f32::consts::FRAC_1_SQRT_2;
        assert!((s - expected).abs() < LUT_TOLERANCE);
        assert!((c - expected).abs() < LUT_TOLERANCE);
    }

    #[test]
    fn test_cos_known_values() {
        assert!((fast_cos(0.0) - 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_cos(FRAC_PI_2).abs() < LUT_TOLERANCE);
        assert!((fast_cos(PI) + 1.0).abs() < LUT_TOLERANCE);
        assert!(fast_cos(TAU) - 1.0 < LUT_TOLERANCE);
    }

    #[test]
    fn test_sin_cos_consistency() {
        let (s, c) = fast_sin_cos(FRAC_PI_4);
        let expected = core::f32::consts::FRAC_1_SQRT_2;
        assert!((s - expected).abs() < LUT_TOLERANCE);
        assert!((c - expected).abs() < LUT_TOLERANCE);
        // sin²(x) + cos²(x) ≈ 1
        assert!((s * s + c * c - 1.0).abs() < 0.001);
    }

    // ── Edge cases: large angles and negative inputs ─────────────────────

    #[test]
    fn test_sin_large_and_negative_angles() {
        // sin(100π) ≈ 0
        assert!(fast_sin(100.0 * PI).abs() < 0.01);
        // sin(-π/2) ≈ -1
        assert!((fast_sin(-FRAC_PI_2) + 1.0).abs() < LUT_TOLERANCE);
        // sin(-2π) ≈ 0
        assert!(fast_sin(-TAU).abs() < LUT_TOLERANCE);
    }

    // ── NaN / Inf safety ─────────────────────────────────────────────────

    #[test]
    fn test_sin_cos_nan_inf_do_not_panic() {
        // These must not panic; output may be garbage but must be finite or NaN
        // (not a crash). We verify no panics occur.
        let _s_nan = fast_sin(f32::NAN);
        let _c_nan = fast_cos(f32::NAN);
        let _s_inf = fast_sin(f32::INFINITY);
        let _c_inf = fast_cos(f32::INFINITY);
        let (_s, _c) = fast_sin_cos(f32::NAN);
    }

    // ── fast_sin_fixed ───────────────────────────────────────────────────

    #[test]
    fn test_sin_fixed_key_phases() {
        // phase=0 → sin(0) ≈ 0
        assert!(fast_sin_fixed(0).abs() < 0.01);
        // phase=u32::MAX/4 → sin(π/2) ≈ 1 (quarter cycle)
        let quarter = u32::MAX / 4;
        assert!((fast_sin_fixed(quarter) - 1.0).abs() < 0.05);
        // phase=u32::MAX/2 → sin(π) ≈ 0 (half cycle)
        let half = u32::MAX / 2;
        assert!(fast_sin_fixed(half).abs() < 0.01);
    }

    #[test]
    fn test_sin_fixed_output_bounded() {
        // Verify output stays within [-1, 1] across representative phases.
        for shift in 0..32_u32 {
            let phase = 1u32 << shift;
            let val = fast_sin_fixed(phase);
            assert!(
                (-1.05..=1.05).contains(&val),
                "fast_sin_fixed({phase}) = {val} out of bounds"
            );
        }
    }

    // ── fast_atan2 ───────────────────────────────────────────────────────

    #[test]
    fn test_atan2_quadrants() {
        const ATAN2_TOLERANCE: f32 = 0.01;
        // (+, +) → 0 < θ < π/2
        let a = fast_atan2(1.0, 1.0);
        assert!((a - FRAC_PI_4).abs() < ATAN2_TOLERANCE);
        // (0, 0) → 0
        assert_eq!(fast_atan2(0.0, 0.0), 0.0);
        // (-, +) → -π/4
        let b = fast_atan2(-1.0, 1.0);
        assert!((b + FRAC_PI_4).abs() < ATAN2_TOLERANCE);
        // (+, -) → ~3π/4
        let c = fast_atan2(1.0, -1.0);
        assert!((c - 3.0 * FRAC_PI_4).abs() < ATAN2_TOLERANCE);
    }

    // ── fast_tan_for_filter ──────────────────────────────────────────────

    #[test]
    fn test_tan_for_filter_accuracy() {
        const SR: f32 = 48000.0;
        const SR_INV: f32 = 1.0 / SR;
        // At low frequencies the approximation should be very accurate.
        let fc = 1000.0;
        let approx = fast_tan_for_filter(fc, SR_INV);
        let exact = (PI * fc * SR_INV).tan();
        assert!(
            (approx - exact).abs() < 0.001,
            "tan_for_filter(1kHz): approx={approx}, exact={exact}"
        );
    }

    #[cfg(feature = "simd")]
    #[test]
    fn test_fast_sin_norm_f32x8_accuracy() {
        let phases = [0.0_f32, 0.125, 0.25, 0.5, 0.75, 1.0, 2.375, -0.25];
        let vec_out = fast_sin_norm_f32x8(wide::f32x8::from_array(phases)).to_array();
        for (p, y) in phases.into_iter().zip(vec_out) {
            let expected = fast_sin_norm(p);
            assert!(
                (y - expected).abs() < 2.5e-4,
                "fast_sin_norm_f32x8({p}) = {y}, expected {expected}"
            );
        }
    }

    #[test]
    fn test_tan_for_filter_domain_clamping_scalar_and_simd() {
        const SR: f32 = 48_000.0;
        const SR_INV: f32 = 1.0 / SR;
        let max_val = fast_tan_for_filter(0.495 * SR, SR_INV);
        assert_eq!(fast_tan_for_filter(-250.0, SR_INV), 0.0);
        assert_eq!(fast_tan_for_filter(f32::NAN, SR_INV), 0.0);
        assert_eq!(fast_tan_for_filter(f32::NEG_INFINITY, SR_INV), 0.0);
        assert!((fast_tan_for_filter(28_800.0, SR_INV) - max_val).abs() < 1e-4);
        assert!((fast_tan_for_filter(f32::INFINITY, SR_INV) - max_val).abs() < 1e-4);
        assert_eq!(fast_tan_for_filter_f64(f64::NAN, 1.0 / 48_000.0), 0.0);
        assert!(fast_tan_for_filter_f64(28_800.0, 1.0 / 48_000.0) > 0.0);

        #[cfg(feature = "simd")]
        {
            let fcs = [
                -500.0_f32,
                0.0,
                1_000.0,
                23_760.0,
                28_800.0,
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
            ];
            let simd_out =
                fast_tan_for_filter_f32x8(wide::f32x8::from_array(fcs), SR_INV).to_array();
            for (fc, got) in fcs.into_iter().zip(simd_out) {
                let want = fast_tan_for_filter(fc, SR_INV);
                assert!(
                    got.is_finite() && (got - want).abs() < 1e-4,
                    "fast_tan_for_filter_f32x8({fc}) = {got}, expected {want}"
                );
            }
        }
    }
}
