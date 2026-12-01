use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::delay::DelayNode,
};

#[test]
fn test_delay_parameters() {
    let mut node = DelayNode::default();

    node.set_parameter("time", DataValue::Control(0.5));
    if let Some(DataValue::Control(v)) = node.get_parameter("time") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get time parameter");
    }

    node.set_parameter("feedback", DataValue::Control(0.6));
    if let Some(DataValue::Control(v)) = node.get_parameter("feedback") {
        assert_eq!(v, 0.6);
    } else {
        panic!("Failed to get feedback parameter");
    }

    node.set_parameter("mix", DataValue::Control(0.7));
    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.7);
    } else {
        panic!("Failed to get mix parameter");
    }
}

#[test]
fn test_delay_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = DelayNode::default();

    // Set some parameters
    node.set_parameter("time", DataValue::Control(0.5));
    node.set_parameter("feedback", DataValue::Control(0.6));
    node.set_parameter("mix", DataValue::Control(0.7));

    // Create an audio input buffer
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        audio_in.as_raw_mut()[frame * 2] = 0.5; // Left channel
        audio_in.as_raw_mut()[frame * 2 + 1] = -0.5; // Right channel
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(0.5), // time
        DataValue::Control(0.6), // feedback
        DataValue::Control(0.7), // mix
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
