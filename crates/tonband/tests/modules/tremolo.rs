use tonband::{
    graph::{DataValue, GraphNode},
    modules::tremolo::TremoloNode,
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

/// Tremolo should produce non-silent output when fed audio.
#[test]
fn test_tremolo_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TremoloNode::default();

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Tremolo with full depth should modulate the signal amplitude.
#[test]
fn test_tremolo_modulates_amplitude() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TremoloNode::default();
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(4.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Signal should be modified by the LFO modulation
    let diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / signal.len() as f32;
    assert!(
        diff > 0.001,
        "Tremolo with full depth should modify signal, avg diff={diff}"
    );
}

/// Rate parameter should change the modulation speed.
#[test]
fn test_tremolo_rate_changes_modulation() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_rate = |harness: &mut TestHarness, rate: f32| -> Vec<f32> {
        let mut node = TremoloNode::default();
        node.set_parameter("rate", DataValue::Control(rate));
        node.set_parameter("depth", DataValue::Control(1.0));
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_slow = process_with_rate(&mut harness, 0.5);
    let out_fast = process_with_rate(&mut harness, 15.0);

    let diff: f32 = out_slow
        .iter()
        .zip(out_fast.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_slow.len() as f32;
    assert!(
        diff > 0.001,
        "Different rates should produce different modulation patterns, avg diff={diff}"
    );
}

/// Depth=0 should act as near-passthrough (no amplitude modulation).
#[test]
fn test_tremolo_zero_depth_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TremoloNode::default();
    node.set_parameter("depth", DataValue::Control(0.0));
    node.set_parameter("rate", DataValue::Control(4.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.01,
        "Depth=0 should not modulate signal, max diff={max_diff}"
    );
}

/// Tremolo should reduce peak amplitude (it modulates gain between [1-depth, 1]).
#[test]
fn test_tremolo_reduces_peak_amplitude() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TremoloNode::default();
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(4.0));

    // Use a constant amplitude signal for clear measurement
    let const_signal = vec![0.8f32; FRAMES * 2];
    let audio_in = harness.create_audio(&const_signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // At full depth, the LFO will reduce some samples' amplitude
    let min_val = out_data.iter().copied().fold(f32::MAX, f32::min);
    assert!(
        min_val < 0.8,
        "Tremolo at full depth should reduce amplitude at some points, min_val={min_val}"
    );
}

/// Silent input should produce silent output.
#[test]
fn test_tremolo_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TremoloNode::default();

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
fn test_tremolo_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TremoloNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}

/// Output should remain finite after processing many blocks.
#[test]
fn test_tremolo_numerical_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TremoloNode::default();
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(10.0));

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
