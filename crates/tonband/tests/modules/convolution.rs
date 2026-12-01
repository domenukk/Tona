use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::convolution::ConvolutionNode,
};

#[test]
fn test_identity_convolution() {
    let block_size = 512; // Fft1024::SIZE / 2
    let mut ir = vec![0.0; block_size];
    ir[0] = 1.0; // Impulse at start

    let mut node = ConvolutionNode::new_with_ir(&ir);
    node.mix = 1.0; // 100% wet

    let mut pool = AudioBufferPool::new();
    let mut input = pool.get_audio_buffer(block_size, 1);
    input.as_raw_mut()[0] = 1.0; // Impulse at start of input

    let inputs = DataBatch::new(vec![DataValue::Audio(input)]);

    let context = ProcessContext::default();

    // Process first block
    let mut outputs = node.process_buffer(inputs, block_size, &mut pool, &context);

    // The output should be delayed by block_size, so first block should be silence
    let DataValue::Audio(output) = outputs.remove(0) else {
        panic!("Expected audio")
    };

    for &sample in output.as_raw() {
        assert_eq!(sample, 0.0);
    }

    // Process second block (feed silence)
    let input2 = pool.get_audio_buffer(block_size, 1);
    let inputs2 = DataBatch::new(vec![DataValue::Audio(input2)]);

    let mut outputs2 = node.process_buffer(inputs2, block_size, &mut pool, &context);

    let DataValue::Audio(output2) = outputs2.remove(0) else {
        panic!("Expected audio")
    };

    // The output should have the impulse at sample 0 (which is sample block_size globally)
    assert_eq!(output2.as_raw()[0], 1.0);
    for &sample in &output2.as_raw()[1..] {
        assert_eq!(sample, 0.0);
    }
}
