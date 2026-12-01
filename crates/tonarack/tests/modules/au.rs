use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::au::AuNode,
};

#[test]
fn test_au_parameters() {
    let mut node = AuNode::new();

    // AuNode doesn't currently define any parameters, so getting should return None
    let result = node.get_parameter("non_existent_param");
    assert!(result.is_none());

    // Setting a parameter should not panic
    node.set_parameter("non_existent_param", DataValue::Control(1.0));

    // It still returns None
    let result2 = node.get_parameter("non_existent_param");
    assert!(result2.is_none());
}

#[test]
fn test_au_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = AuNode::new();

    // The AuNode takes one audio input and produces one audio output
    let mut in_buf = pool.get_audio_buffer(frames, 2);

    // Fill buffer with some data
    for frame in 0..frames {
        in_buf.as_raw_mut()[frame * 2] = 0.5;
        in_buf.as_raw_mut()[frame * 2 + 1] = -0.5;
    }

    let inputs = vec![DataValue::Audio(in_buf)];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        assert!(raw.len() >= frames * 2);

        // AuNode essentially copies input to output when there's no platform specific AU logic
        // But checking values specifically
        let last_frame_ch0 = raw[(frames - 1) * 2];
        let last_frame_ch1 = raw[(frames - 1) * 2 + 1];
        assert_eq!(last_frame_ch0, 0.5);
        assert_eq!(last_frame_ch1, -0.5);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_au_mock_methods() {
    let mut node = AuNode::new();

    // Test active_voices if implemented (usually 0 for effects)
    assert_eq!(node.active_voices(), 0);

    // Test poll_status
    assert!(node.poll_status().is_none());

    // Test latency_samples
    assert_eq!(node.latency_samples(), 0);
}

#[test]
fn test_au_state_save_restore() {
    let mut node = AuNode::new();
    let state_payload = b"tona_au_state_preset_test_data";

    if node.rpc_tx.is_some() {
        assert!(node.load_state(state_payload).is_ok());
        let restored = node.save_state();
        assert!(restored.is_ok());
        assert_eq!(restored.unwrap(), state_payload);
    } else {
        assert!(node.load_state(state_payload).is_err());
        assert!(node.save_state().is_err());
    }
}
