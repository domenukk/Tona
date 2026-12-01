use crate::fast_math::exp::{fast_exp, fast_exp2, fast_tanh};

// ── FastMathExt Extension Trait ──────────────────────────────────────────────

/// Extension trait to provide fast math methods directly on `f32`.
pub trait FastMathExt {
    #[must_use]
    fn fast_floor(self) -> Self;
    #[must_use]
    fn fast_ceil(self) -> Self;
    #[must_use]
    fn fast_round(self) -> Self;
    #[must_use]
    fn fast_sqrt(self) -> Self;
    #[must_use]
    fn fast_log2(self) -> Self;
    #[must_use]
    fn fast_log10(self) -> Self;
    #[must_use]
    fn fast_powf(self, exponent: Self) -> Self;
    #[must_use]
    fn fast_tanh(self) -> Self;
    #[must_use]
    fn fast_exp(self) -> Self;
    #[must_use]
    fn fast_exp2(self) -> Self;
    /// `self * a + b`: a fused multiply-add instruction when the target has hardware FMA,
    /// otherwise a plain multiply and add. `f32::mul_add` without hardware FMA lowers to a
    /// slow libm `fmaf` call, which is far too expensive for per-sample DSP loops.
    #[must_use]
    fn fast_mul_add(self, a: Self, b: Self) -> Self;
}

impl FastMathExt for f32 {
    #[inline]
    fn fast_floor(self) -> Self {
        crate::fast_math::floor_f32(self)
    }

    #[inline]
    fn fast_ceil(self) -> Self {
        crate::fast_math::ceil_f32(self)
    }

    #[inline]
    fn fast_round(self) -> Self {
        crate::fast_math::round_f32(self)
    }

    #[inline]
    fn fast_sqrt(self) -> Self {
        if self <= 0.0 {
            return 0.0;
        }
        #[cfg(feature = "std")]
        {
            Self::sqrt(self)
        }
        #[cfg(not(feature = "std"))]
        {
            libm::sqrtf(self)
        }
    }

    #[inline]
    fn fast_log2(self) -> Self {
        const F32_SIGN_MASK: u32 = 0x8000_0000;
        const F32_ABS_MASK: u32 = 0x7FFF_FFFF;
        const F32_EXP_INF_BITS: u32 = 0x7F80_0000;
        const F32_MIN_NORMAL_BITS: u32 = 0x0080_0000;
        const F32_MANTISSA_MASK: u32 = 0x007F_FFFF;
        const F32_ONE_BITS: u32 = 0x3F80_0000;
        const F32_EXP_BIAS: i32 = 127;
        const F32_MIN_NORMAL_EXP: i32 = -126;
        const F32_SIGN_AND_EXP_ZEROS: u32 = 8;

        let bits = self.to_bits();
        if (bits & F32_ABS_MASK) > F32_EXP_INF_BITS || bits == F32_EXP_INF_BITS {
            return self;
        }
        if bits == 0 || (bits & F32_SIGN_MASK) != 0 {
            return Self::NEG_INFINITY;
        }
        let (exponent, mant_bits) = if bits < F32_MIN_NORMAL_BITS {
            let shift = bits.leading_zeros() - F32_SIGN_AND_EXP_ZEROS;
            let normalized = bits << shift;
            (
                F32_MIN_NORMAL_EXP - (shift as i32),
                (normalized & F32_MANTISSA_MASK) | F32_ONE_BITS,
            )
        } else {
            (
                (((bits >> 23) & 0xFF) as i32) - F32_EXP_BIAS,
                (bits & F32_MANTISSA_MASK) | F32_ONE_BITS,
            )
        };
        let m = Self::from_bits(mant_bits) - 1.0;

        // 3rd-order polynomial approximation for log2(1+m) on [0, 1]
        // Max error ≈ 0.005 (leads to ~0.03 dB error in linear_to_db)
        let p = m * (core::f32::consts::LOG2_E + m * (-0.606_737 + m * 0.164_042));

        // Ensure accurate zero crossing around 1.0
        exponent as Self + p
    }

    #[inline]
    fn fast_log10(self) -> Self {
        self.fast_log2() * core::f32::consts::LOG10_2 // log10(2)
    }

    #[inline]
    fn fast_powf(self, exponent: Self) -> Self {
        if self <= 0.0 {
            return 0.0;
        }
        fast_exp2(exponent * self.fast_log2())
    }

    #[inline]
    fn fast_tanh(self) -> Self {
        fast_tanh(self)
    }

