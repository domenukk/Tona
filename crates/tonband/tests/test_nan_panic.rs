#[test]
fn test_nan_panic() {
    let color = f32::NAN;
    let clamped = color.clamp(0.0, 1.0);
    // NaN.clamp() returns NaN (it doesn't panic in Rust).
    // Verify this behavior is understood and documented.
    assert!(clamped.is_nan(), "NaN.clamp(0.0, 1.0) should still be NaN");
}
