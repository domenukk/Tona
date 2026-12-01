use super::*;

#[test]
fn test_smoothed_biquad() {
    let initial_coeffs = BiquadCoeffs::default();
    let target_coeffs = BiquadCoeffs {
        b0: 2.0,
        ..Default::default()
    };

    let mut filter = SmoothedBiquad::new(initial_coeffs, 0.5);
    filter.set_target(target_coeffs);

    let input = 1.0f32;
    let output1 = filter.process(input);
    // First sample should be halfway between 1.0 and 2.0
    assert!((output1 - 1.5).abs() < 1e-5);

    let output2 = filter.process(input);
    // Second sample should be halfway between 1.5 and 2.0 -> 1.75
    assert!((output2 - 1.75).abs() < 1e-5);
}

#[test]
fn test_default_coeffs() {
    let coeffs = BiquadCoeffs::default();
    let mut state = Df2tBiquadState::new();

    let input = 1.0f32;
    let output = state.process(input, &coeffs);
    assert_eq!(output, input);

    let input2 = 2.0f32;
    let output2 = state.process(input2, &coeffs);
    assert_eq!(output2, input2);
}

#[test]
fn test_peaking_coeffs() {
    let sample_rate = 44100.0f32;
    let frequency = 1000.0f32;
    let q = 1.0f32;
    let gain_db = 6.0f32;

    let coeffs = BiquadCoeffs::peaking(sample_rate, frequency, q, gain_db);

    assert!(!coeffs.b0.is_nan());
    assert!(!coeffs.b1.is_nan());
    assert!(!coeffs.b2.is_nan());
    assert!(!coeffs.a1.is_nan());
    assert!(!coeffs.a2.is_nan());
}

#[test]
fn test_low_shelf_coeffs() {
    let sample_rate = 44100.0f32;
    let frequency = 1000.0f32;
    let q = 1.0f32;
    let gain_db = 6.0f32;

    let coeffs = BiquadCoeffs::low_shelf(sample_rate, frequency, q, gain_db);

    assert!(!coeffs.b0.is_nan());
    assert!(!coeffs.b1.is_nan());
    assert!(!coeffs.b2.is_nan());
    assert!(!coeffs.a1.is_nan());
    assert!(!coeffs.a2.is_nan());
}

#[test]
fn test_high_shelf_coeffs() {
    let sample_rate = 44100.0f32;
    let frequency = 1000.0f32;
    let q = 1.0f32;
    let gain_db = 6.0f32;

    let coeffs = BiquadCoeffs::high_shelf(sample_rate, frequency, q, gain_db);

    assert!(!coeffs.b0.is_nan());
    assert!(!coeffs.b1.is_nan());
    assert!(!coeffs.b2.is_nan());
    assert!(!coeffs.a1.is_nan());
    assert!(!coeffs.a2.is_nan());
}

/// Filter at Nyquist frequency should produce finite coefficients.
#[test]
fn test_biquad_freq_at_nyquist() {
    let sample_rate = 44100.0;
    let nyquist = sample_rate / 2.0;

    let coeffs = BiquadCoeffs::lowpass(sample_rate, nyquist, 1.0);
    assert!(coeffs.b0.is_finite(), "b0 NaN at Nyquist");
    assert!(coeffs.b1.is_finite(), "b1 NaN at Nyquist");
    assert!(coeffs.b2.is_finite(), "b2 NaN at Nyquist");
    assert!(coeffs.a1.is_finite(), "a1 NaN at Nyquist");
    assert!(coeffs.a2.is_finite(), "a2 NaN at Nyquist");
}

/// Filter above Nyquist should still produce finite coefficients.
#[test]
fn test_biquad_freq_above_nyquist() {
    let sample_rate = 44100.0;
    let coeffs = BiquadCoeffs::lowpass(sample_rate, sample_rate * 2.0, 1.0);
    assert!(coeffs.b0.is_finite(), "b0 NaN above Nyquist");
    assert!(coeffs.a1.is_finite(), "a1 NaN above Nyquist");
}

/// Q=0 should be clamped internally and not produce NaN/Inf.
#[test]
fn test_biquad_zero_q() {
    let coeffs = BiquadCoeffs::lowpass(44100.0, 1000.0, 0.0);
    assert!(coeffs.b0.is_finite(), "b0 NaN with Q=0");
    assert!(coeffs.b1.is_finite(), "b1 NaN with Q=0");
    assert!(coeffs.b2.is_finite(), "b2 NaN with Q=0");
    assert!(coeffs.a1.is_finite(), "a1 NaN with Q=0");
    assert!(coeffs.a2.is_finite(), "a2 NaN with Q=0");
}

/// Very small Q should be clamped.
#[test]
fn test_biquad_tiny_q() {
    let coeffs = BiquadCoeffs::bandpass(44100.0, 1000.0, 0.00001);
    assert!(coeffs.b0.is_finite(), "b0 NaN with tiny Q");
    assert!(coeffs.a1.is_finite(), "a1 NaN with tiny Q");
}

