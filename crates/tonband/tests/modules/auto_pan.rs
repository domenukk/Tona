use tonband::{
    graph::{DataValue, GraphNode},
    modules::auto_pan::AutoPanNode,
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

/// Auto-pan should produce non-silent output when fed audio.
#[test]
fn test_auto_pan_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AutoPanNode::default();

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Auto-pan with full depth should create L/R gain differences.
#[test]
fn test_auto_pan_creates_stereo_movement() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AutoPanNode::default();
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(2.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // With auto-pan, L and R should differ from the identical input L/R
    let mut lr_diff_sum = 0.0f32;
    let mut count = 0;
    for i in (0..out_data.len()).step_by(2) {
        if i + 1 < out_data.len() && out_data[i].abs() > 0.01 {
            lr_diff_sum += (out_data[i] - out_data[i + 1]).abs();
            count += 1;
        }
    }
    let avg_lr_diff = if count > 0 {
        lr_diff_sum / count as f32
    } else {
        0.0
    };

    assert!(
        avg_lr_diff > 0.001,
        "Auto-pan should create L/R differences, avg diff={avg_lr_diff}"
    );
}

/// Rate parameter should change the panning speed.
#[test]
fn test_auto_pan_rate_changes_panning_speed() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_rate = |harness: &mut TestHarness, rate: f32| -> Vec<f32> {
        let mut node = AutoPanNode::default();
        node.set_parameter("rate", DataValue::Control(rate));
        node.set_parameter("depth", DataValue::Control(1.0));
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_slow = process_with_rate(&mut harness, 0.1);
    let out_fast = process_with_rate(&mut harness, 8.0);

    let diff: f32 = out_slow
        .iter()
        .zip(out_fast.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_slow.len() as f32;
    assert!(
        diff > 0.001,
        "Different rates should produce different panning patterns, avg diff={diff}"
    );
}

/// Depth=0 should apply identical gain to L and R (no panning movement).
#[test]
fn test_auto_pan_zero_depth_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AutoPanNode::default();
    node.set_parameter("depth", DataValue::Control(0.0));
    node.set_parameter("rate", DataValue::Control(2.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // With zero depth, pan=0, angle=PI/4, gain_l ≈ gain_r ≈ 0.707
    // Verify L and R channels get the same gain ratio
    let mut max_gain_diff = 0.0f32;
    for i in (0..out_data.len()).step_by(2) {
        if i + 1 < out_data.len() && signal[i].abs() > 0.01 && signal[i + 1].abs() > 0.01 {
            let gain_l = out_data[i] / signal[i];
            let gain_r = out_data[i + 1] / signal[i + 1];
            max_gain_diff = max_gain_diff.max((gain_l - gain_r).abs());
        }
    }
    assert!(
        max_gain_diff < 0.05,
        "Depth=0 should apply equal gain to L and R, max gain diff={max_gain_diff}"
    );
}

/// Mono input should pass through unchanged (auto-pan requires stereo).
#[test]
fn test_auto_pan_mono_passthrough() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = AutoPanNode::default();
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(5.0));

    let mono_signal: Vec<f32> = (0..FRAMES)
        .map(|i| (i as f32 * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect();

    let audio_in = harness.create_audio(&mono_signal, 1);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Mono signals should pass through unchanged
    let max_diff: f32 = mono_signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.01,
        "Mono input should pass through unchanged, max diff={max_diff}"
    );
}

/// Silent input should produce silent output.
#[test]
fn test_auto_pan_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AutoPanNode::default();

    let silent = vec![0.0f32; FRAMES * 2];
    let audio_in = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.001,
        "Silent input should produce silent output, got max={max_abs}"
    );
}

/// Zero frames should not panic.
#[test]
fn test_auto_pan_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AutoPanNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}

/// Output should remain finite after processing many blocks.
#[test]
fn test_auto_pan_numerical_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AutoPanNode::default();
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(8.0));

    for block in 0..20 {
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
