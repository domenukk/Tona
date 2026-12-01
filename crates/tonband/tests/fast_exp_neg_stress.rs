use tonband::fast_math::exp::fast_exp_neg;

#[test]
fn test_fast_exp_neg_stress() {
    // sub-nanosecond duration constraints often result in dividing by tiny numbers yielding huge values
    let test_cases: Vec<(f32, Option<f32>)> = vec![
        (1e20, Some(0.0)), // exp(-huge) → 0
        (1e10, Some(0.0)),
        (1e9, Some(0.0)),
        (1000.0, Some(0.0)),
        (100.0, Some(0.0)),
        (10.0, None), // exp(-10) ≈ 0.000_045_4
        (1e-10, None),
        (1e-15, None),
        (1e-20, None),
        (0.0, Some(1.0)), // exp(0) = 1
        (-0.0, Some(1.0)),
    ];

    for (x, expected) in &test_cases {
        let y = fast_exp_neg(*x);
        assert!(y.is_finite(), "fast_exp_neg({x}) should be finite, got {y}");
        assert!(
            y >= 0.0,
            "fast_exp_neg({x}) should be non-negative, got {y}"
        );
        if let Some(expected_val) = expected {
            assert!(
                (y - expected_val).abs() < 0.01,
                "fast_exp_neg({x}) = {y}, expected ≈ {expected_val}"
            );
        }
    }

    // Edge cases that may produce non-finite results — just ensure no panic
    let edge_cases = [
        f32::MAX,
        f32::MIN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for &x in &edge_cases {
        let y = fast_exp_neg(x);
        // These may not be finite, but they should not panic
        std::hint::black_box(y);
    }
}
