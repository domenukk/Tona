#![cfg(test)]
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::mixer::MixerNode,
};

#[test]
fn test_mixer_stereo_panning() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut mixer = MixerNode::default();
    mixer.delays[0] = -0.05; // Disable default delay for test

    let mut buf1 = pool.get_audio_buffer(64, 1);
    buf1.set(0, 0, 1.0).unwrap();

    // Center pan test
    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::None); // master_gain
    inputs.push(DataValue::None); // aux1_in
    inputs.push(DataValue::None); // aux2_in
    inputs.push(DataValue::Audio(buf1.clone_with_pool(&mut pool)));
    let mut out = mixer.process_buffer(inputs, 64, &mut pool, &context);
    let out_audio = out.remove(0).into_audio().unwrap();
    let expected_center = 0.8 * core::f32::consts::FRAC_1_SQRT_2;
    let actual = out_audio.get(0, 0).unwrap();
    println!("Actual center value: {actual}");
    // Tolerance: 0.001 (−60 dB) — FRAC_1_SQRT_2 prevents bit-exact results.
    assert!(
        (actual - expected_center).abs() < 0.001,
        "Default gain is 0.8 scaled by center pan coefficient. Actual: {actual}, Expected: {expected_center}"
    );
    assert!(
        (out_audio.get(0, 1).unwrap() - expected_center).abs() < 0.001,
        "Default gain is 0.8 scaled by center pan coefficient"
    );
    pool.return_audio_buffer(out_audio);

    // Hard Left test (-1.0)
    mixer.pans[0] = -1.0;
    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::None); // master_gain
    inputs.push(DataValue::None); // aux1_in
    inputs.push(DataValue::None); // aux2_in
    inputs.push(DataValue::Audio(buf1.clone_with_pool(&mut pool)));
    let mut out = mixer.process_buffer(inputs, 64, &mut pool, &context);
    let out_audio = out.remove(0).into_audio().unwrap();
    // Hard left: right coefficient is analytically 0.0, tolerance = f32::EPSILON.
    assert!(
        (out_audio.get(0, 0).unwrap() - 0.8).abs() < f32::EPSILON,
        "Left channel stays the same"
    );
    assert!(
        (out_audio.get(0, 1).unwrap() - 0.0).abs() < f32::EPSILON,
        "Right channel is muted"
    );
    pool.return_audio_buffer(out_audio);

    // Hard Right test (1.0) via Control Input
    mixer.pans[0] = 0.0; // reset
    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::None); // master_gain
    inputs.push(DataValue::None); // aux1_in
    inputs.push(DataValue::None); // aux2_in
    inputs.push(DataValue::Audio(buf1.clone_with_pool(&mut pool)));
    // pad up to port for pan1
    for _ in 1..mixer.channels {
        inputs.push(DataValue::Audio(pool.get_audio_buffer(64, 2)));
    }
    inputs.push(DataValue::Control(1.0)); // pan1 value

    let mut out = mixer.process_buffer(inputs, 64, &mut pool, &context);
    let out_audio = out.remove(0).into_audio().unwrap();
    assert!(
        (out_audio.get(0, 0).unwrap() - 0.0).abs() < f32::EPSILON,
        "Left channel is muted"
    );
    assert!(
        (out_audio.get(0, 1).unwrap() - 0.8).abs() < f32::EPSILON,
        "Right channel stays the same"
    );
    pool.return_audio_buffer(out_audio);
}
