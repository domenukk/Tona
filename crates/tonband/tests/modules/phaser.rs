use tonband::{
    graph::{DataValue, GraphNode},
    modules::phaser::PhaserNode,
};

use crate::harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 1024;

fn make_sine(frames: usize, freq: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| (i as f32 * std::f32::consts::TAU * freq / SAMPLE_RATE).sin() * 0.5)
        .collect()
}

#[test]
fn test_phaser_processes_audio() {
    let mut harness = TestHarness::new();
    let mut node = PhaserNode::default();

    let frames = 1000;
    let input_data = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Phaser should not silence the audio
    let max_amp = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_amp > 0.1, "Phaser should produce audio, got {max_amp}");
}

#[test]
fn test_phaser_parameters() {
    let mut node = PhaserNode::default();

    node.set_parameter("rate", DataValue::Control(2.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("rate") {
        assert_eq!(v, 2.0);
    } else {
        panic!("Failed to get rate parameter");
    }
}

/// Different LFO rates should produce different output patterns.
#[test]
fn test_phaser_rate_changes_modulation() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES, 440.0);

    let process_with_rate = |harness: &mut TestHarness, rate: f32| -> Vec<f32> {
        let mut node = PhaserNode::default();
        node.set_parameter("rate", DataValue::Control(rate));
        node.set_parameter("depth", DataValue::Control(1.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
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
        "Different rates should produce different outputs, avg_diff={diff}"
    );
}

/// Higher depth should produce more pronounced modulation.
#[test]
fn test_phaser_depth_affects_modulation() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES, 200.0);

    let process_with_depth = |harness: &mut TestHarness, depth: f32| -> Vec<f32> {
        let mut node = PhaserNode::default();
        node.set_parameter("depth", DataValue::Control(depth));
        node.set_parameter("rate", DataValue::Control(2.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_shallow = process_with_depth(&mut harness, 0.0);
    let out_deep = process_with_depth(&mut harness, 1.0);

    // Deeper modulation should differ more from the input
    let diff_shallow: f32 = signal
        .iter()
        .zip(out_shallow.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>();
    let diff_deep: f32 = signal
        .iter()
        .zip(out_deep.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>();

    assert!(
        diff_deep >= diff_shallow,
        "Deeper depth should produce more deviation: deep_diff={diff_deep}, shallow_diff={diff_shallow}"
    );
}

/// Higher feedback should increase resonance (more pronounced notches).
#[test]
fn test_phaser_feedback_increases_resonance() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES, 440.0);

    let process_with_feedback = |harness: &mut TestHarness, fb: f32| -> Vec<f32> {
        let mut node = PhaserNode::default();
        node.set_parameter("feedback", DataValue::Control(fb));
        node.set_parameter("depth", DataValue::Control(0.5));
        node.set_parameter("rate", DataValue::Control(1.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_no_fb = process_with_feedback(&mut harness, 0.0);
    let out_high_fb = process_with_feedback(&mut harness, 0.9);

    let diff: f32 = out_no_fb
        .iter()
        .zip(out_high_fb.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_no_fb.len() as f32;
    assert!(
        diff > 0.001,
        "Different feedback should produce different outputs, avg_diff={diff}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_phaser_silent_input() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = PhaserNode::default();

    let silent = vec![0.0f32; 512];
    let in_buf = harness.create_audio(&silent, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 512);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.01,
        "Silent input should produce near-silent output, max={max_abs}"
    );
}

/// Multi-block stability.
#[test]
fn test_phaser_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = PhaserNode::default();
    node.set_parameter("feedback", DataValue::Control(0.9));
    node.set_parameter("depth", DataValue::Control(1.0));

    for block in 0..20 {
        let signal = make_sine(256, 440.0);
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: phaser output must be finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: phaser output must be bounded, got {s}"
            );
        }
    }
}

/// NaN input should not crash.
#[test]
fn test_phaser_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PhaserNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}