    #[inline]
    fn fast_exp(self) -> Self {
        fast_exp(self)
    }

    #[inline]
    fn fast_exp2(self) -> Self {
        fast_exp2(self)
    }

    #[inline]
    fn fast_mul_add(self, a: Self, b: Self) -> Self {
        #[cfg(target_feature = "fma")]
        {
            self.mul_add(a, b)
        }
        #[cfg(not(target_feature = "fma"))]
        {
            self * a + b
        }
    }
}
// ── no_std Float Extensions ─────────────────────────────────────────────────
pub trait MissingFloatExt {
    #[must_use]
    fn sin(self) -> Self;
    #[must_use]
    fn cos(self) -> Self;
    #[must_use]
    fn tan(self) -> Self;
    #[must_use]
    fn exp(self) -> Self;
    #[must_use]
    fn exp2(self) -> Self;
    #[must_use]
    fn ln(self) -> Self;
    #[must_use]
    fn powf(self, n: Self) -> Self;
    #[must_use]
    fn round(self) -> Self;
    #[must_use]
    fn log10(self) -> Self;
    #[must_use]
    fn sqrt(self) -> Self;
    #[must_use]
    fn max(self, other: Self) -> Self;
    #[must_use]
    fn min(self, other: Self) -> Self;
    #[must_use]
    fn fract(self) -> Self;
    #[must_use]
    fn floor(self) -> Self;
    #[must_use]
    fn ceil(self) -> Self;
    #[must_use]
    fn abs(self) -> Self;
    #[must_use]
    fn atan2(self, other: Self) -> Self;
    #[must_use]
    fn is_nan(&self) -> bool;
    #[must_use]
    fn trunc(self) -> Self;
    #[must_use]
    fn mul_add(self, a: Self, b: Self) -> Self;
    #[must_use]
    fn rem_euclid(self, rhs: Self) -> Self;
}

#[cfg(not(feature = "std"))]
impl MissingFloatExt for f32 {
    #[inline]
    fn sin(self) -> Self {
        crate::fast_math::sin_exact_f32(self)
    }
    #[inline]
    fn cos(self) -> Self {
        crate::fast_math::cos_exact_f32(self)
    }
    #[inline]
    fn tan(self) -> Self {
        crate::fast_math::tan_exact_f32(self)
    }
    #[inline]
    fn exp(self) -> Self {
        libm::expf(self)
    }
    #[inline]
    fn exp2(self) -> Self {
        crate::fast_math::exp2_exact_f32(self)
    }
    #[inline]
    fn ln(self) -> Self {
        crate::fast_math::ln_exact_f32(self)
    }
    #[inline]
    fn powf(self, n: Self) -> Self {
        libm::powf(self, n)
    }
    #[inline]
    fn round(self) -> Self {
        crate::fast_math::round_f32(self)
    }
    #[inline]
    fn log10(self) -> Self {
        libm::log10f(self)
    }
    #[inline]
    fn sqrt(self) -> Self {
        libm::sqrtf(self)
    }
    #[inline]
    fn max(self, other: Self) -> Self {
        if self > other { self } else { other }
    }
    #[inline]
    fn min(self, other: Self) -> Self {
        if self < other { self } else { other }
    }
    #[inline]
    fn fract(self) -> Self {
        crate::fast_math::fract_f32(self)
    }
    #[inline]
    fn floor(self) -> Self {
        crate::fast_math::floor_f32(self)
    }
    #[inline]
    fn ceil(self) -> Self {
        crate::fast_math::ceil_f32(self)
    }
    #[inline]
    fn atan2(self, other: Self) -> Self {
        libm::atan2f(self, other)
    }
    #[inline]
    fn abs(self) -> Self {
        Self::abs(self)
    }
    #[inline]
    fn is_nan(&self) -> bool {
        ((*self).to_bits() & 0x7FFF_FFFF) > 0x7F80_0000
    }
    #[inline]
    fn trunc(self) -> Self {
        crate::fast_math::trunc_f32(self)
    }
    #[inline]
    fn mul_add(self, a: Self, b: Self) -> Self {
        self * a + b
    }
    #[inline]
    fn rem_euclid(self, rhs: Self) -> Self {
        crate::dsp::rem_euclid_f32(self, rhs)
    }
}

