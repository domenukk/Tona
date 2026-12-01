#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::comb::CombNode;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

#[test]
fn test_comb_dry_mix_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let input_data: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.1).sin()).collect();

    let mut node = CombNode::default();

    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&input_data, 1),
            harness.create_control(440.0), // freq
            harness.create_control(0.0),   // feedback
            harness.create_control(1.0),   // depth
            harness.create_control(0.0),   // mix = 0 (dry)
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for (i, (&out, &inp)) in out_data.iter().zip(input_data.iter()).enumerate() {
        assert!(
            (out - inp).abs() < 1e-5,
            "Comb dry passthrough failed at sample {i}: got {out}, expected {inp}"
        );
    }
}

#[test]
fn test_comb_feedforward_notch() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Target comb frequency = 1000 Hz. Delay D = round(44100 / 1000) = 44 samples.
    // The exact notch frequency is 44100 / 44 = 1002.27 Hz.
    let notch_freq = SAMPLE_RATE / 44.0;
    let input_notch: Vec<f32> = (0..FRAMES)
        .map(|i| (2.0 * core::f32::consts::PI * notch_freq * (i as f32) / SAMPLE_RATE).sin())
        .collect();

    // With feedback = 0.0, depth = 1.0, mix = 1.0: y[n] = x[n] - x[n-D].
    // Since input has period D samples, x[n] == x[n-D], so y[n] -> 0 (notch null).
    let mut node = CombNode::default();
    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&input_notch, 1),
            harness.create_control(1000.0),
            harness.create_control(0.0),
            harness.create_control(1.0),
            harness.create_control(1.0),
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    // Skip initial transient of D samples
    let steady_state = &out_data[100..FRAMES - 100];
    let max_notch_amp = steady_state.iter().map(|x| x.abs()).fold(0.0f32, f32::max);

    assert!(
        max_notch_amp < 0.05,
        "Comb filter at notch frequency should attenuate signal to near zero, got max amp {max_notch_amp}"
    );
}

#[test]
fn test_comb_feedback_impulse_decay() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Comb frequency = 441 Hz -> delay D = 100 samples.
    // Unit impulse at sample 0.
    let mut input_impulse = vec![0.0f32; 1000];
    input_impulse[0] = 1.0;

    let mut node = CombNode::default();
    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&input_impulse, 1),
            harness.create_control(441.0), // D = 100 samples
            harness.create_control(0.5),   // feedback = 0.5
            harness.create_control(0.0),   // depth = 0 (pure recursive comb)
            harness.create_control(1.0),   // mix = 1.0
        ],
        1000,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Initial impulse at t=0
    assert!((out_data[0] - 1.0).abs() < 1e-4);
    // First reflection at t=100 with amplitude feedback^1 = 0.5
    assert!(
        (out_data[100] - 0.5).abs() < 1e-4,
        "First reflection at sample 100 should be 0.5, got {}",
        out_data[100]
    );
    // Second reflection at t=200 with amplitude feedback^2 = 0.25
    assert!(
        (out_data[200] - 0.25).abs() < 1e-4,
        "Second reflection at sample 200 should be 0.25, got {}",
        out_data[200]
    );
    // Third reflection at t=300 with amplitude feedback^3 = 0.125
    assert!(
        (out_data[300] - 0.125).abs() < 1e-4,
        "Third reflection at sample 300 should be 0.125, got {}",
        out_data[300]
    );
}

#[test]
fn test_comb_stereo_stability() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = CombNode::default();
    let stereo_in: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();

    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&stereo_in, 2),
            harness.create_control(800.0),
            harness.create_control(0.95), // high feedback
            harness.create_control(0.8),
            harness.create_control(1.0),
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), FRAMES * 2);
    for (i, &s) in out_data.iter().enumerate() {
        assert!(s.is_finite(), "Output at {i} must be finite, got {s}");
    }
}
