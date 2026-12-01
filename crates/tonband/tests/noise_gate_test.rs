#![cfg(feature = "all_modules")]

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode},
    modules::{noise::NoiseNode, noise_gate::NoiseGateNode},
};

#[test]
fn test_noise_gate_hysteresis() {
    let mut gate = NoiseGateNode {
        threshold: -20.0,
        hysteresis: 4.0,
        attack: 1.0,
        release: 10.0,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);

    // Test opening
    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf = pool.get_audio_buffer(512, 1);

    // Above open threshold
    let high_amp = tonband::fast_math::db_to_linear(-19.0);
    for i in 0..512 {
        in_buf.as_raw_mut()[i] = high_amp;
    }
    batch.set(0, DataValue::Audio(in_buf), &mut pool);

    let out_batch = gate.process_buffer(batch, 512, &mut pool, &ctx);
    let out_buf = out_batch.get(0).unwrap().as_audio().unwrap();

    // The gate should be opening or open
    assert!(out_buf.as_raw()[511] > 0.0);

    // Now drop amplitude to between return_threshold and threshold
    let mut batch2 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf2 = pool.get_audio_buffer(512, 1);

    let mid_amp = tonband::fast_math::db_to_linear(-22.0);
    for i in 0..512 {
        in_buf2.as_raw_mut()[i] = mid_amp;
    }
    batch2.set(0, DataValue::Audio(in_buf2), &mut pool);

    let out_batch2 = gate.process_buffer(batch2, 512, &mut pool, &ctx);
    let out_buf2 = out_batch2.get(0).unwrap().as_audio().unwrap();

    // Hysteresis means it should stay open!
    assert!(out_buf2.as_raw()[511] > mid_amp * 0.9);

    // Now drop below return_threshold
    let mut batch3 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf3 = pool.get_audio_buffer(512, 1);

    let low_amp = tonband::fast_math::db_to_linear(-26.0);
    for i in 0..512 {
        in_buf3.as_raw_mut()[i] = low_amp;
    }
    batch3.set(0, DataValue::Audio(in_buf3), &mut pool);

    let out_batch3 = gate.process_buffer(batch3, 512, &mut pool, &ctx);
    out_batch3.get(0).unwrap().as_audio().unwrap();

    // Process a few more blocks to let the hold/release finish
    for _ in 0..12 {
        let mut b = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut i_buf = pool.get_audio_buffer(512, 1);
        for i in 0..512 {
            i_buf.as_raw_mut()[i] = low_amp;
        }
        b.set(0, DataValue::Audio(i_buf), &mut pool);
        let o = gate.process_buffer(b, 512, &mut pool, &ctx);
        let out = o.get(0).unwrap().as_audio().unwrap();

        // At the end it should be closed (silence)
        if out.as_raw()[511] < 1e-4 {
            return;
        }
    }
    panic!("Gate failed to close after release time");
}

#[test]
fn test_noise_spectral_energy() {
    let mut noise = NoiseNode::default();
    noise.color = 0.0; // White

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);

    let batch = DataBatch::with_capacity_and_pool(0, &mut pool);
    let out_batch = noise.process_buffer(batch, 512, &mut pool, &ctx);
    let out_buf = out_batch.get(0).unwrap().as_audio().unwrap();

    let mut rms = 0.0;
    for &s in out_buf.as_raw() {
        assert!(!s.is_nan());
        rms += s * s;
    }
    rms = (rms / 512.0).sqrt();

    assert!(rms > 0.05, "Noise too quiet or silent");
    assert!(rms < 1.0, "Noise too loud");
}
