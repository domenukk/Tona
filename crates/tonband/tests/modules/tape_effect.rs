use tonband::{
    graph::{DataValue, GraphNode},
    modules::tape_effect::TapeEffectNode,
};

use crate::harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 1024;

fn make_sine(frames: usize) -> Vec<f32> {
    (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
        .collect()
}

#[test]
fn test_tape_effect_instantiation() {
    let node = TapeEffectNode::new();
    assert_eq!(node.definition().name, "Tape Vibe");
}

#[test]
fn test_tape_effect_process() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TapeEffectNode::new();

    let signal = make_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    assert_ne!(outputs.len(), 0);
}

#[test]
fn test_tape_effect_parameters() {
    let mut node = TapeEffectNode::new();

    node.set_parameter("drive", DataValue::Control(2.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("drive") {
        assert_eq!(v, 2.0);
    } else {
        panic!("Failed to get drive parameter");
    }
}

/// Higher drive should saturate the signal more.
#[test]
fn test_tape_effect_drive_affects_saturation() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_sine(FRAMES);

    let process_with_drive = |harness: &mut TestHarness, drive: f32| -> Vec<f32> {
        let mut node = TapeEffectNode::new();
        node.set_parameter("drive", DataValue::Control(drive));
        node.set_parameter("mix", DataValue::Control(1.0));
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_low_drive = process_with_drive(&mut harness, 1.0);
    let out_high_drive = process_with_drive(&mut harness, 8.0);

    let diff: f32 = out_low_drive
        .iter()
        .zip(out_high_drive.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_low_drive.len() as f32;
    assert!(
        diff > 0.001,
        "Different drive values should produce different outputs, avg_diff={diff}"
    );
}

/// Wow rate should modulate the signal.
#[test]
fn test_tape_effect_wow_modulates_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_sine(FRAMES);

    let process_with_wow = |harness: &mut TestHarness, wow_depth: f32| -> Vec<f32> {
        let mut node = TapeEffectNode::new();
        node.set_parameter("wow_depth", DataValue::Control(wow_depth));
        node.set_parameter("mix", DataValue::Control(1.0));
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_no_wow = process_with_wow(&mut harness, 0.0);
    let out_deep_wow = process_with_wow(&mut harness, 0.15);

    let diff: f32 = out_no_wow
        .iter()
        .zip(out_deep_wow.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_no_wow.len() as f32;
    assert!(
        diff > 0.0001,
        "Wow depth should modulate the signal, avg_diff={diff}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_tape_effect_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TapeEffectNode::new();
    node.set_parameter("mix", DataValue::Control(1.0));

    let silent = vec![0.0f32; FRAMES * 2];
    let in_buf = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Tape hiss may add a small amount of noise, so allow some tolerance
    let max_abs = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.1,
        "Silent input should produce low output, max={max_abs}"
    );
}

/// Multi-block stability.
#[test]
fn test_tape_effect_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TapeEffectNode::new();
    node.set_parameter("drive", DataValue::Control(5.0));

    for block in 0..20 {
        let signal = make_sine(256);
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: tape output must be finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: tape output must be bounded, got {s}"
            );
        }
    }
}

/// NaN input should not crash.
#[test]
fn test_tape_effect_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TapeEffectNode::new();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Output should be finite and bounded with high drive.
#[test]
fn test_tape_effect_output_finite_high_drive() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TapeEffectNode::new();
    node.set_parameter("drive", DataValue::Control(10.0));

    let signal = make_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "High drive output must be finite at sample {i}, got {s}"
        );
    }
}
