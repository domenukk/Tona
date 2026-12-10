use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::neural_amp::NeuralAmpNode,
};

#[test]
fn test_neural_amp_parameters() {
    let mut node = NeuralAmpNode::default();
    node.set_parameter("input_gain", DataValue::Control(6.0));
    node.set_parameter("bass", DataValue::Control(3.0));
    node.set_parameter("mix", DataValue::Control(0.8));
    assert_eq!(
        node.get_parameter("input_gain"),
        Some(DataValue::Control(6.0))
    );
    assert_eq!(node.get_parameter("bass"), Some(DataValue::Control(3.0)));
    assert_eq!(node.get_parameter("mix"), Some(DataValue::Control(0.8)));
}

#[test]
fn test_neural_amp_process_linear_capture() {
    let json = r#"{
        "version": "0.5.4",
        "sample_rate": 48000,
        "architecture": "Linear",
        "config": { "receptive_field": 1, "bias": false },
        "weights": [0.5]
    }"#;
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(48_000.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = NeuralAmpNode::new_from_json_str(json).expect("valid .nam JSON");
    node.activate(48_000.0, frames);
    node.set_parameter("dc_block", DataValue::Control(0.0));

    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        audio_in.as_raw_mut()[frame * 2] = 0.4;
        audio_in.as_raw_mut()[frame * 2 + 1] = 0.4;
    }
    let inputs = vec![DataValue::Audio(audio_in)];
    let mut outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    assert_eq!(outputs.len(), 1);
    let Some(DataValue::Audio(out_buf)) = outputs.pop() else {
        panic!("expected stereo audio output");
    };
    assert!((out_buf.as_raw()[(frames - 1) * 2] - 0.2).abs() < 1.0e-5);
}
