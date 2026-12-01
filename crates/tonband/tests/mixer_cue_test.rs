use tonband::{
    GraphNode,
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
    modules::mixer::MixerNode,
};

#[test]
fn test_mixer_cue_routing() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);
    let mut mixer = MixerNode::default();

    let frames = 128;
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    for f in 0..frames {
        input_buf.set(f, 0, 1.0).unwrap();
    }

    // Test 1: Cued = false
    // Should route to out, NOT cue_out
    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::None); // master_gain
    inputs.push(DataValue::None); // aux1_in
    inputs.push(DataValue::None); // aux2_in
    inputs.push(DataValue::Audio(input_buf.clone_with_pool(&mut pool)));

    mixer.mutes_f32[0] = 0.0;
    mixer.gains[0] = 1.0;
    mixer.cued_f32[0] = 0.0;
    mixer.gain_smoothers[0].current = 1.0;
    mixer.master_gain_smoother.current = 1.0;

    let outputs = mixer.process_buffer(inputs, frames, &mut pool, &context);

    let out_audio = outputs.get(0).unwrap().as_audio().unwrap();
    let cue_audio = outputs.get(3).unwrap().as_audio().unwrap();

    let out_val = out_audio.get(64, 0).unwrap();
    let cue_val = cue_audio.get(64, 0).unwrap();
    println!("Test 1: out_val = {out_val}, cue_val = {cue_val}");
    assert!(out_val > 0.01, "Expected signal in main out when not cued");
    assert!(
        cue_val.abs() < 1e-5,
        "Expected silence in cue out when not cued"
    );

    // Test 2: Cued = true
    // Should route to cue_out, NOT out
    let mut inputs2 = DataBatch::new(Vec::default());
    inputs2.push(DataValue::None);
    inputs2.push(DataValue::None);
    inputs2.push(DataValue::None);
    inputs2.push(DataValue::Audio(input_buf));

    mixer.cued_f32[0] = 1.0;

    let outputs2 = mixer.process_buffer(inputs2, frames, &mut pool, &context);

    let out_audio2 = outputs2.get(0).unwrap().as_audio().unwrap();
    let cue_audio2 = outputs2.get(3).unwrap().as_audio().unwrap();

    let out_val2 = out_audio2.get(64, 0).unwrap();
    let cue_val2 = cue_audio2.get(64, 0).unwrap();
    println!("Test 2: out_val2 = {out_val2}, cue_val2 = {cue_val2}");
    assert!(
        out_val2.abs() < 1e-5,
        "Expected silence in main out when cued"
    );
    assert!(cue_val2 > 0.01, "Expected signal in cue out when cued");
}
