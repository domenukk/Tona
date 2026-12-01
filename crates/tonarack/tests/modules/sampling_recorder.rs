use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::sampling_recorder::SamplingRecorderNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_sampling_recorder_parameters() {
    let (producer, _consumer) = rtrb::RingBuffer::new(1024);
    let mut node = SamplingRecorderNode::new(producer);

    let params = [("threshold", 0.05), ("max_samples", 1000.0)];

    for (name, val) in params {
        node.set_parameter(name, DataValue::Control(val));
        if let Some(DataValue::Control(v)) = node.get_parameter(name) {
            assert_eq!(v, val, "Parameter {name} mismatch");
        } else {
            panic!("Failed to get parameter {name}");
        }
    }
}

#[test]
fn test_sampling_recorder_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let (producer, _consumer) = rtrb::RingBuffer::new(48000 * 2);
    let mut node = SamplingRecorderNode::new(producer);

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5), // in
            create_control_input(2.0),                 // control (2 = Force Start)
            create_control_input(0.01),                // threshold
            create_control_input(0.0),                 // max_samples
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
fn test_sampling_recorder_mock_methods() {
    let (producer, _consumer) = rtrb::RingBuffer::new(1024);
    let mut node = SamplingRecorderNode::new(producer);

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_some());
}
