use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::convolution::ConvolutionNode,
};

#[test]
fn test_convolution_parameters() {
    let mut node = ConvolutionNode::default();

    node.set_parameter("mix", DataValue::Control(0.75));
    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.75);
    } else {
        panic!("Failed to get mix parameter");
    }
}

#[test]
fn test_convolution_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = ConvolutionNode::default();
    // Provide some small IR just to not crash and make sure it processes
    node.set_ir(&[0.1, 0.2, 0.3, 0.4]);
    node.activate_impl(44100.0, 64);

    node.set_parameter("mix", DataValue::Control(0.5));

    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        audio_in.as_raw_mut()[frame * 2] = 0.5;
        audio_in.as_raw_mut()[frame * 2 + 1] = -0.5;
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(0.5), // mix modulation or base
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
fn test_convolution_methods() {
    let mut node = ConvolutionNode::default();
    node.active_voices();
    node.poll_status();
}