/// `sample_rate=0` should be clamped (`MIN_SAMPLE_RATE`).
#[test]
fn test_biquad_zero_sample_rate() {
    let coeffs = BiquadCoeffs::lowpass(0.0, 1000.0, 1.0);
    assert!(coeffs.b0.is_finite(), "b0 NaN with sample_rate=0");
    assert!(coeffs.a1.is_finite(), "a1 NaN with sample_rate=0");
}

/// Negative sample rate should be clamped.
#[test]
fn test_biquad_negative_sample_rate() {
    let coeffs = BiquadCoeffs::highpass(-44100.0, 1000.0, 1.0);
    assert!(coeffs.b0.is_finite(), "b0 NaN with negative sample_rate");
    assert!(coeffs.a1.is_finite(), "a1 NaN with negative sample_rate");
}

/// All filter types with valid parameters should produce finite coefficients.
#[test]
fn test_biquad_all_types_valid() {
    let sr = 44100.0;
    let freq = 1000.0;
    let q = 0.707;
    let gain_db = 6.0;

    let types: alloc::vec::Vec<BiquadCoeffs> = alloc::vec![
        BiquadCoeffs::lowpass(sr, freq, q),
        BiquadCoeffs::highpass(sr, freq, q),
        BiquadCoeffs::bandpass(sr, freq, q),
        BiquadCoeffs::peaking(sr, freq, q, gain_db),
        BiquadCoeffs::low_shelf(sr, freq, q, gain_db),
        BiquadCoeffs::high_shelf(sr, freq, q, gain_db),
    ];

    for (i, c) in types.iter().enumerate() {
        assert!(c.b0.is_finite(), "Type {i}: b0 NaN");
        assert!(c.b1.is_finite(), "Type {i}: b1 NaN");
        assert!(c.b2.is_finite(), "Type {i}: b2 NaN");
        assert!(c.a1.is_finite(), "Type {i}: a1 NaN");
        assert!(c.a2.is_finite(), "Type {i}: a2 NaN");
    }
}

/// Processing with default (passthrough) coefficients should not modify signal.
#[test]
fn test_biquad_default_passthrough() {
    let coeffs = BiquadCoeffs::default();
    let mut state = Df2tBiquadState::new();

    for i in 0..100 {
        let input = (i as f32) * 0.01;
        let output = state.process(input, &coeffs);
        assert_eq!(output, input, "Default coeffs should pass through");
    }
}

/// Filter output should not blow up with sustained input.
#[test]
fn test_biquad_stability() {
    let coeffs = BiquadCoeffs::lowpass(44100.0, 500.0, 0.707);
    let mut state = Df2tBiquadState::new();

    for i in 0..10000 {
        let input = (i as f32 * 0.01).sin();
        let output = state.process(input, &coeffs);
        assert!(
            output.is_finite(),
            "Output must be finite at sample {i}, got {output}"
        );
        assert!(
            output.abs() < 10.0,
            "Output must be bounded at sample {i}, got {output}"
        );
    }
}

/// `SmoothedBiquad` converges coefficients towards target.
#[test]
fn test_smoothed_biquad_convergence() {
    let initial = BiquadCoeffs::default();
    let target = BiquadCoeffs {
        b0: 2.0,
        ..Default::default()
    };

    let mut filter = SmoothedBiquad::new(initial, 0.1);
    filter.set_target(target);

    for _ in 0..1000 {
        filter.process(1.0);
    }

    assert!(
        (filter.current_coeffs.b0 - 2.0).abs() < 0.01,
        "Smoothed b0 should converge to 2.0, got {}",
        filter.current_coeffs.b0
    );
}

/// Manually crafted unstable coefficients should be clamped to passthrough.
#[test]
fn test_biquad_stability_guard_clamps_unstable() {
    let unstable = BiquadCoeffs {
        a1: 3.0, // violates |a1| < 1 + a2
        a2: 1.5, // violates |a2| < 1
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
    };
    let guarded = unstable.stability_guard();
    // Should fall back to passthrough (default)
    let default = BiquadCoeffs::default();
    assert_eq!(
        guarded.b0, default.b0,
        "Unstable b0 should be clamped to default"
    );
    assert_eq!(
        guarded.a1, default.a1,
        "Unstable a1 should be clamped to default"
    );
    assert_eq!(
        guarded.a2, default.a2,
        "Unstable a2 should be clamped to default"
    );
}

/// NaN/Inf coefficients should be clamped to passthrough.
#[test]
fn test_biquad_stability_guard_clamps_nan() {
    let nan_coeffs = BiquadCoeffs {
        a1: f64::NAN,
        a2: 0.5,
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
    };
    let guarded = nan_coeffs.stability_guard();
    let default = BiquadCoeffs::default();
    assert_eq!(
        guarded.b0, default.b0,
        "NaN a1 should result in passthrough"
    );
    assert_eq!(guarded.a1, default.a1);
}

