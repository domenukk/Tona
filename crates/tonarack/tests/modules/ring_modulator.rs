use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::ring_modulator::RingModulatorNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_ring_modulator_parameters() {
    let mut node = RingModulatorNode::default();

    // Set parameter
    node.set_parameter("frequency", DataValue::Control(500.0));
    node.set_parameter("mix", DataValue::Control(0.75));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("frequency") {
        assert_eq!(v, 500.0);
    } else {
        panic!("frequency parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.75);
    } else {
        panic!("mix parameter not found");
    }
}

#[test]
fn test_ring_modulator_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = RingModulatorNode::default();

    node.set_parameter("frequency", DataValue::Control(440.0));
    node.set_parameter("mix", DataValue::Control(0.5));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5), // input
            create_control_input(440.0),               // frequency
            create_control_input(0.5),                 // mix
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
fn test_ring_modulator_mock_methods() {
    let mut node = RingModulatorNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
