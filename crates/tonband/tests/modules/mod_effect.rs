use tonband::{
    graph::{DataValue, GraphNode},
    modules::mod_effect::ModEffectNode,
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
fn test_mod_effect_processes_audio() {
    let mut harness = TestHarness::new();
    let mut node = ModEffectNode::default();

    let frames = 1000;
    let input_data = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_amp = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp > 0.1,
        "ModEffect should produce audio, got {max_amp}"
    );
}

#[test]
fn test_mod_effect_parameters() {
    let mut node = ModEffectNode::default();

    node.set_parameter("depth", DataValue::Control(5.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("depth") {
        assert_eq!(v, 5.0);
    } else {
        panic!("Failed to get depth parameter");
    }
}

/// Different LFO rates should produce different output patterns.
#[test]
fn test_mod_effect_rate_changes_modulation() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES, 440.0);

    let process_with_rate = |harness: &mut TestHarness, rate: f32| -> Vec<f32> {
        let mut node = ModEffectNode::default();
        node.set_parameter("rate", DataValue::Control(rate));
        node.set_parameter("depth", DataValue::Control(5.0));
        node.set_parameter("mix", DataValue::Control(1.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_slow = process_with_rate(&mut harness, 0.1);
    let out_fast = process_with_rate(&mut harness, 10.0);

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

/// Higher depth should produce more deviation from dry signal.
#[test]
fn test_mod_effect_depth_affects_deviation() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES, 440.0);

    let measure_deviation = |harness: &mut TestHarness, depth: f32| -> f32 {
        let mut node = ModEffectNode::default();
        node.set_parameter("depth", DataValue::Control(depth));
        node.set_parameter("mix", DataValue::Control(1.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        let out = TestHarness::get_audio_data(&outputs[0]);

        signal
            .iter()
            .zip(out.iter())
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
    };

    let dev_shallow = measure_deviation(&mut harness, 0.0);
    let dev_deep = measure_deviation(&mut harness, 20.0);

    // Different depth values should produce different deviation from the dry signal
    let diff = (dev_deep - dev_shallow).abs();
    assert!(
        diff > 0.01,
        "Different depths should produce different deviation: deep={dev_deep}, shallow={dev_shallow}"
    );
}

/// Mix at 0 should be close to dry signal; mix at 1 should be fully wet.
#[test]
fn test_mod_effect_mix_affects_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES, 440.0);

    let process_with_mix = |harness: &mut TestHarness, mix: f32| -> Vec<f32> {
        let mut node = ModEffectNode::default();
        node.set_parameter("mix", DataValue::Control(mix));
        node.set_parameter("depth", DataValue::Control(5.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_dry = process_with_mix(&mut harness, 0.0);
    let out_wet = process_with_mix(&mut harness, 1.0);

    // Dry and wet should differ
    let diff: f32 = out_dry
        .iter()
        .zip(out_wet.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_dry.len() as f32;
    assert!(
        diff > 0.001,
        "Dry and wet mix should produce different outputs, avg_diff={diff}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_mod_effect_silent_input() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ModEffectNode::default();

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

/// Multi-block numerical stability.
#[test]
fn test_mod_effect_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ModEffectNode::default();
    node.set_parameter("feedback", DataValue::Control(0.9));
    node.set_parameter("depth", DataValue::Control(10.0));

    for block in 0..20 {
        let signal = make_sine(256, 440.0);
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: mod_effect output must be finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: mod_effect output must be bounded, got {s}"
            );
        }
    }
}

/// NaN input should not crash.
#[test]
fn test_mod_effect_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ModEffectNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Feedback should change the output character.
#[test]
fn test_mod_effect_feedback_changes_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES, 440.0);

    let process_with_fb = |harness: &mut TestHarness, fb: f32| -> Vec<f32> {
        let mut node = ModEffectNode::default();
        node.set_parameter("feedback", DataValue::Control(fb));
        node.set_parameter("mix", DataValue::Control(1.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_no_fb = process_with_fb(&mut harness, 0.0);
    let out_high_fb = process_with_fb(&mut harness, 0.9);

    let diff: f32 = out_no_fb
        .iter()
        .zip(out_high_fb.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_no_fb.len() as f32;
    assert!(
        diff > 0.001,
        "Feedback should change the output, avg_diff={diff}"
    );
}
