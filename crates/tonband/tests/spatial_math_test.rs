#![cfg(feature = "all_modules")]

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode},
    modules::spatial::{AmbisonicsEncodeNode, AtmosNode},
};

#[test]
fn test_ambisonics_encode_math() {
    let mut node = AmbisonicsEncodeNode {
        azimuth: 0.0,
        elevation: 0.0,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);

    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf = pool.get_audio_buffer(512, 1);

    in_buf.as_raw_mut()[0] = 1.0;
    batch.set(0, DataValue::Audio(in_buf), &mut pool);

    let out_batch = node.process_buffer(batch, 512, &mut pool, &ctx);
    let out_buf = out_batch.get(0).unwrap().as_audio().unwrap();

    let w = out_buf.as_raw()[0];
    let x = out_buf.as_raw()[1];
    let y = out_buf.as_raw()[2];
    let z = out_buf.as_raw()[3];

    let frac_1_sqrt_2 = core::f32::consts::FRAC_1_SQRT_2;

    assert!((w - frac_1_sqrt_2).abs() < 1e-5);
    assert!((x - 1.0).abs() < 1e-5); // Front
    assert!((y - 0.0).abs() < 1e-5); // Center
    assert!((z - 0.0).abs() < 1e-5); // Level

    // Left center (reset smoother to verify steady-state B-format impulse math)
    node.azimuth = core::f32::consts::FRAC_PI_2;
    node.elevation = 0.0;
    node.reset_impl();

    let mut batch2 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf2 = pool.get_audio_buffer(512, 1);
    in_buf2.as_raw_mut()[0] = 1.0;
    batch2.set(0, DataValue::Audio(in_buf2), &mut pool);

    let out_batch2 = node.process_buffer(batch2, 512, &mut pool, &ctx);
    let out_buf2 = out_batch2.get(0).unwrap().as_audio().unwrap();

    let w2 = out_buf2.as_raw()[0];
    let x2 = out_buf2.as_raw()[1];
    let y2 = out_buf2.as_raw()[2];
    let z2 = out_buf2.as_raw()[3];

    assert!((w2 - frac_1_sqrt_2).abs() < 1e-5);
    assert!((x2 - 0.0).abs() < 1e-5); // Not Front/Back
    assert!((y2 - 1.0).abs() < 1e-5); // Left
    assert!((z2 - 0.0).abs() < 1e-5); // Level
}

#[test]
fn test_atmos_encode_math() {
    let mut node = AtmosNode {
        x: 0.0,
        y: 0.0,
        z: 10.0,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);

    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf = pool.get_audio_buffer(512, 1);

    in_buf.as_raw_mut()[0] = 1.0;
    batch.set(0, DataValue::Audio(in_buf), &mut pool);

    let out_batch = node.process_buffer(batch, 512, &mut pool, &ctx);
    let out_buf = out_batch.get(0).unwrap().as_audio().unwrap();

    let w = out_buf.as_raw()[0];
    let x = out_buf.as_raw()[1];
    let y = out_buf.as_raw()[2];
    let z = out_buf.as_raw()[3];

    let frac_1_sqrt_2 = core::f32::consts::FRAC_1_SQRT_2;

    assert!((w - frac_1_sqrt_2).abs() < 1e-5);
    assert!((x - 0.0).abs() < 1e-5);
    assert!((y - 0.0).abs() < 1e-5);
    assert!((z - 1.0).abs() < 1e-5); // Up
}
