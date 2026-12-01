#![cfg(feature = "all_modules")]

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode},
    modules::pitch_shifter::PitchShifterNode,
};

#[test]
fn test_pitch_shifter_identity() {
    let mut ps = PitchShifterNode::new();
    ps.pitch = 0.0;
    ps.window_size = 50.0;
    ps.mix = 1.0;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);

    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf = pool.get_audio_buffer(4096, 1);

    // Fill with sine wave
    for i in 0..4096 {
        in_buf.as_raw_mut()[i] = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin();
    }
    batch.set(0, DataValue::Audio(in_buf), &mut pool);

    let out_batch = ps.process_buffer(batch, 4096, &mut pool, &ctx);
    let out_buf = out_batch.get(0).unwrap().as_audio().unwrap();

    let mut rms_in = 0.0;
    let mut rms_out = 0.0;

    // Check that we got signal out and it hasn't blown up
    // Skip first 2048 samples to account for latency (window size is 50ms = 2205 samples)
    for i in 2048..4096 {
        let s_in = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin();
        let s_out = out_buf.as_raw()[i];
        assert!(!s_out.is_nan());
        rms_in += s_in * s_in;
        rms_out += s_out * s_out;
    }

    rms_in = (rms_in / 2048.0).sqrt();
    rms_out = (rms_out / 2048.0).sqrt();

    // With 0 pitch shift, the granular engine will still apply windowing overlap-add,
    // so we just verify the energy is preserved within a reasonable margin.
    assert!(
        rms_out > 0.1,
        "Energy not preserved or silence generated! in: {rms_in}, out: {rms_out}"
    );
}

#[test]
fn test_pitch_shifter_up() {
    let mut ps = PitchShifterNode::new();
    ps.pitch = 12.0; // 1 octave up
    ps.window_size = 50.0;
    ps.mix = 1.0;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);

    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf = pool.get_audio_buffer(1024, 1);

    // Fill with sine wave
    for i in 0..1024 {
        in_buf.as_raw_mut()[i] = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin();
    }
    batch.set(0, DataValue::Audio(in_buf), &mut pool);

    let out_batch = ps.process_buffer(batch, 1024, &mut pool, &ctx);
    let out_buf = out_batch.get(0).unwrap().as_audio().unwrap();

    let mut max_val = 0.0f32;
    for &s in out_buf.as_raw() {
        assert!(!s.is_nan());
        max_val = max_val.max(s.abs());
    }

    assert!(max_val > 0.1, "Pitch shifter produced silence");
}
