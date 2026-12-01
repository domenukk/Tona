use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::spectral::SpectralNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_spectral_parameters() {
    let mut node = SpectralNode::default();

    node.set_parameter("mix", DataValue::Control(0.75));
    node.set_parameter("freeze", DataValue::Control(1.0));
    node.set_parameter("blur", DataValue::Control(0.5));
    node.set_parameter("gate_threshold", DataValue::Control(0.2));
    node.set_parameter("delay_mix", DataValue::Control(0.3));
    node.set_parameter("delay_feedback", DataValue::Control(0.4));

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.75);
    } else {
        panic!("mix parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("freeze") {
        assert_eq!(v, 1.0);
    } else {
        panic!("freeze parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("blur") {
        assert_eq!(v, 0.5);
    } else {
        panic!("blur parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("gate_threshold") {
        assert_eq!(v, 0.2);
    } else {
        panic!("gate_threshold parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("delay_mix") {
        assert_eq!(v, 0.3);
    } else {
        panic!("delay_mix parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("delay_feedback") {
        assert_eq!(v, 0.4);
    } else {
        panic!("delay_feedback parameter not found");
    }
}

#[test]
fn test_spectral_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SpectralNode::default();

    node.set_parameter("mix", DataValue::Control(0.5));
    node.set_parameter("freeze", DataValue::Control(0.0));
    node.set_parameter("blur", DataValue::Control(0.1));
    node.set_parameter("gate_threshold", DataValue::Control(0.0));
    node.set_parameter("delay_mix", DataValue::Control(0.2));
    node.set_parameter("delay_feedback", DataValue::Control(0.1));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5), // in
            create_control_input(0.5),                 // mix
            create_control_input(0.0),                 // freeze
            create_control_input(0.1),                 // blur
            create_control_input(0.0),                 // gate_threshold
            create_control_input(0.2),                 // delay_mix
            create_control_input(0.1),                 // delay_feedback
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

const EXPECTED_SPECTRAL_LATENCY_SAMPLES: u32 = 768;

#[test]
fn test_spectral_mock_methods() {
    let mut node = SpectralNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, EXPECTED_SPECTRAL_LATENCY_SAMPLES);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
