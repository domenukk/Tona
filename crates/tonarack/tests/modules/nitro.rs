use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::nitro::NitroNode,
};

#[test]
fn test_nitro_parameters() {
    let mut node = NitroNode::default();

    // Set and verify parameters using standard names from macro
    node.set_parameter("cutoff1", DataValue::Control(500.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("cutoff1") {
        assert_eq!(v, 500.0);
    }

    node.set_parameter("res1", DataValue::Control(0.8));
    if let Some(DataValue::Control(v)) = node.get_parameter("res1") {
        assert_eq!(v, 0.8);
    }

    node.set_parameter("type1", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("type1") {
        assert_eq!(v, 1.0);
    }

    node.set_parameter("cutoff2", DataValue::Control(2000.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("cutoff2") {
        assert_eq!(v, 2000.0);
    }

    node.set_parameter("res2", DataValue::Control(0.3));
    if let Some(DataValue::Control(v)) = node.get_parameter("res2") {
        assert_eq!(v, 0.3);
    }

    node.set_parameter("type2", DataValue::Control(2.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("type2") {
        assert_eq!(v, 2.0);
    }

    node.set_parameter("routing", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("routing") {
        assert_eq!(v, 1.0);
    }
}

#[test]
fn test_nitro_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = NitroNode::default();

    // Audio input
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    let raw = audio_in.as_raw_mut();
    for (i, item) in raw.iter_mut().enumerate().take(128) {
        *item = if i % 2 == 0 { 0.5 } else { -0.5 };
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(1000.0), // cutoff1
        DataValue::Control(0.5),    // res1
        DataValue::Control(0.0),    // type1
        DataValue::Control(1000.0), // cutoff2
        DataValue::Control(0.5),    // res2
        DataValue::Control(0.0),    // type2
        DataValue::Control(0.0),    // routing
    ];

    let batch = DataBatch::new(inputs);
    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);
    let out_batch = outputs.pop().unwrap();
    if let DataValue::Audio(out_audio) = out_batch {
        assert_eq!(out_audio.frames(), 64);
        assert_eq!(out_audio.channels(), 2);

        let raw_out = out_audio.as_raw();
        for item in raw_out.iter().take(128) {
            // output should be sane
            assert!(!item.is_nan());
            assert!(!item.is_infinite());
        }
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_nitro_stubs() {
    let mut node = NitroNode::default();

    // Test the stubs implemented directly in the struct
    assert_eq!(node.latency_samples_impl(), 0);
    assert_eq!(node.active_voices_impl(), 0);
    assert!(node.poll_status_impl().is_none());
    assert!(node.get_midi_output_impl().is_none());
}
