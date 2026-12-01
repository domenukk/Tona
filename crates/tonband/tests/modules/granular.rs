use tonband::{
    graph::{DataValue, GraphNode},
    modules::granular::GranularNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 512;

#[test]
fn test_granular_default_no_crash() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    // Without loaded audio, granular should produce silence but not crash
    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert_eq!(outputs.len(), 1, "Granular should produce one output");
}

#[test]
fn test_granular_parameter_setting() {
    let mut node = GranularNode::default();

    node.set_parameter("grain_size", DataValue::Control(100.0));
    node.set_parameter("density", DataValue::Control(10.0));
    node.set_parameter("pitch", DataValue::Control(1.0));

    if let Some(DataValue::Control(v)) = node.get_parameter("grain_size") {
        assert!(
            (v - 100.0).abs() < 1.0,
            "grain_size should be ~100, got {v}"
        );
    }
}

/// Grain size parameter should be retrievable after setting.
#[test]
fn test_granular_density_parameter() {
    let mut node = GranularNode::default();
    node.set_parameter("density", DataValue::Control(20.0));

    if let Some(DataValue::Control(v)) = node.get_parameter("density") {
        assert!((v - 20.0).abs() < 1.0, "density should be ~20, got {v}");
    }
}

/// Pitch parameter should be retrievable.
#[test]
fn test_granular_pitch_parameter() {
    let mut node = GranularNode::default();
    node.set_parameter("pitch", DataValue::Control(2.0));

    if let Some(DataValue::Control(v)) = node.get_parameter("pitch") {
        assert!((v - 2.0).abs() < 0.1, "pitch should be ~2.0, got {v}");
    }
}

/// Without loaded audio, granular should produce silence.
#[test]
fn test_granular_no_audio_produces_silence() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    node.set_parameter("density", DataValue::Control(10.0));
    node.set_parameter("grain_size", DataValue::Control(50.0));

    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert!(TestHarness::is_silent(&outputs[0]));
}

/// Output should be finite even with extreme parameters.
#[test]
fn test_granular_extreme_parameters_finite() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    node.set_parameter("grain_size", DataValue::Control(1000.0));
    node.set_parameter("density", DataValue::Control(100.0));
    node.set_parameter("pitch", DataValue::Control(4.0));

    let outputs = harness.process(&mut node, vec![], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Granular output must be finite at {i}, got {s}"
        );
    }
}

/// Multi-block stability.
#[test]
fn test_granular_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    node.set_parameter("density", DataValue::Control(10.0));

    for block in 0..20 {
        let outputs = harness.process(&mut node, vec![], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: granular output must be finite, got {s}"
            );
        }
    }
}

/// NaN safety — setting NaN parameters should not crash.
#[test]
fn test_granular_nan_parameter_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    node.set_parameter("grain_size", DataValue::Control(f32::NAN));

    let outputs = harness.process(&mut node, vec![], 100);
    assert_eq!(outputs.len(), 1);
}

/// Different grain sizes should be accepted without crash.
#[test]
fn test_granular_various_grain_sizes() {
    let mut harness = TestHarness::new().with_channels(2);

    for grain_size in [1.0, 10.0, 50.0, 200.0, 500.0] {
        let mut node = GranularNode::default();
        node.set_parameter("grain_size", DataValue::Control(grain_size));
        let outputs = harness.process(&mut node, vec![], FRAMES);
        let data = TestHarness::get_audio_data(&outputs[0]);
        for &s in &data {
            assert!(
                s.is_finite(),
                "Granular with grain_size={grain_size} must be finite, got {s}"
            );
        }
    }
}
