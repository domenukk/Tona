use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::compressor::CompressorNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_compressor_parameters() {
    let mut node = CompressorNode::default();

    // Set parameter
    node.set_parameter("thresh", DataValue::Control(-15.0));
    node.set_parameter("ratio", DataValue::Control(3.0));
    node.set_parameter("attack", DataValue::Control(10.0));
    node.set_parameter("release", DataValue::Control(50.0));
    node.set_parameter("makeup", DataValue::Control(2.0));
    node.set_parameter("knee", DataValue::Control(1.0));
    node.set_parameter("auto_makeup", DataValue::Control(1.0));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("thresh") {
        assert_eq!(v, -15.0);
    } else {
        panic!("thresh parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("ratio") {
        assert_eq!(v, 3.0);
    } else {
        panic!("ratio parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("attack") {
        assert_eq!(v, 10.0);
    } else {
        panic!("attack parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("release") {
        assert_eq!(v, 50.0);
    } else {
        panic!("release parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("makeup") {
        assert_eq!(v, 2.0);
    } else {
        panic!("makeup parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("knee") {
        assert_eq!(v, 1.0);
    } else {
        panic!("knee parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("auto_makeup") {
        assert_eq!(v, 1.0);
    } else {
        panic!("auto_makeup parameter not found");
    }
}

#[test]
fn test_compressor_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = CompressorNode::default();

    node.set_parameter("thresh", DataValue::Control(-20.0));
    node.set_parameter("ratio", DataValue::Control(4.0));
    node.set_parameter("attack", DataValue::Control(0.1));
    node.set_parameter("release", DataValue::Control(0.1));
    node.set_parameter("knee", DataValue::Control(0.0));
    node.set_parameter("makeup", DataValue::Control(0.0));
    node.set_parameter("auto_makeup", DataValue::Control(0.0));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;
    let input_db = -10.0;
    let input_lin = 10.0f32.powf(input_db / 20.0);

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, input_lin), // in_signal
            DataValue::None,                                 // sidechain
            create_control_input(-20.0),                     // thresh
            create_control_input(4.0),                       // ratio
            create_control_input(0.1),                       // attack
            create_control_input(0.1),                       // release
            create_control_input(0.0),                       // makeup
            create_control_input(0.0),                       // knee
            create_control_input(0.0),                       // auto_makeup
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
fn test_compressor_mock_methods() {
    let mut node = CompressorNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_some());
}
