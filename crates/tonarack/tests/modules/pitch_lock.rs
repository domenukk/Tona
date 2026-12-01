use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::pitch_lock::PitchLockNode,
};

#[test]
fn test_pitch_lock_parameters() {
    let mut node = PitchLockNode::default();

    node.set_parameter("speed", DataValue::Control(0.8));
    if let Some(DataValue::Control(v)) = node.get_parameter("speed") {
        assert_eq!(v, 0.8);
    } else {
        panic!("Failed to get speed parameter");
    }

    node.set_parameter("amount", DataValue::Control(0.7));
    if let Some(DataValue::Control(v)) = node.get_parameter("amount") {
        assert_eq!(v, 0.7);
    } else {
        panic!("Failed to get amount parameter");
    }

    node.set_parameter("mix", DataValue::Control(0.9));
    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.9);
    } else {
        panic!("Failed to get mix parameter");
    }
}

#[test]
fn test_pitch_lock_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = PitchLockNode::default();

    // The inputs are: in (Audio), speed (Control), amount (Control), mix (Control)
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        audio_in.as_raw_mut()[frame * 2] = 0.5;
        audio_in.as_raw_mut()[frame * 2 + 1] = -0.5;
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(0.5), // speed
        DataValue::Control(1.0), // amount
        DataValue::Control(1.0), // mix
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
fn test_pitch_lock_mocks() {
    let mut node = PitchLockNode::default();
    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
