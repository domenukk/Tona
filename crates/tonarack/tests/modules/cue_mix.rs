use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::cue_mix::CueMixNode,
};

#[test]
fn test_cue_mix_parameters() {
    let mut node = CueMixNode::default();

    if let Some(DataValue::Control(v)) = node.get_parameter("cue_mix") {
        assert_eq!(v, 1.0);
    } else {
        panic!("Failed to get cue_mix parameter");
    }

    node.set_parameter("cue_mix", DataValue::Control(0.5));
    if let Some(DataValue::Control(v)) = node.get_parameter("cue_mix") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get cue_mix parameter after setting");
    }
}

#[test]
fn test_cue_mix_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = CueMixNode::default();
    node.set_parameter("cue_mix", DataValue::Control(0.5));

    let mut master_buf = pool.get_audio_buffer(frames, 2);
    let mut cue_buf = pool.get_audio_buffer(frames, 2);

    // Fill buffers with some data
    for frame in 0..frames {
        master_buf.as_raw_mut()[frame * 2] = 1.0;
        master_buf.as_raw_mut()[frame * 2 + 1] = 1.0;
        cue_buf.as_raw_mut()[frame * 2] = -1.0;
        cue_buf.as_raw_mut()[frame * 2 + 1] = -1.0;
    }

    let inputs = vec![
        DataValue::Audio(master_buf),
        DataValue::Audio(cue_buf),
        DataValue::Control(0.5), // cue_mix control value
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

        let last_frame_ch0 = raw[(frames - 1) * 2];
        // The smoother starts at 1.0 and converges toward the 0.5 cue_mix target,
        // so the last frame should already be well below 1.0.
        assert!(last_frame_ch0 < 0.9);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_cue_mix_no_cue_in() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = CueMixNode::default();
    node.set_parameter("cue_mix", DataValue::Control(0.5));

    let mut master_buf = pool.get_audio_buffer(frames, 2);

    for frame in 0..frames {
        master_buf.as_raw_mut()[frame * 2] = 1.0;
        master_buf.as_raw_mut()[frame * 2 + 1] = 1.0;
    }

    let inputs = vec![
        DataValue::Audio(master_buf),
        DataValue::None,         // Missing cue_in
        DataValue::Control(0.5), // cue_mix control value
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
