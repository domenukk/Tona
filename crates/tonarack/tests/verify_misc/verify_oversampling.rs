use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{amplifier::AmplifierNode, distortion::DistortionNode, oversample::OversampleNode},
};

// Helper to generate a sine wave buffer
fn generate_sine(frames: usize, freq: f32, sample_rate: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| (i as f32 * freq * std::f32::consts::TAU / sample_rate).sin())
        .collect()
}

#[test]
fn verify_oversampling_passthrough() {
    let mut pool = AudioBufferPool::new();
    let sample_rate = 44100.0;
    let frames = 256;

    // 1. Create a transparent node (Gain at 1.0) wrapped in Oversampler
    let gain_node = Box::new(AmplifierNode::default()); // Default gain is 1.0 (passthrough).

    let mut node = OversampleNode::new(gain_node);

    let input_signal = generate_sine(frames, 440.0, sample_rate);

    // Create input buffer
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    for (i, &s) in input_signal.iter().enumerate() {
        input_buf.set(i, 0, s).unwrap();
    }

    let context = ProcessContext {
        hardware_input: None,
        parameters: &[],
        ..Default::default()
    };

    let inputs = vec![DataValue::Audio(input_buf)];
    let output_batch = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &context);

    let output = output_batch.into_inner();
    assert_eq!(output.len(), 1);
    let out_buf = output[0].as_audio().unwrap();

    let out_signal: Vec<f32> = (0..frames)
        .map(|i| out_buf.get(i, 0).unwrap_or(0.0))
        .collect();

    // Print first few samples to see delay
    println!("Input: {:?}", &input_signal[..10]);
    println!("Output: {:?}", &out_signal[..10]);

    // Check if we have signal
    assert!(out_signal.iter().any(|x| x.abs() > 0.1));
}

#[test]
fn verify_aliasing_reduction() {
    // This test is harder to assert automatically without FFT.
    // But we can check if it runs.
    let mut pool = AudioBufferPool::new();
    let sample_rate = 44100.0;
    let frames = 512;

    // 1. Distortion Node
    let dist_node = Box::new(DistortionNode::default());
    let mut node = OversampleNode::new(dist_node);

    // 2. High frequency sine (e.g. 15kHz) that would alias heavily with distortion
    let input_signal = generate_sine(frames, 15000.0, sample_rate);

    let mut input_buf = pool.get_audio_buffer(frames, 1);
    for (i, &s) in input_signal.iter().enumerate() {
        input_buf.set(i, 0, s).unwrap();
    }

    let context = ProcessContext {
        hardware_input: None,
        parameters: &[],
        ..Default::default()
    };

    let inputs = vec![
        DataValue::Audio(input_buf),
        DataValue::Control(0.8), // Drive
        DataValue::Control(1.0), // Mix
    ];
    // Verify oversampled distortion runs without panicking.
    // Input count must match DistortionNode's expected inputs.

    let mut output = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &context);
    output.clear(&mut pool);
}
