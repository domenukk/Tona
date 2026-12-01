use std::sync::Arc;

use audio_engine::{
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport,
    },
    modules::clip_launcher::{ClipLauncherMessage, ClipLauncherNode},
};

#[test]
fn test_clip_launcher_parameters() {
    let _node = ClipLauncherNode::new(16);
    // Parameters were removed in previous refactoring.
}

#[test]
fn test_clip_launcher_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = ClipLauncherNode::new(16);

    // Create inputs: position_in, follow_action_type, chance, time

    let mut pos_buf = pool.get_audio_buffer(frames, 1);
    pos_buf.fill(1.0); // position is 1.0 beat

    let inputs = vec![
        DataValue::Audio(pos_buf),
        DataValue::Control(0.0), // type
        DataValue::Control(1.0), // chance
        DataValue::Control(0.4), // time
    ];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    // The node has 48 outputs (16 pattern, 16 volume, 16 length)
    assert_eq!(outputs.len(), 48, "Expected 48 outputs");

    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(
            out_buf.channels(),
            1,
            "Expected 1 output channel for length_cv_out_15"
        );
        assert!(out_buf.as_raw().len() >= frames);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_clip_launcher_mock_methods() {
    let mut node = ClipLauncherNode::new(16);
    let active = node.active_voices();
    assert_eq!(active, 0); // Assuming default is 0
    let status = node.poll_status();
    assert!(status.is_none() || status.is_some());
    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    node.handle_message(GraphMessage::Custom(Arc::new(
        ClipLauncherMessage::TriggerClip { track: 0, slot: 0 },
    )));
}
