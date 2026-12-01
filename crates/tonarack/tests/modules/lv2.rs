use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::lv2::Lv2Node,
};

#[test]
fn test_lv2_parameters() {
    let mut node = Lv2Node::new();

    // The node has no defined parameters, testing that parameter methods don't panic.
    node.set_parameter("non_existent", DataValue::Control(1.0));
    let val = node.get_parameter("non_existent");
    assert!(val.is_none(), "Expected None for non-existent parameter");
}

#[test]
fn test_lv2_process() {
    let mut node = Lv2Node::new();

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 64, 0);

    let frames = 64;
    let mut input_buf = pool.get_audio_buffer(frames, 2);

    // Fill with some data
    for i in 0..frames {
        input_buf.as_raw_mut()[i] = 0.5; // channel 0
        input_buf.as_raw_mut()[i + frames] = 0.5; // channel 1 (wait, AudioBuffer might be interleaved or sequential? usually we can just set to 0.5)
    }

    let inputs = vec![DataValue::Audio(input_buf)];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        // Since LV2 handle is not active, it clones the input.
        assert_eq!(raw[0], 0.5);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_lv2_mocks() {
    let mut node = Lv2Node::new();

    // Check mocks implemented via the macro
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    let status = node.poll_status();
    assert!(status.is_none());
}
