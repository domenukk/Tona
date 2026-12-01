#![cfg(test)]
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::mixer::MixerNode,
};

#[test]
fn test_mixer_vol_cv() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut mixer = MixerNode::default();
    mixer.delays[0] = -0.05; // Disable default delay for test

    let mut input_buffer = pool.get_audio_buffer(64, 2);
    input_buffer.set(0, 0, 1.0).unwrap(); // L
    input_buffer.set(0, 1, 1.0).unwrap(); // R

    // Create vol_cv buffer with 0.5
    let mut vol_cv_buffer = pool.get_audio_buffer(64, 1);
    vol_cv_buffer.fill(0.5);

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

    inputs.push(DataValue::Audio(vol_cv_buffer)); // vol_cv0

    for _ in 1..18 {
        inputs.push(DataValue::None); // vol_cv1..vol_cv17
    }

    let mut out = mixer.process_buffer(inputs, 64, &mut pool, &context);
    let out_audio = out.remove(0).into_audio().unwrap();

    // Default gain is 0.8.
    // With vol_cv 0.5, expected gain is 0.8 * 0.5 = 0.4.

    assert!(
        (out_audio.get(0, 0).unwrap() - 0.4).abs() < f32::EPSILON,
        "Gain should be scaled by vol_cv"
    );
    assert!(
        (out_audio.get(0, 1).unwrap() - 0.4).abs() < f32::EPSILON,
        "Gain should be scaled by vol_cv"
    );

    pool.return_audio_buffer(out_audio);
}
