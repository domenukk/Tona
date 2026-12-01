use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::net_dsp::NetworkDspNode,
};

#[test]
fn test_net_dsp_parameters() {
    let mut node = NetworkDspNode::default();

    let get_res = node.get_parameter("mock");
    assert!(get_res.is_none());

    node.set_parameter("mock", DataValue::Control(1.0));

    let get_res_after = node.get_parameter("mock");
    assert!(get_res_after.is_none());
}

#[test]
fn test_net_dsp_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        playing: true,
        ..Default::default()
    };
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = NetworkDspNode::default();

    // We mock an audio input
    let mut input_buf = pool.get_audio_buffer(frames, 2);
    for f in 0..frames {
        input_buf.as_raw_mut()[f * 2] = 0.5;
        input_buf.as_raw_mut()[f * 2 + 1] = -0.5;
    }

    // Default node doesn't have a server configured (socket=None) so it passes through
    let batch = DataBatch::new(vec![DataValue::Audio(input_buf)]);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        assert!(raw.len() >= frames * 2);

        // Since socket is None by default, it passes through the audio input
        assert_eq!(raw[0], 0.5);
        assert_eq!(raw[1], -0.5);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_net_dsp_mocks() {
    let mut node = NetworkDspNode::default();
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
}
