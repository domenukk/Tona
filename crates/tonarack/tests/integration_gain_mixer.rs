use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{amplifier::AmplifierNode, mixer::MixerNode},
};

#[test]
fn test_gain_node_attenuation() {
    let mut node = AmplifierNode {
        gain: 0.5,
        ..Default::default()
    }; // Set gain to 0.5
    // Force smoother to target to avoid lag
    node.gain_smoother.current_value = 0.5;
    node.gain_smoother.target_value = 0.5;

    let mut pool = AudioBufferPool::new();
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

    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw_val = out_buf.get(0, 0).unwrap();
        let gain_val = out_buf.gain;

        let effective_val = raw_val;

        println!("Gain Output - Val: {raw_val}, GainFlag: {gain_val}");

        let expected = 0.5;
        assert!(
            (effective_val - expected).abs() < 1e-5,
            "Effective stereo output at center pan should be {expected}, got {effective_val}"
        );
    } else {
        panic!("Expected Audio output");
    }

    // Mono-to-stereo upmix at center pan applies equal-power pan law (-3 dB = FRAC_1_SQRT_2 per channel)
    let mut mono_buf = pool.get_audio_buffer(frames, 1);
    mono_buf.fill(1.0);
    let mono_outputs = node
        .process_buffer(
            DataBatch::new(vec![DataValue::Audio(mono_buf)]),
            frames,
            &mut pool,
            &context,
        )
        .into_inner();
    if let DataValue::Audio(out_buf) = &mono_outputs[0] {
        let effective_val = out_buf.get(0, 0).unwrap();
        let expected_mono_upmix = 0.5 * std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (effective_val - expected_mono_upmix).abs() < 1e-4,
            "Effective mono-to-stereo output should be {expected_mono_upmix}, got {effective_val}"
        );
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_gain_into_mixer_passthrough() {
    // Current bug report: Oscillator -> Gain -> Mixer -> Sound doesn't get quieter.
    // This implies Mixer might be stripping the lazy gain or ignoring it?

    let mut gain_node = AmplifierNode {
        gain: 0.5,
        ..Default::default()
    };
    gain_node.gain_smoother.current_value = 0.5;
    gain_node.gain_smoother.target_value = 0.5;

    let mut mixer_node = MixerNode::default();
    for i in 0..4 {
        mixer_node.gains[i] = 1.0;
        mixer_node.gain_smoothers[i].current = 1.0;
        mixer_node.gain_smoothers[i].target = 1.0;
    }

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate: 0.0,
        ..Default::default()
    };
    let frames = 64;

    // 1. Run Gain Node
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    in_buf.fill(1.0);
    let gain_inputs = vec![DataValue::Audio(in_buf)];
    let gain_inputs = DataBatch::new(gain_inputs);
    let gain_outputs = gain_node
        .process_buffer(gain_inputs, frames, &mut pool, &context)
        .into_inner();

    // 2. Feed to Mixer
    let gain_out = gain_outputs.into_iter().next().unwrap();
    let mut mixer_inputs = pool.get_data_batch(4);
    mixer_inputs.set(0, DataValue::Control(1.0), &mut pool); // master_gain
    mixer_inputs.set(3, gain_out, &mut pool); // in0
    let mixer_outputs = mixer_node
        .process_buffer(mixer_inputs, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(out_buf) = &mixer_outputs[0] {
        let raw_val = out_buf.get(0, 0).unwrap();
        let gain_val = out_buf.gain;
        // AudioBuffer::get() applies lazy gain.
        let effective_val = raw_val;

        println!("Mixer Output - Val: {raw_val}, GainFlag: {gain_val}");

        // If Mixer is smart, it might preserve lazy gain (Pass-through).
        // Or it might bake it. Both are valid as long as effective value is correct.

        let expected = 0.5;
        assert!(
            (effective_val - expected).abs() < 1e-5,
            "Effective mixer output should be {expected}, got {effective_val}"
        );
    } else {
        panic!("Expected Audio output from Mixer");
    }
}

#[test]
fn test_gain_into_mixer_mixing() {
    // Test mixing: Gain (0.5) + Silence/Other
    let mut gain_node = AmplifierNode {
        gain: 0.5,
        ..Default::default()
    };
    gain_node.gain_smoother.current_value = 0.5;
    gain_node.gain_smoother.target_value = 0.5;

    let mut mixer_node = MixerNode::default();
    for i in 0..4 {
        mixer_node.gains[i] = 1.0;
        mixer_node.gain_smoothers[i].current = 1.0;
        mixer_node.gain_smoothers[i].target = 1.0;
    }

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate: 0.0,
        ..Default::default()
    };
    let frames = 64;

    // Input 1: Gain Node Output (0.5 effective)
    let mut buf1 = pool.get_audio_buffer(frames, 2);
    buf1.fill(1.0);

    let gain_inputs = DataBatch::new(vec![DataValue::Audio(buf1)]);
    let mut gain_outputs = gain_node
        .process_buffer(gain_inputs, frames, &mut pool, &context)
        .into_inner();
    let gain_out = gain_outputs.pop().unwrap();

    // Input 2: Signal 0.2 (raw 0.2, gain 1.0)
    let mut buf2 = pool.get_audio_buffer(frames, 2);
    buf2.fill(0.2);
    let input2 = DataValue::Audio(buf2);

    // Mixer inputs: [GainOut (ch0), Input2 (ch1)]
    let mut inputs = pool.get_data_batch(5);
    inputs.set(0, DataValue::Control(1.0), &mut pool); // master_gain
    inputs.set(3, gain_out, &mut pool); // in0
    inputs.set(4, input2, &mut pool); // in1 (3 + 1)
    let outputs = mixer_node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw_val = out_buf.get(0, 0).unwrap();
        let gain_val = out_buf.gain;

        println!("Mixer Mix Output - Raw: {raw_val}, Gain: {gain_val}");

        assert_eq!(gain_val, 1.0, "Mixer output gain 1.0");
        let expected = 0.5 + 0.2;
        assert!(
            (raw_val - expected).abs() < 1e-5,
            "Expected {expected}, got {raw_val}"
        );
    } else {
        panic!("Expected Audio output");
    }
}
