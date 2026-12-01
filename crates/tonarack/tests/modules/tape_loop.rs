use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::tape_loop::TapeLoopNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_tape_loop_parameters() {
    let mut node = TapeLoopNode::default();

    node.set_parameter("length", DataValue::Control(750.0));
    node.set_parameter("speed", DataValue::Control(1.5));
    node.set_parameter("pitch", DataValue::Control(2.0));
    node.set_parameter("mix", DataValue::Control(0.8));

    if let Some(DataValue::Control(v)) = node.get_parameter("length") {
        assert_eq!(v, 750.0);
    } else {
        panic!("length parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("speed") {
        assert_eq!(v, 1.5);
    } else {
        panic!("speed parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("pitch") {
        assert_eq!(v, 2.0);
    } else {
        panic!("pitch parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.8);
    } else {
        panic!("mix parameter not found");
    }
}

#[test]
fn test_tape_loop_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = TapeLoopNode::default();

    node.set_parameter("length", DataValue::Control(200.0));
    node.set_parameter("mix", DataValue::Control(0.5));

    node.activate(48000.0, 64);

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
fn test_tape_loop_mock_methods() {
    let mut node = TapeLoopNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
