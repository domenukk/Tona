/// Safe exp function to avoid denormals in envelopes
#[inline]
#[must_use]
pub fn safe_exp(x: f32) -> f32 {
    let y = crate::fast_math::fast_exp(x);
    if y.abs() < 1e-20 { 0.0 } else { y }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_safe_exp_at_zero_is_one() {
        let result = safe_exp(0.0);
        assert!(
            (result - 1.0).abs() < 0.01,
            "safe_exp(0) should be ~1.0, got {result}"
        );
    }

    #[test]
    fn test_safe_exp_positive_input() {
        let result = safe_exp(1.0);
        // e^1 ≈ 2.718
        assert!(
            (result - core::f32::consts::E).abs() < 0.1,
            "safe_exp(1) should be ~2.718, got {result}"
        );
    }

    #[test]
    fn test_safe_exp_large_negative_flushes_to_zero() {
        let result = safe_exp(-100.0);
        assert!(
            (result - 0.0).abs() < f32::EPSILON,
            "safe_exp(-100) should be flushed to 0.0, got {result}"
        );
    }

    #[test]
    fn test_safe_exp_moderate_negative() {
        let result = safe_exp(-5.0);
        // e^-5 ≈ 0.00674
        assert!(
            result > 0.001 && result < 0.02,
            "safe_exp(-5) should be ~0.0067, got {result}"
        );
    }

    #[test]
    fn test_safe_exp_returns_finite_for_large_positive() {
        // fast_exp may saturate for very large positive values;
        // the result should still be finite (or a large number).
        let result = safe_exp(10.0);
        assert!(
            result.is_finite(),
            "safe_exp(10) should be finite, got {result}"
        );
        assert!(result > 1.0, "safe_exp(10) should be > 1.0, got {result}");
    }
}
