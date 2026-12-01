#![cfg(test)]
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::mixer::MixerNode,
};

#[test]
fn test_mixer_vca_scaling() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut mixer = MixerNode::default();

    // Disable default delay for test
    mixer.delays[0] = -0.05;

    let mut input_buffer = pool.get_audio_buffer(64, 2);
    input_buffer.set(0, 0, 1.0).unwrap(); // L
    input_buffer.set(0, 1, 1.0).unwrap(); // R

    // Assign channel 0 to VCA 0
    mixer.set_parameter("vca_assign0", DataValue::Control(0.0));
    // Set VCA 0 gain to 0.5
    mixer.set_parameter("vca0", DataValue::Control(0.5));

    let mut out = DataBatch::new(Vec::default());
    for _ in 0..20 {
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::None); // master_gain
        inputs.push(DataValue::None); // aux1_in
        inputs.push(DataValue::None); // aux2_in

        inputs.push(DataValue::Audio(input_buffer.clone_with_pool(&mut pool))); // in0
        for _ in 1..18 {
            inputs.push(DataValue::None); // in1..in17
        }
        for _ in 0..18 {
            inputs.push(DataValue::None); // pan0..pan17
        }
        for _ in 0..18 {
            inputs.push(DataValue::None); // vol_cv0..vol_cv17
        }
        out = mixer.process_buffer(inputs, 64, &mut pool, &context);
    }
    let out_audio = out.remove(0).into_audio().unwrap();

    // With VCA 0.5, expected gain = 0.8 * 0.5 = 0.4. Tolerance 1e-3 accounts
    // for parameter smoothing residuals across the 20 process blocks.
    assert!(
        (out_audio.get(0, 0).unwrap() - 0.4).abs() < 1e-3,
        "Gain should be scaled by VCA (expected 0.4, got {})",
        out_audio.get(0, 0).unwrap()
    );
    assert!(
        (out_audio.get(0, 1).unwrap() - 0.4).abs() < 1e-3,
        "Gain should be scaled by VCA (expected 0.4, got {})",
        out_audio.get(0, 1).unwrap()
    );

    pool.return_audio_buffer(out_audio);
}

#[test]
fn test_mixer_vca_automation() {
    let mut pool = AudioBufferPool::new();

    let vca_param_id = tonband::data_model::ParameterId::Custom("vca0".into());

    let mut mixer = MixerNode::default();
    mixer.delays[0] = -0.05;
    mixer.set_parameter("vca_assign0", DataValue::Control(0.0));
    mixer.set_parameter("vca0", DataValue::Control(0.5)); // Set initial value

    let registry = vec![vca_param_id];
    let registry_arc = std::sync::Arc::new(registry);

    let automation_data = vec![0.5; 64];
    let parameters = vec![(0, automation_data.as_slice())];

    let context = ProcessContext {
        active_take: None,
        sample_rate: 44_100.0,
        channels: 2,
        parameter_registry: &registry_arc,
        parameters: &parameters,
        ..Default::default()
    };

    let mut input_buffer = pool.get_audio_buffer(64, 2);
    input_buffer.set(0, 0, 1.0).unwrap();
    input_buffer.set(0, 1, 1.0).unwrap();

    let mut out = DataBatch::new(Vec::default());
    for _ in 0..20 {
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::None); // master_gain
        inputs.push(DataValue::None); // aux1_in
        inputs.push(DataValue::None); // aux2_in

        inputs.push(DataValue::Audio(input_buffer.clone_with_pool(&mut pool))); // in0
        for _ in 1..18 {
            inputs.push(DataValue::None);
        }
        for _ in 0..18 {
            inputs.push(DataValue::None);
        }
        for _ in 0..18 {
            inputs.push(DataValue::None);
        }
        out = mixer.process_buffer(inputs, 64, &mut pool, &context);
    }
    let out_audio = out.remove(0).into_audio().unwrap();

    // Expected gain 0.4 (default 0.8 * VCA 0.5).

    assert!(
        (out_audio.get(0, 0).unwrap() - 0.4).abs() < 1e-3,
        "Gain should be scaled by VCA automation"
    );

    pool.return_audio_buffer(out_audio);
}
