use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode, SendConsumer},
    modules::track_bus::TrackBusNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_track_bus_parameters() {
    let mut node = TrackBusNode::default();

    node.set_parameter("nonexistent", DataValue::Control(1.0));
    assert!(node.get_parameter("nonexistent").is_none());
}

#[test]
fn test_track_bus_process() {
    let (mut pool, context) = TestContextBuilder::default().build();

    // Test with None consumer
    let mut node_none = TrackBusNode::default();
    node_none.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    let batch = DataBatch::new(vec![]);
    let outputs = node_none
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);
    assert_eq!(out_buf.len(), frames * channels);
    assert_eq!(out_buf, vec![0.0; frames * channels]);

    node_none.reset();
    node_none.deactivate();

    // Test with Some consumer
    let (mut producer, consumer) = rtrb::RingBuffer::new(1024);
    for _ in 0..(frames * channels) {
        producer.push(0.5).unwrap();
    }

    let mut node_some = TrackBusNode::new(Some(SendConsumer(consumer)));
    node_some.activate(44100.0, 64);

    let batch = DataBatch::new(vec![]);
    let outputs = node_some
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);
    assert_eq!(out_buf.len(), frames * channels);
    assert_eq!(out_buf, vec![0.5; frames * channels]);

    node_some.reset();
    node_some.deactivate();
}

#[test]
fn test_track_bus_mock_methods() {
    let mut node = TrackBusNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
