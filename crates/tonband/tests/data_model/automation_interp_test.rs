use tonband::{
    data_model::ParameterId,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::mixer::MixerNode,
};

#[test]
fn test_motorized_vector_automation_interpolation() {
    // Determine the expected mathematical limits of an automation curve driving a DSP node.
    let frames = 64;
    let mut pool = AudioBufferPool::new();
    let mut mixer = MixerNode::default();
    mixer.delays[0] = -0.05; // Disable default delay for test
    mixer.gains[0] = 0.0; // Set fallback gain to 0.0 as target for test

    // Create an incoming audio buffer populated continuously with 1.0 (DC)
    // to map to mixer "in0".
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    input_buf.fill(1.0);

    // Mixer inputs: master_gain, aux1_in, aux2_in, then channel ports.
    // in0 is at index 3.
    let mut inputs = DataBatch::with_capacity_and_pool(4, &mut pool);
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // master_gain
    inputs.push_with_pool(
        DataValue::Audio(pool.get_audio_buffer(frames, 1)),
        &mut pool,
    ); // aux1_in
    inputs.push_with_pool(
        DataValue::Audio(pool.get_audio_buffer(frames, 1)),
        &mut pool,
    ); // aux2_in
    inputs.push_with_pool(DataValue::Audio(input_buf), &mut pool); // in0

    // Create an envelope from 0.0 to 1.0 driving `gain0`
    let mut envelope = std::vec::Vec::with_capacity(frames);
    for i in 0..frames {
        envelope.push((i as f32) / (frames as f32 - 1.0));
    }

    let gain0_local_idx = 1 + mixer.channels;
    let mut param_slices: [Option<&[f32]>; 32] = [None; 32];
    param_slices[gain0_local_idx] = Some(envelope.as_slice());
    let param_id = ParameterId::Custom("gain0".to_string().into());
    let registry = std::sync::Arc::new(vec![param_id]);
    let transport = tonband::graph::Transport::default();

    let mut context = ProcessContext::default();
    context.sample_rate = 44_100.0;
    context.transport = &transport;
    context.param_slices = &param_slices;
    context.channels = 1; // downmix check with pan handling. Using mono output for simplistic checks
    context.budget_micros = 1000;
    context.parameter_registry = &registry;

    // Let's run a single block
    let outputs = mixer.process_buffer(inputs, frames, &mut pool, &context);

    // Verify Motorized Vector handling for parameter `gain0`.
    // The smoother initializes to `mixer.gains[0]` (0.0) and applies sample-rate-invariant
    // 5 ms smoothing (`MIXER_GAIN_SMOOTH_SECS = 0.005`) toward `target = envelope[i]`.
    let mix_out = outputs.get(0).unwrap().as_audio().unwrap();

    let raw = mix_out.as_raw();
    let alpha = tonband::dsp::ParameterSmoother::new_with_time_constant(0.0, 0.005, 44_100.0).alpha;
    let mut expected_current = 0.0_f32;

    for (i, item) in raw.iter().enumerate().take(frames) {
        let expected_target = envelope[i];
        expected_current = expected_current * (1.0 - alpha) + expected_target * alpha;

        let expected_sample = expected_current;

        let actual = *item;
        assert!(
            (expected_sample - actual).abs() < 0.001,
            "Motorized vector interpolation failure at frame {i}: expected {expected_sample}, got {actual}"
        );
    }
}
