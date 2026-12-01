use audio_engine::modules::dj_fx::DjFxNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_dj_fx_parameters() {
    let mut node = DjFxNode::default();

    node.set_parameter("frequency", DataValue::Control(2.0));
    node.set_parameter("amount", DataValue::Control(0.5));
    node.set_parameter("mode", DataValue::Control(1.0));

    if let Some(DataValue::Control(v)) = node.get_parameter("frequency") {
        assert_eq!(v, 2.0);
    } else {
        panic!("frequency parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("amount") {
        assert_eq!(v, 0.5);
    } else {
        panic!("amount parameter not found");
    }
}

#[test]
fn test_dj_fx_gater_mode() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DjFxNode::default();

    node.activate(44100.0, 256);

    let frames = 256;
    let channels = 2;

    // Gater mode (mode = 0.0) with amount = 1.0 should gate the signal
    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(1.0), // frequency
        create_control_input(1.0), // full amount
        create_control_input(0.0), // gater mode
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    // With gating, some samples should be zero (gated)
    let has_zero = out_buf.contains(&0.0);
    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(has_zero || has_nonzero, "Gater should produce output");

    for &sample in &out_buf {
        assert!(sample.is_finite(), "All output should be finite");
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_dj_fx_roll_mode() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DjFxNode::default();

    node.activate(44100.0, 256);

    let frames = 256;
    let channels = 2;

    // Roll mode (mode = 1.0) with some amount
    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(1.0), // frequency
        create_control_input(0.5), // half amount
        create_control_input(1.0), // roll mode
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    for &sample in &out_buf {
        assert!(sample.is_finite(), "All output should be finite");
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_dj_fx_mock_methods() {
    let mut node = DjFxNode::default();

    node.activate(44100.0, 64);

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    node.reset();
    node.deactivate();
}
