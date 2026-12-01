#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::{
    fast_math::db_to_linear,
    modules::true_peak_maximizer::{MAXIMIZER_CEILING_DBTP, TruePeakMaximizerNode},
};

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 2048;

#[test]
fn test_true_peak_unity_passthrough_on_quiet_signal() {
    let mut maximizer = TruePeakMaximizerNode::default();
    maximizer.drive = 0.0;
    maximizer.ceiling = MAXIMIZER_CEILING_DBTP;

    // Quiet sine wave (-20 dBFS -> amp = 0.1)
    let original: Vec<f32> = (0..FRAMES)
        .map(|i| (2.0 * core::f32::consts::PI * 440.0 * (i as f32) / SAMPLE_RATE).sin() * 0.1)
        .collect();

    let mut buffer = original.clone();
    maximizer.process_in_place(&mut buffer, 1, FRAMES, SAMPLE_RATE);

    // After lookahead delay settles (latency_samples), the output should match delayed input with unity gain
    let latency = maximizer.latency_samples() as usize;
    for i in latency..FRAMES {
        let expected = original[i - latency];
        let actual = buffer[i];
        assert!(
            (actual - expected).abs() < 1e-4,
            "Quiet signal at frame {i} should pass through with unity gain: got {actual}, expected {expected}"
        );
    }
    assert_eq!(
        maximizer.current_gain_reduction(),
        1.0,
        "No gain reduction should be applied to quiet signals"
    );
}

#[test]
fn test_true_peak_ceiling_enforcement_under_overload() {
    let mut maximizer = TruePeakMaximizerNode::default();
    maximizer.drive = 0.0;
    maximizer.ceiling = -1.5; // -1.5 dBTP

    let ceiling_linear = db_to_linear(-1.5);

    // Overloaded signal (+6 dBFS -> amp = 2.0)
    let mut buffer: Vec<f32> = (0..FRAMES * 4)
        .map(|i| (2.0 * core::f32::consts::PI * 1000.0 * (i as f32) / SAMPLE_RATE).sin() * 2.0)
        .collect();

    maximizer.process_in_place(&mut buffer, 1, FRAMES * 4, SAMPLE_RATE);

    let latency = maximizer.latency_samples() as usize;
    // Inspect samples once limiter has engaged (past latency + attack time)
    let steady_state = &buffer[latency + 256..];

    let max_peak = steady_state.iter().map(|x| x.abs()).fold(0.0f32, f32::max);

    assert!(
        max_peak <= ceiling_linear + 0.02,
        "Maximum output peak ({max_peak}) should not exceed ceiling linear ({ceiling_linear})"
    );
    assert!(
        maximizer.current_gain_reduction() < 0.6,
        "Gain reduction should be strongly active on overloaded signal (got {})",
        maximizer.current_gain_reduction()
    );
}

#[test]
fn test_true_peak_inter_sample_detection() {
    let mut maximizer = TruePeakMaximizerNode::default();
    maximizer.ceiling = -1.0;

    // Synthesize inter-sample peak: Nyquist alternating +/-0.99
    // In continuous reconstructed domain, this peaks at > +2 dBTP
    let mut buffer: Vec<f32> = (0..FRAMES * 2)
        .map(|i| if i % 2 == 0 { 0.99 } else { -0.99 })
        .collect();

    maximizer.process_in_place(&mut buffer, 1, FRAMES * 2, SAMPLE_RATE);

    let latency = maximizer.latency_samples() as usize;
    let steady_state = &buffer[latency + 256..];
    let max_peak = steady_state.iter().map(|x| x.abs()).fold(0.0f32, f32::max);

    assert!(
        max_peak <= db_to_linear(-1.0) + 0.02,
        "Inter-sample peaks must be clamped below ceiling: max {max_peak}"
    );
}

#[test]
fn test_true_peak_stereo_and_reset() {
    let mut maximizer = TruePeakMaximizerNode::default();
    let mut stereo_buf = vec![0.8f32; FRAMES * 2];

    maximizer.process_in_place(&mut stereo_buf, 2, FRAMES, SAMPLE_RATE);

    for (i, &s) in stereo_buf.iter().enumerate() {
        assert!(s.is_finite(), "Output sample {i} must be finite, got {s}");
    }

    maximizer.reset();
    assert_eq!(maximizer.current_gain_reduction(), 1.0);
}
