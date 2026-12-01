#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::tape_loop::TapeLoopNode;

const SAMPLE_RATE: f32 = 48_000.0;
const FRAMES: usize = 9600;

#[test]
fn test_tape_loop_dry_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = TapeLoopNode::new();
    node.mix = 0.0; // fully dry

    let input_data: Vec<f32> = (0..1024).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();

    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&input_data, 1),
            harness.create_control(100.0), // length
            harness.create_control(1.0),   // speed
            harness.create_control(0.0),   // pitch
            harness.create_control(0.0),   // mix = 0
        ],
        1024,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for (i, (&out, &inp)) in out_data.iter().zip(input_data.iter()).enumerate() {
        // Output undergoes soft saturation tanh(1.1 * x)
        let expected = (inp * 1.1).tanh();
        assert!(
            (out - expected).abs() < 1e-4,
            "Dry tape loop output at frame {i} ({out}) should match saturated input ({expected})"
        );
    }
}

#[test]
fn test_tape_loop_echo_timing() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = TapeLoopNode::new();
    // Set loop length to 50 ms (2400 frames at 48 kHz)
    node.length = 50.0;
    node.speed = 1.0;
    node.pitch = 0.0;
    node.mix = 0.5;

    let mut impulse = vec![0.0f32; FRAMES];
    impulse[0] = 1.0;

    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&impulse, 1),
            harness.create_control(50.0),
            harness.create_control(1.0),
            harness.create_control(0.0),
            harness.create_control(0.5),
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Initial hit at frame 0
    assert!(out_data[0] > 0.4);

    // Delayed echo should appear around frame 2400 (50 ms * 48 samples/ms)
    let echo_window = &out_data[2380..2420];
    let peak_echo = echo_window.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
    assert!(
        peak_echo > 0.1,
        "Expected delayed echo pulse around frame 2400, got max {peak_echo}"
    );
}

#[test]
fn test_tape_loop_soft_saturation() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = TapeLoopNode::new();
    node.mix = 0.0;

    // Extremely loud input (+12 dB / 4.0 amp)
    let hot_input = vec![4.0f32; 512];

    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&hot_input, 1),
            harness.create_control(100.0),
            harness.create_control(1.0),
            harness.create_control(0.0),
            harness.create_control(0.0),
        ],
        512,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for (i, &s) in out_data.iter().enumerate() {
        // tanh(1.1 * 4.0) ~= 0.9997 <= 1.0
        assert!(
            s.abs() <= 1.0,
            "Saturated output at {i} must not exceed 1.0, got {s}"
        );
    }
}

#[test]
fn test_tape_loop_stereo_finite() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = TapeLoopNode::new();
    let stereo_in = vec![0.5f32; 1024 * 2];

    let outputs = harness.process(
        &mut node,
        vec![
            harness.create_audio(&stereo_in, 2),
            harness.create_control(200.0),
            harness.create_control(1.5),
            harness.create_control(3.0),
            harness.create_control(0.7),
        ],
        1024,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), 1024 * 2);
    for (i, &s) in out_data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Output sample at {i} must be finite, got {s}"
        );
    }
}
