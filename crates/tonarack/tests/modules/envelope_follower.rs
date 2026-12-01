use audio_engine::{
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport,
    },
    modules::envelope_follower::EnvelopeFollowerNode,
};

#[test]
fn test_envelope_follower_parameters() {
    let mut node = EnvelopeFollowerNode::default();

    node.set_parameter("attack", DataValue::Control(0.5));
    if let Some(DataValue::Control(v)) = node.get_parameter("attack") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get attack parameter");
    }

    node.set_parameter("release", DataValue::Control(0.8));
    if let Some(DataValue::Control(v)) = node.get_parameter("release") {
        assert_eq!(v, 0.8);
    } else {
        panic!("Failed to get release parameter");
    }
}

#[test]
fn test_envelope_follower_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = EnvelopeFollowerNode::default();

    let mut inputs = DataBatch::with_capacity_and_pool(3, &mut pool);

    // in
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    let raw_in = audio_in.as_raw_mut();
    for item in raw_in.iter_mut().take(frames * 2) {
        *item = 1.0;
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool); // in

    inputs.push_with_pool(DataValue::Control(0.01), &mut pool); // attack
    inputs.push_with_pool(DataValue::Control(0.1), &mut pool); // release

    let mut outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2);
        assert_eq!(out_buf.frames(), frames);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_envelope_follower_methods() {
    let mut node = EnvelopeFollowerNode::default();

    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
    assert!(node.get_midi_output().is_none());
    node.handle_message(GraphMessage::KillLowestPriorityVoice);
}
