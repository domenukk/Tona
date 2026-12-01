use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    spooling::SpoolerNode,
};

#[test]
fn test_spooler_node_basic() {
    let channels = 2;
    let sample_rate = 48_000;
    let (mut node, mut producer) = SpoolerNode::new(channels, sample_rate);

    let frames = 64;
    let needed_samples = frames * channels;

    // Fill buffer with some data
    let mut test_data = vec![0.0f32; needed_samples];
    for (i, item) in test_data.iter_mut().enumerate() {
        *item = f32::from(u16::try_from(i).expect("u16 out of bounds"));
    }

    // NOLINT: the Err branch is explicitly handled by the `else { panic!(...) }` below.
    if let Ok(mut chunk) = producer.write_chunk(needed_samples) {
        let (s1, s2) = chunk.as_mut_slices();
        let l1 = s1.len();
        s1.copy_from_slice(&test_data[..l1]);
        s2.copy_from_slice(&test_data[l1..]);
        chunk.commit_all();
    } else {
        panic!("Failed to write to producer");
    }

    let mut pool = AudioBufferPool::new();
    let inputs = DataBatch::new(Vec::new());
    let ctx = ProcessContext::new(48_000.0, channels, 0);

    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &ctx);

    assert_eq!(outputs.len(), 1);
    let out_val = outputs.pop().unwrap();
    if let DataValue::Audio(buf) = out_val {
        assert_eq!(buf.frames(), frames);
        assert_eq!(buf.channels(), channels);
        let raw = buf.as_raw();
        for (i, &sample) in raw.iter().enumerate() {
            assert!(
                (sample - f32::from(u16::try_from(i).expect("u16 out of bounds"))).abs()
                    < f32::EPSILON,
                "Mismatch at index {i}"
            );
        }
    } else {
        panic!("Expected audio output");
    }
}

#[test]
fn test_spooler_node_underrun() {
    let channels = 2;
    let sample_rate = 48_000;
    let (mut node, _producer) = SpoolerNode::new(channels, sample_rate);

    let frames = 64;

    let mut pool = AudioBufferPool::new();
    let inputs = DataBatch::new(Vec::new());
    let ctx = ProcessContext::new(48_000.0, channels, 0);

    // Process without putting any data in
    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &ctx);

    assert_eq!(outputs.len(), 1);
    let out_val = outputs.pop().unwrap();
    if let DataValue::Audio(buf) = out_val {
        assert_eq!(buf.frames(), frames);
        assert_eq!(buf.channels(), channels);
        assert!(buf.is_silent(), "Buffer should be silent on underrun");
        // Also verify content is zero
        let raw = buf.as_raw();
        for &sample in raw {
            assert!(sample.abs() < f32::EPSILON);
        }
    } else {
        panic!("Expected audio output");
    }
}