/// Valid coefficients should pass through the stability guard unchanged.
#[test]
fn test_biquad_stability_guard_passes_valid() {
    let valid = BiquadCoeffs::lowpass(44100.0, 1000.0, 0.707);
    // If stability_guard passes them through, they should be unchanged
    let guarded = valid.stability_guard();
    assert_eq!(valid.b0, guarded.b0, "Valid b0 should pass through");
    assert_eq!(valid.a1, guarded.a1, "Valid a1 should pass through");
    assert_eq!(valid.a2, guarded.a2, "Valid a2 should pass through");
}

/// Processing with stability-guarded unstable coefficients should not blow up.
#[test]
fn test_biquad_stability_guard_prevents_blowup() {
    // Even with a very extreme gain_db, stability guard should prevent instability
    let coeffs = BiquadCoeffs::peaking(44100.0, 100.0, 0.1, 100.0);
    let mut state = Df2tBiquadState::new();

    for i in 0..1000 {
        let input = (i as f32 * 0.01).sin();
        let output = state.process(input, &coeffs);
        assert!(
            output.is_finite(),
            "Output must be finite at sample {i}, got {output}"
        );
    }
}

#[test]
fn test_biquad_process_buffer_in_place_matches_scalar() {
    let coeffs = BiquadCoeffs::lowpass(44100.0, 1000.0, 0.707);
    let mut state_scalar = Df2tBiquadState::new();
    let mut state_buffer = Df2tBiquadState::new();

    let mut samples_scalar = [0.0f32; 128];
    let mut samples_buffer = [0.0f32; 128];

    for i in 0..128 {
        let val = (i as f32 * 0.1).sin();
        samples_scalar[i] = val;
        samples_buffer[i] = val;
    }

    for s in &mut samples_scalar {
        *s = state_scalar.process(*s, &coeffs);
    }

    state_buffer.process_buffer_in_place(&mut samples_buffer, &coeffs);

    for i in 0..128 {
        assert!(
            (samples_scalar[i] - samples_buffer[i]).abs() < 1e-6,
            "Sample {i} mismatch: scalar={}, buffer={}",
            samples_scalar[i],
            samples_buffer[i]
        );
    }
}

#[test]
fn test_parameter_smoothed_biquad_high_q_sweep() {
    const SAMPLE_RATE: f32 = 44100.0;
    let mut filter = ParameterSmoothedBiquad::new(
        BiquadFilterType::Lowpass,
        SAMPLE_RATE,
        100.0,
        50.0, // High resonant Q
        0.0,
        0.01,
    );
    filter.set_target_frequency(10000.0);

    let mut max_output = 0.0f32;
    for i in 0..10000 {
        let input = ((i as f32) * 2.0 * core::f32::consts::PI * 440.0 / SAMPLE_RATE).sin();
        let output = filter.process(input);

        assert!(
            output.is_finite(),
            "Output must be finite at sample {i}, got {output}"
        );
        if output.abs() > max_output {
            max_output = output.abs();
        }
    }

    // High Q=50 filter passing through 440 Hz resonance peak is bounded < 20.0
    assert!(
        max_output < 20.0,
        "High-Q sweep output exceeded physical bounds: {max_output}"
    );
}

#[test]
fn test_smoothed_biquad_stability_guarded_peaking_transition() {
    const SAMPLE_RATE: f32 = 44100.0;
    let initial = BiquadCoeffs::peaking(SAMPLE_RATE, 100.0, 10.0, 24.0);
    let target = BiquadCoeffs::peaking(SAMPLE_RATE, 10000.0, 0.1, -24.0);

    let mut filter = SmoothedBiquad::new(initial, 0.005);
    filter.set_target(target);

    for i in 0..5000 {
        let input = ((i as f32) * 0.05).sin();
        let output = filter.process(input);
        assert!(
            output.is_finite(),
            "Output exploded at sample {i}, got {output}"
        );
        assert!(
            output.abs() < 50.0,
            "Output amplitude burst at sample {i}: {output}"
        );
    }
}

#[test]
fn test_biquad_stability_guard_rejects_poles_on_and_outside_unit_circle() {
    let slightly_outside = BiquadCoeffs {
        a1: 0.0,
        a2: 1.005,
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
    };
    let guarded = slightly_outside.stability_guard();
    assert_eq!(
        guarded.a2, 0.0,
        "a2 = 1.005 is outside unit circle and must be clamped"
    );

    let on_boundary = BiquadCoeffs {
        a1: 1.5,
        a2: 0.5,
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
    };
    let guarded_boundary = on_boundary.stability_guard();
    assert_eq!(
        guarded_boundary.a1, 0.0,
        "|a1| == 1 + a2 is on the unit circle and must be clamped"
    );
}
