use std::sync::Mutex;

use rtrb::RingBuffer;
use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        oscillator::OscillatorNode,
        visualizer::visualization::{AudioVisualizationStream, read_stream_to_buffer},
    },
};

#[test]
fn test_oscillator_visualization_data_flow() {
    // 1. Setup RingBuffer
    let (producer, consumer) = RingBuffer::new(1024);
    let stream = AudioVisualizationStream {
        consumer: Mutex::new(consumer),
    };

    // 2. Setup OscillatorNode with producer
    let mut node = OscillatorNode::new(Some(producer));
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    // 3. Process a block of audio
    let frames = 128;
    // Pass frequency as input to be sure
    let inputs = vec![DataValue::Control(440.0)];

    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // Verify output exists and is audio
    assert_eq!(outputs.len(), 1);
    let output_buffer = outputs[0].as_audio().unwrap();
    assert!(!output_buffer.is_silent());
    assert_eq!(output_buffer.frames(), frames);

    // 4. Verify data was written to ring buffer
    let mut vis_buffer = Vec::new();
    read_stream_to_buffer(&stream, &mut vis_buffer);

    // We expect `frames * channels` samples
    assert_eq!(vis_buffer.len(), output_buffer.buffer.len());

    // Verify visualization buffer matches oscillator output
    let output_raw = output_buffer.as_raw();
    assert_eq!(vis_buffer, output_raw);
}

#[test]
fn test_ring_buffer_overflow_behavior() {
    // 1. Small buffer
    let (producer, consumer) = RingBuffer::new(10);
    let stream = AudioVisualizationStream {
        consumer: Mutex::new(consumer),
    };
    let mut node = OscillatorNode::new(Some(producer));
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    // 2. Write more than capacity
    let frames = 20;
    let inputs = DataBatch::new(vec![]);
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_eq!(outputs.len(), 1);
    let output_buffer = outputs[0].as_audio().expect("Output should be audio");
    assert_eq!(output_buffer.frames(), frames);

    // 3. Read
    let mut vis_buffer = Vec::new();
    read_stream_to_buffer(&stream, &mut vis_buffer);

    // write_chunk(20) fails when capacity is 10, so nothing is written.
    assert_eq!(vis_buffer.len(), 0);

    // NOTE: This confirms our logic drops frames if buffer is full/too small for chunk.
    // This is acceptable for visualization (prefer dropping over blocking/partial).
}
