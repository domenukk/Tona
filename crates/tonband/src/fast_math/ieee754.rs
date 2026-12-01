// ── Branchless IEEE 754 helpers ──────────────────────────────────────────────

/// IEEE-754 binary64 exponent mask (`0x7FF0_0000_0000_0000`).
const F64_EXP_MASK: u64 = 0x7FF0_0000_0000_0000;
/// IEEE-754 binary64 sign bit (`0x8000_0000_0000_0000`).
const F64_SIGN_BIT: u64 = 0x8000_0000_0000_0000;

/// Soft-float-free `f64::is_finite()` via IEEE-754 bit inspection (zero `__aeabi_dcmp*` on Cortex-M33).
#[inline]
#[must_use]
pub const fn f64_is_finite_bits(x: f64) -> bool {
    (x.to_bits() & F64_EXP_MASK) != F64_EXP_MASK
}

/// Soft-float-free `x > 0.0` check on `f64` via IEEE-754 bit inspection (`false` for `<= 0.0` and `NaN`).
#[inline]
#[must_use]
pub const fn f64_is_pos_bits(x: f64) -> bool {
    let b = x.to_bits();
    (b & F64_SIGN_BIT) == 0 && b != 0 && b <= F64_EXP_MASK
}

/// Branchless absolute value via sign-bit clear. Single cycle on any FPU.
#[inline]
#[must_use]
pub const fn fast_absf(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7FFF_FFFF)
}

/// Branchless sign extraction: returns +1.0 or -1.0 (returns +1.0 for ±0.0).
/// Copies the sign bit of `x` onto 1.0f32.
#[inline]
#[must_use]
pub const fn fast_signf(x: f32) -> f32 {
    f32::from_bits((x.to_bits() & 0x8000_0000) | 0x3F80_0000)
}

/// Cast-based floor (`vcvt`/`vselgt.f32` on ARMv8-M `FPv5-SP-D16`, `0` `libm::floorf` calls).
/// Only valid for |x| < 2^31 (always true in our audio-rate inputs).
#[inline(always)]
#[must_use]
pub fn fast_floorf(x: f32) -> f32 {
    let i = x as i32;
    let fi = i as f32;
    // If truncation rounded towards zero (up for negatives), subtract 1
    if fi > x { fi - 1.0 } else { fi }
}

/// Simultaneous cast-based floor returning both `(floor_f32, floor_i32)` with a single
/// float-to-int conversion, avoiding a second `floor_scaled as i32` conversion in LUT indexers.
#[inline(always)]
#[must_use]
pub fn fast_floorf_with_int(x: f32) -> (f32, i32) {
    let mut i = x as i32;
    let mut fi = i as f32;
    if fi > x {
        i = i.wrapping_sub(1);
        fi -= 1.0;
    }
    (fi, i)
}

/// Upper magnitude bound below which `0x7EF3_11C2 - x.to_bits()` produces a normal initial guess.
const RECIPROCAL_MAX_NORMAL_ABS: f32 = 8.5e37;

/// Fast approximate reciprocal via Newton-Raphson (2 iterations).
///
/// ~4 cycles on Cortex-M33 (3 muls + 3 subs) vs ~14 for hardware `fdiv`.
/// Max relative error ≈ 0.001% across `[f32::MIN_POSITIVE, 8.5e37)`.
/// Safely saturates subnormals/zeros to `±Inf` and `|x| >= 8.5e37` to `±0.0`.
#[inline]
#[must_use]
pub fn fast_reciprocal(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    let abs_x = fast_absf(x);
    if abs_x < f32::MIN_POSITIVE {
        return fast_signf(x) * f32::INFINITY;
    }
    if abs_x >= RECIPROCAL_MAX_NORMAL_ABS {
        return fast_signf(x) * 0.0;
    }
    // Initial guess via IEEE 754 bit hack: 1/x ≈ 2^(127 - exponent) * mantissa_approx
    let i = 0x7EF3_11C2_u32.wrapping_sub(x.to_bits());
    let mut y = f32::from_bits(i);
    // Two Newton-Raphson refinements: y = y * (2 - x * y)
    y *= 2.0 - x * y;
    y *= 2.0 - x * y;
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── fast_absf ────────────────────────────────────────────────────────

    #[test]
    fn test_absf_positive_unchanged() {
        assert_eq!(fast_absf(42.0), 42.0);
        assert_eq!(fast_absf(0.001), 0.001);
    }

    #[test]
    fn test_absf_negative_flipped() {
        assert_eq!(fast_absf(-42.0), 42.0);
        assert_eq!(fast_absf(-0.001), 0.001);
    }

    #[test]
    fn test_absf_zero_and_special() {
        assert_eq!(fast_absf(0.0), 0.0);
        assert_eq!(fast_absf(-0.0), 0.0);
        assert!(fast_absf(f32::NAN).is_nan());
        assert_eq!(fast_absf(f32::INFINITY), f32::INFINITY);
        assert_eq!(fast_absf(f32::NEG_INFINITY), f32::INFINITY);
    }

    // ── fast_signf ───────────────────────────────────────────────────────

    #[test]
    fn test_signf_positive() {
        assert_eq!(fast_signf(42.0), 1.0);
        assert_eq!(fast_signf(0.0), 1.0);
    }

    #[test]
    fn test_signf_negative() {
        assert_eq!(fast_signf(-42.0), -1.0);
        assert_eq!(fast_signf(-0.0), -1.0);
    }

    #[test]
    fn test_signf_special_values() {
        assert_eq!(fast_signf(f32::INFINITY), 1.0);
        assert_eq!(fast_signf(f32::NEG_INFINITY), -1.0);
    }

    // ── fast_floorf ──────────────────────────────────────────────────────

    #[test]
    fn test_floorf_integer_values() {
        assert_eq!(fast_floorf(5.0), 5.0);
        assert_eq!(fast_floorf(-3.0), -3.0);
        assert_eq!(fast_floorf(0.0), 0.0);
    }

    #[test]
    fn test_floorf_fractional_positive() {
        assert_eq!(fast_floorf(2.7), 2.0);
        assert_eq!(fast_floorf(0.1), 0.0);
        assert_eq!(fast_floorf(0.999), 0.0);
    }

    #[test]
    fn test_floorf_fractional_negative() {
        assert_eq!(fast_floorf(-2.3), -3.0);
        assert_eq!(fast_floorf(-0.1), -1.0);
    }

    // ── fast_reciprocal ──────────────────────────────────────────────────

    #[test]
    fn test_reciprocal_accuracy() {
        let x = 4.0;
        let recip = fast_reciprocal(x);
        assert!(
            (recip - 0.25).abs() < 0.001,
            "1/4 should be ~0.25, got {recip}"
        );
    }

    #[test]
    fn test_reciprocal_negative() {
        let x = -2.0;
        let recip = fast_reciprocal(x);
        assert!(
            (recip + 0.5).abs() < 0.001,
            "1/(-2) should be ~-0.5, got {recip}"
        );
    }

    #[test]
    fn test_reciprocal_small_value() {
        let x = 0.01;
        let recip = fast_reciprocal(x);
        assert!(
            (recip - 100.0).abs() < 1.0,
            "1/0.01 should be ~100, got {recip}"
        );
    }
}
