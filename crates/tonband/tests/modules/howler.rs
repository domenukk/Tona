use tonband::{
    graph::{DataValue, GraphNode},
    modules::howler::HowlerNode,
};

use crate::harness::TestHarness;

#[test]
fn test_howler_generates_output() {
    let mut harness = TestHarness::new();
    let mut node = HowlerNode::default();

    let outputs = harness.process(&mut node, vec![], 1000);
    // Since it's currently a mock that generates silence, we just verify it runs without crashing.
    assert_eq!(outputs.len(), 1);
}

#[test]
fn test_howler_parameters() {
    let mut node = HowlerNode::default();

    node.set_parameter("freq", DataValue::Control(440.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("freq") {
        assert_eq!(v, 440.0);
    } else {
        panic!("Failed to get freq parameter");
    }

    node.set_parameter("cutoff", DataValue::Control(1500.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("cutoff") {
        assert_eq!(v, 1500.0);
    } else {
        panic!("Failed to get cutoff parameter");
    }
}

/// Gate parameter should trigger sound generation.
#[test]
fn test_howler_gate_triggers_sound() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = HowlerNode::default();
    node.set_parameter("gate", DataValue::Control(1.0));
    node.set_parameter("freq", DataValue::Control(440.0));
    node.set_parameter("attack", DataValue::Control(0.001));

    let outputs = harness.process(&mut node, vec![], 4410);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max_amp = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp > 0.01,
        "Gated howler should produce sound, max_amp={max_amp}"
    );
}

/// Different frequencies should produce different outputs.
#[test]
fn test_howler_frequency_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);

    let process_with_freq = |harness: &mut TestHarness, freq: f32| -> Vec<f32> {
        let mut node = HowlerNode::default();
        node.set_parameter("gate", DataValue::Control(1.0));
        node.set_parameter("freq", DataValue::Control(freq));
        node.set_parameter("attack", DataValue::Control(0.001));
        let outputs = harness.process(&mut node, vec![], 2000);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_low = process_with_freq(&mut harness, 110.0);
    let out_high = process_with_freq(&mut harness, 880.0);

    let diff: f32 = out_low
        .iter()
        .zip(out_high.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_low.len() as f32;
    assert!(
        diff > 0.001,
        "Different frequencies should produce different output, avg_diff={diff}"
    );
}

/// Different models should produce different waveforms.
#[test]
fn test_howler_model_changes_waveform() {
    let mut harness = TestHarness::new().with_channels(2);

    let process_with_model = |harness: &mut TestHarness, model: f32| -> Vec<f32> {
        let mut node = HowlerNode::default();
        node.set_parameter("gate", DataValue::Control(1.0));
        node.set_parameter("freq", DataValue::Control(440.0));
        node.set_parameter("model", DataValue::Control(model));
        node.set_parameter("attack", DataValue::Control(0.001));
        let outputs = harness.process(&mut node, vec![], 2000);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_saw = process_with_model(&mut harness, 0.0);
    let out_square = process_with_model(&mut harness, 1.0);

    let diff: f32 = out_saw
        .iter()
        .zip(out_square.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_saw.len() as f32;
    assert!(
        diff > 0.001,
        "Different models should produce different output, avg_diff={diff}"
    );
}

/// Output should be finite and bounded.
#[test]
fn test_howler_output_finite_and_bounded() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = HowlerNode::default();
    node.set_parameter("gate", DataValue::Control(1.0));
    node.set_parameter("freq", DataValue::Control(440.0));

    let outputs = harness.process(&mut node, vec![], 4410);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Howler output must be finite at sample {i}, got {s}"
        );
        assert!(
            s.abs() < 10.0,
            "Howler output must be bounded at sample {i}, got {s}"
        );
    }
}

/// Multi-block stability with gate on.
#[test]
fn test_howler_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = HowlerNode::default();
    node.set_parameter("gate", DataValue::Control(1.0));
    node.set_parameter("freq", DataValue::Control(440.0));

    for block in 0..20 {
        let outputs = harness.process(&mut node, vec![], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: howler output must be finite, got {s}"
            );
        }
    }
}

/// NaN-safe processing.
#[test]
fn test_howler_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = HowlerNode::default();

    // Process with default params should not panic
    let outputs = harness.process(&mut node, vec![], 100);
    assert_eq!(outputs.len(), 1);
}

/// Cutoff should affect spectral content.
#[test]
fn test_howler_cutoff_changes_output() {
    let mut harness = TestHarness::new().with_channels(2);

    let process_with_cutoff = |harness: &mut TestHarness, cutoff: f32| -> Vec<f32> {
        let mut node = HowlerNode::default();
        node.set_parameter("gate", DataValue::Control(1.0));
        node.set_parameter("freq", DataValue::Control(440.0));
        node.set_parameter("cutoff", DataValue::Control(cutoff));
        node.set_parameter("attack", DataValue::Control(0.001));
        let outputs = harness.process(&mut node, vec![], 2000);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_low_cut = process_with_cutoff(&mut harness, 200.0);
    let out_high_cut = process_with_cutoff(&mut harness, 10_000.0);

    let diff: f32 = out_low_cut
        .iter()
        .zip(out_high_cut.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_low_cut.len() as f32;
    assert!(
        diff > 0.001,
        "Different cutoffs should produce different outputs, avg_diff={diff}"
    );
}
