use audio_engine::modules::flanger::FlangerNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_flanger_parameters() {
    let mut node = FlangerNode::default();

    // Set parameter
    node.set_parameter("rate", DataValue::Control(2.0));
    node.set_parameter("depth", DataValue::Control(0.8));
    node.set_parameter("feedback", DataValue::Control(0.7));
    node.set_parameter("mix", DataValue::Control(0.25));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("rate") {
        assert_eq!(v, 2.0);
    } else {
        panic!("rate parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("depth") {
        assert_eq!(v, 0.8);
    } else {
        panic!("depth parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("feedback") {
        assert_eq!(v, 0.7);
    } else {
        panic!("feedback parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.25);
    } else {
        panic!("mix parameter not found");
    }
}

#[test]
fn test_flanger_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = FlangerNode::default();

    node.set_parameter("rate", DataValue::Control(1.5));
    node.set_parameter("depth", DataValue::Control(0.6));
    node.set_parameter("feedback", DataValue::Control(0.5));
    node.set_parameter("mix", DataValue::Control(0.5));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;
    let input_lin = 0.5;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, input_lin), // input
            create_control_input(1.5),                       // rate
            create_control_input(0.6),                       // depth
            create_control_input(0.5),                       // feedback
            create_control_input(0.5),                       // mix
        ];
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
fn test_flanger_mock_methods() {
    let mut node = FlangerNode::default();

    node.activate(44100.0, 64);

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());

    node.reset();
    node.deactivate();
}
