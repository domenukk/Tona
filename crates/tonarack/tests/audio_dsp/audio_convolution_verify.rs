use audio_engine::{
    graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    modules::convolution::ConvolutionNode,
};

#[test]
fn test_convolution_impulse_response() {
    // Create an IR that is just a delay: [0, 0, 1, 0, 0]
    let ir = vec![0.0, 0.0, 1.0, 0.0, 0.0];
    let mut node: ConvolutionNode = ConvolutionNode::new_with_ir(&ir); // Small block size for testing
    node.mix = 1.0; // Full wet

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);

    // Input: Unit impulse [1, 0, 0, 0, 0...]
    let mut in_buf = pool.get_audio_buffer(512, 1);
    {
        let in_raw = in_buf.as_raw_mut();
        in_raw[0] = 1.0;
    }

    let mut inputs = pool.get_data_batch(1);
    inputs.push(DataValue::Audio(in_buf));

    // Process first block
    let mut outputs = node.process_buffer(inputs, 512, &mut pool, &context);
    let out_val = outputs.remove(0);
    {
        let out_buf = out_val.as_audio().unwrap();
        let out_raw = out_buf.as_raw();

        // With 1 block latency, first block should be 0
        for (i, &val) in out_raw.iter().enumerate().take(512) {
            assert_eq!(
                val, 0.0,
                "Block 1 should be zero due to latency at index {i}"
            );
        }
    }
    out_val.recycle(&mut pool);

    // Process second block (where the impulse should appear)
    let in_buf2 = pool.get_audio_buffer(512, 1); // all zeros
    let mut inputs2 = pool.get_data_batch(1);
    inputs2.push(DataValue::Audio(in_buf2));

    let mut outputs2 = node.process_buffer(inputs2, 512, &mut pool, &context);
    let out_val2 = outputs2.remove(0);
    {
        let out_buf2 = out_val2.as_audio().unwrap();
        let out_raw2 = out_buf2.as_raw();
        println!("out_raw2: {out_raw2:?}");

        assert_eq!(out_raw2[0], 0.0);
        assert_eq!(out_raw2[1], 0.0);
        assert_eq!(
            out_raw2[2], 1.0,
            "Impulse should be at index 2 of second block"
        );
        assert_eq!(out_raw2[3], 0.0);
    }
    out_val2.recycle(&mut pool);

    // Process third block
    let in_buf3 = pool.get_audio_buffer(512, 1); // all zeros
    let mut inputs3 = pool.get_data_batch(1);
    inputs3.push(DataValue::Audio(in_buf3));

    let mut outputs3 = node.process_buffer(inputs3, 512, &mut pool, &context);
    let out_val3 = outputs3.remove(0);
    {
        let out_buf3 = out_val3.as_audio().unwrap();
        let out_raw3 = out_buf3.as_raw();
        println!("out_raw3: {out_raw3:?}");
    }
}
