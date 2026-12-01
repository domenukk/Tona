use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, SendConsumer},
    modules::external_source::ExternalAudioSourceNode,
};

#[test]
fn test_external_source_parameters() {
    let (_, consumer) = rtrb::RingBuffer::<f32>::new(4);
    let mut node = ExternalAudioSourceNode::new(SendConsumer(consumer), 2);

    // The node has no defined parameters, testing that parameter methods don't panic.
    node.set_parameter("non_existent", DataValue::Control(1.0));
    let val = node.get_parameter("non_existent");
    assert!(val.is_none(), "Expected None for non-existent parameter");
}

#[test]
fn test_external_source_process() {
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(8);
    // Push some values for 2 channels
    // channel 1 frame 1
    producer.push(0.1).unwrap();
    // channel 2 frame 1
    producer.push(0.2).unwrap();
    // channel 1 frame 2
    producer.push(0.3).unwrap();
    // channel 2 frame 2
    producer.push(0.4).unwrap();

    let mut node = ExternalAudioSourceNode::new(SendConsumer(consumer), 2);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);

    let inputs = vec![];
    let batch = DataBatch::new(inputs);
    let frames = 2; // Should read exactly 4 samples

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        // Since frames=2, raw has at least length 4.
        assert!((raw[0] - 0.1).abs() < f32::EPSILON);
        assert!((raw[1] - 0.2).abs() < f32::EPSILON);
        assert!((raw[2] - 0.3).abs() < f32::EPSILON);
        assert!((raw[3] - 0.4).abs() < f32::EPSILON);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_external_source_process_underflow() {
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(8);
    // Push only 1 sample
    producer.push(0.5).unwrap();

    let mut node = ExternalAudioSourceNode::new(SendConsumer(consumer), 2);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);

    let inputs = vec![];
    let batch = DataBatch::new(inputs);
    let frames = 2;

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        assert!((raw[0] - 0.5).abs() < f32::EPSILON);
        // The rest should be zeroed
        assert_eq!(raw[1], 0.0);
        assert_eq!(raw[2], 0.0);
        assert_eq!(raw[3], 0.0);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_external_source_stubs() {
    let (_, consumer) = rtrb::RingBuffer::<f32>::new(4);
    let mut node = ExternalAudioSourceNode::new(SendConsumer(consumer), 2);

    // Check stubs implemented via the macro
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    let status = node.poll_status();
    assert!(status.is_none());
}