#[cfg(not(feature = "std"))]
impl MissingFloatExt for f64 {
    #[inline]
    fn sin(self) -> Self {
        libm::sin(self)
    }
    #[inline]
    fn cos(self) -> Self {
        libm::cos(self)
    }
    #[inline]
    fn tan(self) -> Self {
        libm::tan(self)
    }
    #[inline]
    fn exp(self) -> Self {
        libm::exp(self)
    }
    #[inline]
    fn exp2(self) -> Self {
        libm::exp2(self)
    }
    #[inline]
    fn ln(self) -> Self {
        libm::log(self)
    }
    #[inline]
    fn powf(self, n: Self) -> Self {
        libm::pow(self, n)
    }
    #[inline]
    fn round(self) -> Self {
        libm::round(self)
    }
    #[inline]
    fn log10(self) -> Self {
        libm::log10(self)
    }
    #[inline]
    fn sqrt(self) -> Self {
        libm::sqrt(self)
    }
    #[inline]
    fn max(self, other: Self) -> Self {
        if self > other { self } else { other }
    }
    #[inline]
    fn min(self, other: Self) -> Self {
        if self < other { self } else { other }
    }
    #[inline]
    fn fract(self) -> Self {
        self - libm::floor(self)
    }
    #[inline]
    fn floor(self) -> Self {
        libm::floor(self)
    }
    #[inline]
    fn ceil(self) -> Self {
        libm::ceil(self)
    }
    #[inline]
    fn atan2(self, other: Self) -> Self {
        libm::atan2(self, other)
    }
    #[inline]
    fn abs(self) -> Self {
        libm::fabs(self)
    }
    #[inline]
    fn is_nan(&self) -> bool {
        ((*self).to_bits() & 0x7FFF_FFFF_FFFF_FFFF) > 0x7FF0_0000_0000_0000
    }
    #[inline]
    fn trunc(self) -> Self {
        libm::trunc(self)
    }
    #[inline]
    fn mul_add(self, a: Self, b: Self) -> Self {
        self * a + b
    }
    #[inline]
    fn rem_euclid(self, rhs: Self) -> Self {
        crate::dsp::rem_euclid_f64(self, rhs)
    }
}

#[cfg(feature = "std")]
impl MissingFloatExt for f32 {
    #[inline]
    fn sin(self) -> Self {
        Self::sin(self)
    }
    #[inline]
    fn cos(self) -> Self {
        Self::cos(self)
    }
    #[inline]
    fn tan(self) -> Self {
        Self::tan(self)
    }
    #[inline]
    fn exp(self) -> Self {
        Self::exp(self)
    }
    #[inline]
    fn exp2(self) -> Self {
        Self::exp2(self)
    }
    #[inline]
    fn ln(self) -> Self {
        Self::ln(self)
    }
    #[inline]
    fn powf(self, n: Self) -> Self {
        Self::powf(self, n)
    }
    #[inline]
    fn round(self) -> Self {
        Self::round(self)
    }
    #[inline]
    fn log10(self) -> Self {
        Self::log10(self)
    }
    #[inline]
    fn sqrt(self) -> Self {
        Self::sqrt(self)
    }
    #[inline]
    fn max(self, other: Self) -> Self {
        Self::max(self, other)
    }
    #[inline]
    fn min(self, other: Self) -> Self {
        Self::min(self, other)
    }
    #[inline]
    fn fract(self) -> Self {
        Self::fract(self)
    }
    #[inline]
    fn floor(self) -> Self {
        Self::floor(self)
    }
    #[inline]
    fn ceil(self) -> Self {
        Self::ceil(self)
    }
    #[inline]
    fn atan2(self, other: Self) -> Self {
        Self::atan2(self, other)
    }
    #[inline]
    fn abs(self) -> Self {
        Self::abs(self)
    }
    #[inline]
    fn is_nan(&self) -> bool {
        Self::is_nan(*self)
    }
    #[inline]
    fn trunc(self) -> Self {
        Self::trunc(self)
    }
    #[inline]
    fn mul_add(self, a: Self, b: Self) -> Self {
        Self::mul_add(self, a, b)
    }
    #[inline]
    fn rem_euclid(self, rhs: Self) -> Self {
        Self::rem_euclid(self, rhs)
    }
}

