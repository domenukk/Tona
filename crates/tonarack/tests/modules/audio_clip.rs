use alloc::sync::Arc;
extern crate alloc;

use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::audio_clip::AudioClipNode,
};

#[test]
fn test_audio_clip_parameters() {
    let mut node = AudioClipNode::default();

    node.set_parameter("source_bpm", DataValue::Control(100.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("source_bpm") {
        assert_eq!(v, 100.0);
    } else {
        panic!("Failed to get source_bpm parameter");
    }

    node.set_parameter("playing", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("playing") {
        assert_eq!(v, 1.0);
    } else {
        panic!("Failed to get playing parameter");
    }
}

#[test]
fn test_audio_clip_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        bpm: 120.0,
        ..Transport::default()
    };
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = AudioClipNode::default();

    // Set some parameters
    node.set_parameter("source_bpm", DataValue::Control(120.0));
    node.set_parameter("target_bpm", DataValue::Control(120.0));
    node.set_parameter("playing", DataValue::Control(1.0));
    node.sample_data = Some(Arc::new(vec![0.0; 44100 * 2])); // 1 sec of silence, 2 channels
    node.channels = 2;
    node.sample_rate = 44100.0;

    let mut position_in = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        position_in.as_raw_mut()[i] = (i as f32) / 44100.0;
    }

    let inputs = vec![
        DataValue::Audio(position_in), // position_in
    ];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        assert!(raw.len() >= frames * 2);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_audio_clip_mocks() {
    let node = AudioClipNode::default();
    // Test base GraphNode methods
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
}
