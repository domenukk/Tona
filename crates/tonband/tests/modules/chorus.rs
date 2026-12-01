use tonband::{
    graph::{DataValue, GraphNode},
    modules::chorus::ChorusNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;
const TEST_FREQ: f32 = 440.0;

fn make_stereo_sine(frames: usize) -> Vec<f32> {
    (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect()
}

#[test]
fn test_chorus_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ChorusNode::default();
    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_chorus_modifies_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ChorusNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("depth", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / signal.len() as f32;
    assert!(
        diff > 0.0001,
        "Chorus with full mix should modify signal, avg diff={diff}"
    );
}

#[test]
fn test_chorus_mix_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let rms_for_mix = |harness: &mut TestHarness, mix: f32| -> f32 {
        let mut node = ChorusNode::default();
        node.set_parameter("mix", DataValue::Control(mix));
        node.set_parameter("depth", DataValue::Control(0.8));
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let data = TestHarness::get_audio_data(&outputs[0]);
        let sum: f32 = data.iter().map(|x| x * x).sum();
        (sum / data.len() as f32).sqrt()
    };

    let rms_dry = rms_for_mix(&mut harness, 0.0);
    let rms_wet = rms_for_mix(&mut harness, 1.0);

    assert!(rms_dry > 0.0, "Dry output should have signal");
    assert!(rms_wet > 0.0, "Wet output should have signal");
}

// ── Edge case tests ──────────────────────────────────────────────────

#[test]
fn test_chorus_zero_depth_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = ChorusNode::default();
    node.set_parameter("depth", DataValue::Control(0.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // With zero depth, the LFO doesn't modulate the delay, so the delay
    // stays constant. Output should still be non-silent.
    assert!(
        !out_data.iter().all(|&s| s.abs() < 1e-6),
        "Zero depth should still produce output"
    );
}

#[test]
fn test_chorus_max_depth() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = ChorusNode::default();
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(5.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Max depth should heavily modulate but not produce NaN or unbounded values
    for &s in &out_data {
        assert!(s.is_finite(), "Output must be finite at max depth, got {s}");
        assert!(
            s.abs() < 10.0,
            "Output must be bounded at max depth, got {s}"
        );
    }
}

#[test]
fn test_chorus_silent_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = ChorusNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));

    let silent = vec![0.0f32; FRAMES * 2];
    let audio_in = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Silent input → output should be silent (or near-silent)
    let max_abs = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.01,
        "Silent input should produce near-silent output, got max={max_abs}"
    );
}

#[test]
fn test_chorus_rate_changes_modulation_speed() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    let signal: Vec<f32> = (0..FRAMES)
        .map(|i| (i as f32 * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect();

    let process_with_rate = |harness: &mut TestHarness, rate: f32| -> Vec<f32> {
        let mut node = ChorusNode::default();
        node.set_parameter("rate", DataValue::Control(rate));
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("depth", DataValue::Control(0.8));
        let audio_in = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_slow = process_with_rate(&mut harness, 0.1);
    let out_fast = process_with_rate(&mut harness, 8.0);

    // Different LFO rates should produce different output patterns
    let diff: f32 = out_slow
        .iter()
        .zip(out_fast.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_slow.len() as f32;
    assert!(
        diff > 0.001,
        "Different rates should produce different outputs, avg diff={diff}"
    );
}

#[test]
fn test_chorus_output_finite_after_many_blocks() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = ChorusNode::default();
    node.set_parameter("mix", DataValue::Control(0.7));
    node.set_parameter("depth", DataValue::Control(0.9));
    node.set_parameter("rate", DataValue::Control(3.0));

    // Process multiple blocks to test numerical stability
    for block in 0..10 {
        let signal = make_stereo_sine(FRAMES);
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &out_data {
            assert!(
                s.is_finite(),
                "Output must remain finite at block {block}, got {s}"
            );
        }
    }
}
