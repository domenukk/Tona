use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::tape_effect::TapeEffectNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_tape_effect_parameters() {
    let mut node = TapeEffectNode::default();

    // Set parameter
    node.set_parameter("drive", DataValue::Control(2.0));
    node.set_parameter("wow_rate", DataValue::Control(2.0));
    node.set_parameter("wow_depth", DataValue::Control(0.05));
    node.set_parameter("flutter_rate", DataValue::Control(40.0));
    node.set_parameter("flutter_depth", DataValue::Control(0.02));
    node.set_parameter("mix", DataValue::Control(0.5));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("drive") {
        assert_eq!(v, 2.0);
    } else {
        panic!("drive parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("wow_rate") {
        assert_eq!(v, 2.0);
    } else {
        panic!("wow_rate parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("wow_depth") {
        assert_eq!(v, 0.05);
    } else {
        panic!("wow_depth parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("flutter_rate") {
        assert_eq!(v, 40.0);
    } else {
        panic!("flutter_rate parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("flutter_depth") {
        assert_eq!(v, 0.02);
    } else {
        panic!("flutter_depth parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.5);
    } else {
        panic!("mix parameter not found");
    }
}

#[test]
fn test_tape_effect_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = TapeEffectNode::default();

    node.set_parameter("drive", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(0.5));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![create_audio_input(frames, channels, 0.5)];
        let batch = DataBatch::new(inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, channels);
        assert_eq!(out_buf.len(), frames * channels);
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_tape_effect_mock_methods() {
    let mut node = TapeEffectNode::default();

    assert_eq!(node.latency_samples(), 258);
    node.set_parameter("oversample", DataValue::Control(0.0));
    assert_eq!(node.latency_samples(), 256);
    node.set_parameter("mix", DataValue::Control(0.0));
    assert_eq!(node.latency_samples(), 256);
    node.handle_message(tonarack::audio::graph::GraphMessage::SetBypass(true));
    assert_eq!(node.latency_samples(), 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
