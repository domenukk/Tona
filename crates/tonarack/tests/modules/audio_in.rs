use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::audio_in::AudioInNode,
};

#[test]
fn test_audio_in_parameters() {
    let mut node = AudioInNode::default();

    // The audio_in node has no defined parameters, but we must test parameter setting/getting.
    // Setting a non-existent parameter should be safely ignored.
    node.set_parameter("non_existent", DataValue::Control(1.0));
    let val = node.get_parameter("non_existent");
    assert!(val.is_none(), "Expected None for non-existent parameter");
}

#[test]
fn test_audio_in_process_without_hardware() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;
    // context.hardware_input is None by default

    let frames = 64;
    let mut node = AudioInNode::default();

    let inputs = vec![];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        assert!(raw.len() >= frames * 2);
        // It should be zeroed
        for item in raw.iter().take(frames * 2) {
            assert_eq!(*item, 0.0);
        }
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_audio_in_process_with_hardware() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;

    // Create hardware input buffer
    let mut hw_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        hw_in.as_raw_mut()[frame * 2] = 0.5;
        hw_in.as_raw_mut()[frame * 2 + 1] = -0.5;
    }

    context.hardware_input = Some(&hw_in);

    let mut node = AudioInNode::default();

    let inputs = vec![];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        assert!(raw.len() >= frames * 2);
        // It should match hardware input
        for frame in 0..frames {
            assert_eq!(raw[frame * 2], 0.5);
            assert_eq!(raw[frame * 2 + 1], -0.5);
        }
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_audio_in_mocks() {
    let mut node = AudioInNode::default();
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    let status = node.poll_status();
    assert!(status.is_none()); // ensure no crash
}
