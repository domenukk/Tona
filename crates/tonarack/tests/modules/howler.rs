use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::howler::HowlerNode,
};

#[test]
fn test_howler_parameters() {
    let mut node = HowlerNode::default();

    if let Some(DataValue::Control(v)) = node.get_parameter("freq") {
        assert_eq!(v, 110.0);
    } else {
        panic!("Failed to get freq parameter");
    }

    node.set_parameter("freq", DataValue::Control(440.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("freq") {
        assert_eq!(v, 440.0);
    } else {
        panic!("Failed to get freq parameter after setting");
    }
}

#[test]
fn test_howler_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = HowlerNode::default();
    node.set_parameter("freq", DataValue::Control(440.0));

    let inputs = vec![
        DataValue::Control(440.0),  // freq
        DataValue::Control(0.0),    // gate
        DataValue::Control(0.0),    // model
        DataValue::Control(0.1),    // attack
        DataValue::Control(0.5),    // decay
        DataValue::Control(0.5),    // color
        DataValue::Control(0.5),    // timbre
        DataValue::Control(2000.0), // cutoff
        DataValue::Control(0.0),    // res
        DataValue::Control(1.0),    // uni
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

        // Howler is currently a mock that outputs 0.0
        let last_frame_ch0 = raw[(frames - 1) * 2];
        assert_eq!(last_frame_ch0, 0.0);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_howler_mocks() {
    let mut node = HowlerNode::default();

    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
}
