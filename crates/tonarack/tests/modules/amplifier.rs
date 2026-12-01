use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::amplifier::AmplifierNode,
};

#[test]
fn test_amplifier_parameters() {
    let mut node = AmplifierNode::default();

    node.set_parameter("gain", DataValue::Control(2.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("gain") {
        assert_eq!(v, 2.0);
    } else {
        panic!("Failed to get gain parameter");
    }

    node.set_parameter("pan", DataValue::Control(0.5));
    if let Some(DataValue::Control(v)) = node.get_parameter("pan") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get pan parameter");
    }
}

#[test]
fn test_amplifier_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default(); // You might want to set tempo to 120.0
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = AmplifierNode::default();

    // Set some parameters
    node.set_parameter("gain", DataValue::Control(1.0));
    node.set_parameter("pan", DataValue::Control(0.0));

    // Create an audio input buffer
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        audio_in.as_raw_mut()[frame * 2] = 0.5; // Left channel
        audio_in.as_raw_mut()[frame * 2 + 1] = -0.5; // Right channel
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(1.0), // gain modulation
        DataValue::Control(0.0), // pan modulation
    ];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        // Assert that it ran without panic and output buffer has correct length.
        assert!(raw.len() >= frames * 2);
    } else {
        panic!("Output is not audio");
    }
}
