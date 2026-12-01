use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::clap_host::ClapNode,
};

#[test]
fn test_clap_host_parameters() {
    let mut node = ClapNode::default();

    node.set_parameter("dummy", DataValue::Control(1.0));
    let val = node.get_parameter("dummy");
    // ClapNode currently has no explicitly defined parameters in the macro,
    // so it should return None.
    assert!(val.is_none());
}

#[test]
fn test_clap_host_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default(); // default tempo is usually 120.0
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = ClapNode::default();

    // Create an audio input buffer
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        audio_in.as_raw_mut()[frame * 2] = 0.5; // Left channel
        audio_in.as_raw_mut()[frame * 2 + 1] = -0.5; // Right channel
    }

    let inputs = vec![DataValue::Audio(audio_in)];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        // Since plugin is None, it should just pass through or zero out.
        assert!(raw.len() >= frames * 2);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_clap_host_stubs() {
    let mut node = ClapNode::default();

    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 1);
    assert!(node.poll_status().is_none());
}
