use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::amplifier::AmplifierNode,
};

#[test]
fn test_gain_math_unity() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut node = AmplifierNode {
        gain: 1.0,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::default();
    let context = ProcessContext::default();
    let frames = 64;

    // Input: Full amplitude (1.0)
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    in_buf.fill(1.0);

    let inputs = vec![DataValue::Audio(in_buf)];
    let inputs = DataBatch::new(inputs);

    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    let expected_scale = 1.0; // Unity stereo balance at center pan
    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw_val = out_buf.get(0, 0).unwrap();
        println!("Gain Output: {raw_val}");

        assert!(
            (raw_val - expected_scale).abs() < 0.001,
            "Expected gain {expected_scale}, got {raw_val}"
        );
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_gain_zero() {
    let mut node = AmplifierNode {
        gain: 0.0,
        ..Default::default()
    };
    // force smoother to 0.0
    node.gain_smoother.current_value = 0.0;
    node.gain_smoother.target_value = 0.0;

    let mut pool = AudioBufferPool::default();
    let context = ProcessContext::default();
    let frames = 64;

    let mut in_buf = pool.get_audio_buffer(frames, 1);
    in_buf.fill(1.0);

    let inputs = vec![DataValue::Audio(in_buf)];
    let inputs = DataBatch::new(inputs);

    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw_val = out_buf.get(0, 0).unwrap();
        assert_eq!(raw_val, 0.0);
    }
}

#[test]
fn test_gain_small_nonzero() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut node = AmplifierNode {
        gain: 0.1,
        ..Default::default()
    };
    // force smoother to 0.1
    node.gain_smoother.current_value = 0.1;
    node.gain_smoother.target_value = 0.1;

    let mut pool = AudioBufferPool::default();
    let context = ProcessContext::default();
    let frames = 64;

    let mut in_buf = pool.get_audio_buffer(frames, 2);
    in_buf.fill(1.0);

    let inputs = vec![DataValue::Audio(in_buf)];
    let inputs = DataBatch::new(inputs);

    // Smoother target is 0.1.
    // Output should be 0.1.

    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    let expected_scale = 0.1; // Unity stereo balance at center pan
    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw_val = out_buf.get(0, 0).unwrap();
        println!("Gain 0.1 Output: {raw_val}");
        assert!(
            (raw_val - expected_scale).abs() < 0.001,
            "Expected gain {expected_scale}, got {raw_val}"
        );
    }
}
