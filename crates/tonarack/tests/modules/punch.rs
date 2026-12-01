use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::punch::PunchNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_punch_parameters() {
    let mut node = PunchNode::default();

    // Set parameter
    node.set_parameter("cutoff", DataValue::Control(1500.0));
    node.set_parameter("res", DataValue::Control(1.5));
    node.set_parameter("drive", DataValue::Control(2.0));
    node.set_parameter("out_gain", DataValue::Control(0.8));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("cutoff") {
        assert_eq!(v, 1500.0);
    } else {
        panic!("cutoff parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("res") {
        assert_eq!(v, 1.5);
    } else {
        panic!("res parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("drive") {
        assert_eq!(v, 2.0);
    } else {
        panic!("drive parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("out_gain") {
        assert_eq!(v, 0.8);
    } else {
        panic!("out_gain parameter not found");
    }
}

#[test]
fn test_punch_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = PunchNode::default();

    node.set_parameter("cutoff", DataValue::Control(1000.0));
    node.set_parameter("res", DataValue::Control(0.707));
    node.set_parameter("drive", DataValue::Control(1.0));
    node.set_parameter("out_gain", DataValue::Control(1.0));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5), // in
            create_control_input(1000.0),              // cutoff
            create_control_input(0.707),               // res
            create_control_input(1.0),                 // drive
            create_control_input(1.0),                 // out_gain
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
fn test_punch_mock_methods() {
    let mut node = PunchNode::default();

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
