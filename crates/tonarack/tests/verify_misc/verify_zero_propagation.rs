use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{amplifier::AmplifierNode, mixer::MixerNode},
};

#[test]
fn test_zero_gain_propagation_fan_out() {
    // 1. Setup Gain Node with 0.0 gain
    let mut gain_node = AmplifierNode {
        gain: 0.0,
        ..Default::default()
    };
    gain_node.gain_smoother.current_value = 0.0;
    gain_node.gain_smoother.target_value = 0.0;

    let mut pool = AudioBufferPool::default();
    let context = ProcessContext::default();
    let frames = 64;

    // Input Buffer (Full Signal)
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    in_buf.fill(1.0);

    let inputs = vec![DataValue::Audio(in_buf)];
    let inputs = DataBatch::new(inputs);

    // Process Gain Node
    let mut outputs = gain_node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let gain_output = outputs.pop().unwrap();

    // Check Gain Output is silent
    if let DataValue::Audio(buf) = &gain_output {
        assert!(buf.is_silent(), "Gain(0.0) should produce silent buffer");
        assert_eq!(buf.get(0, 0).unwrap(), 0.0);
    } else {
        panic!("Expected Audio output");
    }

    // 2. Simulate Fan-Out (Clone)
    // In backend, this is done via .clone()
    let input_a = gain_output.clone_with_pool(&mut pool);
    let input_b = gain_output.clone_with_pool(&mut pool);

    // 3. Process Node A (Mixer)
    let mut mixer_a = MixerNode::default();
    let inputs_a = DataBatch::new(vec![input_a]);
    let outputs_a = mixer_a
        .process_buffer(inputs_a, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &outputs_a[0] {
        // Mixer passes through silent input unchanged (zero-filled)

        let val = buf.get(0, 0).unwrap();
        assert_eq!(val, 0.0, "Mixer A output should be 0.0");
        // Note: Mixer might clear silence flag if it processes it, but values must be 0.
    }

    // 4. Process Node B (Gain 2.0)
    let mut gain_b = AmplifierNode {
        gain: 2.0,
        ..Default::default()
    };
    gain_b.gain_smoother.current_value = 2.0;
    gain_b.gain_smoother.target_value = 2.0;

    let inputs_b = DataBatch::new(vec![input_b]);
    let outputs_b = gain_b
        .process_buffer(inputs_b, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &outputs_b[0] {
        // 0.0 * 2.0 = 0.0
        let val = buf.get(0, 0).unwrap();
        assert_eq!(val, 0.0, "Gain B output should be 0.0");
    }
}