#[cfg(feature = "std")]
impl MissingFloatExt for f64 {
    #[inline]
    fn sin(self) -> Self {
        Self::sin(self)
    }
    #[inline]
    fn cos(self) -> Self {
        Self::cos(self)
    }
    #[inline]
    fn tan(self) -> Self {
        Self::tan(self)
    }
    #[inline]
    fn exp(self) -> Self {
        Self::exp(self)
    }
    #[inline]
    fn exp2(self) -> Self {
        Self::exp2(self)
    }
    #[inline]
    fn ln(self) -> Self {
        Self::ln(self)
    }
    #[inline]
    fn powf(self, n: Self) -> Self {
        Self::powf(self, n)
    }
    #[inline]
    fn round(self) -> Self {
        Self::round(self)
    }
    #[inline]
    fn log10(self) -> Self {
        Self::log10(self)
    }
    #[inline]
    fn sqrt(self) -> Self {
        Self::sqrt(self)
    }
    #[inline]
    fn max(self, other: Self) -> Self {
        Self::max(self, other)
    }
    #[inline]
    fn min(self, other: Self) -> Self {
        Self::min(self, other)
    }
    #[inline]
    fn fract(self) -> Self {
        Self::fract(self)
    }
    #[inline]
    fn floor(self) -> Self {
        Self::floor(self)
    }
    #[inline]
    fn ceil(self) -> Self {
        Self::ceil(self)
    }
    #[inline]
    fn atan2(self, other: Self) -> Self {
        Self::atan2(self, other)
    }
    #[inline]
    fn abs(self) -> Self {
        Self::abs(self)
    }
    #[inline]
    fn is_nan(&self) -> bool {
        Self::is_nan(*self)
    }
    #[inline]
    fn trunc(self) -> Self {
        Self::trunc(self)
    }
    #[inline]
    fn mul_add(self, a: Self, b: Self) -> Self {
        Self::mul_add(self, a, b)
    }
    #[inline]
    fn rem_euclid(self, rhs: Self) -> Self {
        Self::rem_euclid(self, rhs)
    }
}

#[cfg(test)]
mod tests {
    // ── FastMathExt trait tests ──────────────────────────────────────────

    #[test]
    fn test_fast_floor_ceil_round() {
        use super::FastMathExt;
        assert_eq!(2.7_f32.fast_floor(), 2.0);
        assert_eq!((-2.3_f32).fast_floor(), -3.0);
        assert_eq!(2.1_f32.fast_ceil(), 3.0);
        assert_eq!((-2.9_f32).fast_ceil(), -2.0);
        assert_eq!(2.5_f32.fast_round(), 3.0);
        assert_eq!(2.4_f32.fast_round(), 2.0);
    }

    #[test]
    fn test_fast_sqrt_accuracy() {
        use super::FastMathExt;
        let val = 16.0_f32;
        let result = val.fast_sqrt();
        assert!(
            (result - 4.0).abs() < 0.01,
            "fast_sqrt(16) should be ~4.0, got {result}"
        );
        // sqrt(0) = 0
        assert_eq!(0.0_f32.fast_sqrt(), 0.0);
        // Negative input returns 0 (clamped)
        assert_eq!((-1.0_f32).fast_sqrt(), 0.0);
    }

    #[test]
    fn test_fast_log2_known_values() {
        use super::FastMathExt;
        // log2(1) = 0
        let log_one = 1.0_f32.fast_log2();
        assert!(
            log_one.abs() < 0.01,
            "fast_log2(1) should be ~0, got {log_one}"
        );
        // log2(2) = 1
        let log_two = 2.0_f32.fast_log2();
        assert!(
            (log_two - 1.0).abs() < 0.01,
            "fast_log2(2) should be ~1.0, got {log_two}"
        );
        // log2(0) = -inf
        assert_eq!(0.0_f32.fast_log2(), f32::NEG_INFINITY);
    }

    #[test]
    fn test_fast_powf_identity_and_square() {
        use super::FastMathExt;
        // x^1 ≈ x
        let val = 3.0_f32;
        let pow1 = val.fast_powf(1.0);
        assert!((pow1 - 3.0).abs() < 0.05, "3^1 should be ~3.0, got {pow1}");
        // x^2 ≈ x*x
        let pow2 = val.fast_powf(2.0);
        assert!((pow2 - 9.0).abs() < 0.2, "3^2 should be ~9.0, got {pow2}");
        // 0^n = 0 (or clamped)
        assert_eq!(0.0_f32.fast_powf(2.0), 0.0);
    }

    #[test]
    fn test_fast_tanh_and_exp_delegation() {
        use super::FastMathExt;
        // These delegate to the free functions — verify they don't diverge
        let tanh_ext = 1.0_f32.fast_tanh();
        let tanh_free = crate::fast_math::exp::fast_tanh(1.0);
        assert_eq!(tanh_ext, tanh_free);

        let exp_ext = 1.0_f32.fast_exp();
        let exp_free = crate::fast_math::exp::fast_exp(1.0);
        assert_eq!(exp_ext, exp_free);
    }
}
