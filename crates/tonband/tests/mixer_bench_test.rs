#![cfg(feature = "std")]

use std::time::Instant;

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::mixer::MixerNode,
};

#[test]
fn test_mixer_basic_summing() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut mixer = MixerNode {
        channels: 2,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    mixer.set_parameter("gain0", DataValue::Control(1.0));
    mixer.set_parameter("gain1", DataValue::Control(0.5));
    mixer.set_parameter("master_gain", DataValue::Control(1.0));

    let frames = 128;
    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::None); // master_gain
    inputs.push(DataValue::None); // aux1_in
    inputs.push(DataValue::None); // aux2_in
    let mut in0 = pool.get_audio_buffer(frames, 1);
    in0.as_raw_mut().fill(0.5);
    inputs.push(DataValue::Audio(in0)); // in0

    let mut in1 = pool.get_audio_buffer(frames, 1);
    in1.as_raw_mut().fill(0.5);
    inputs.push(DataValue::Audio(in1)); // in1

    // Process multiple times to let the smoothers reach their targets
    for iter in 0..10 {
        let mut in_batch = DataBatch::new(vec![]);
        in_batch.push(DataValue::None); // master_gain
        in_batch.push(DataValue::None); // aux1_in
        in_batch.push(DataValue::None); // aux2_in
        let mut i0 = pool.get_audio_buffer(frames, 1);
        i0.as_raw_mut().fill(0.5);
        in_batch.push(DataValue::Audio(i0));
        let mut i1 = pool.get_audio_buffer(frames, 1);
        i1.as_raw_mut().fill(0.5);
        in_batch.push(DataValue::Audio(i1));

        let outputs = mixer.process_buffer(in_batch, frames, &mut pool, &context);
        if iter == 9 {
            let out = outputs.get(0).unwrap().as_audio().unwrap();
            let val = out.as_raw()[0];
            // Expect (0.5 * 1.0 * 0.707) + (0.5 * 0.5 * 0.707) = 0.5303
            assert!((val - 0.5303).abs() < 0.05, "Expected ~0.53, got {val}");
        }
    }
}

#[test]
fn bench_mixer_process() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut mixer = MixerNode {
        channels: 16,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    // Warmup
    let mut inputs = DataBatch::new(vec![]);
    for _ in 0..16 {
        inputs.push(DataValue::Audio(pool.get_audio_buffer(128, 2)));
    }
    mixer.process_buffer(inputs, 128, &mut pool, &context);

    let start = Instant::now();
    for _ in 0..1000 {
        let mut in_batch = DataBatch::new(vec![]);
        for _ in 0..16 {
            in_batch.push(DataValue::Audio(pool.get_audio_buffer(128, 2)));
        }
        mixer.process_buffer(in_batch, 128, &mut pool, &context);
    }
    let duration = start.elapsed();
    println!("Mixer 1000x128 frames (16 channels): {duration:?}");
}
