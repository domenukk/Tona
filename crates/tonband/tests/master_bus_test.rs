#![cfg(all(test, feature = "super-nodes", feature = "all_modules"))]
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::master_bus::MasterBusNode,
};

#[test]
fn test_master_bus_limiter_brickwall() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut master_bus = MasterBusNode::default();

    // Set EQ gain super high to force clipping
    master_bus.set_parameter("eq_peak1_gain", DataValue::Control(24.0));
    master_bus.set_parameter("eq_peak2_gain", DataValue::Control(24.0));

    // Set Limiter Ceiling
    master_bus.set_parameter("limiter_ceiling", DataValue::Control(-0.1));

    let mut buf = pool.get_audio_buffer(64, 2);
    // Fill buffer with 1.0 (0 dBFS)
    for i in 0..64 {
        buf.set(i, 0, 1.0).unwrap();
        buf.set(i, 1, 1.0).unwrap();
    }

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Audio(buf.clone_with_pool(&mut pool)));

    let mut out = master_bus.process_buffer(inputs, 64, &mut pool, &context);
    let out_audio = out.pop().unwrap().into_audio().unwrap();

    // The lookahead limiter should catch extreme peaks and limit them to -0.1 dB (`~0.988`).
    let limit_linear = 10f32.powf(-0.1 / 20.0);

    for i in 0..64 {
        let l = out_audio.get(i, 0).unwrap();
        let r = out_audio.get(i, 1).unwrap();

        assert!(
            l.abs() <= limit_linear + 0.05,
            "Left channel exceeded limiter ceiling: {} > {}",
            l.abs(),
            limit_linear
        );
        assert!(
            r.abs() <= limit_linear + 0.05,
            "Right channel exceeded limiter ceiling: {} > {}",
            r.abs(),
            limit_linear
        );
    }

    pool.return_audio_buffer(out_audio);
}

#[test]
fn test_master_bus_compressor_sidechain() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut master_bus = MasterBusNode::default();

    // Set Aggressive Compression
    master_bus.set_parameter("comp_thresh", DataValue::Control(-40.0));
    master_bus.set_parameter("comp_ratio", DataValue::Control(20.0));
    master_bus.set_parameter("comp_attack", DataValue::Control(0.1));

    let mut mix_buf = pool.get_audio_buffer(256, 2);
    let mut sc_buf = pool.get_audio_buffer(256, 2);

    // Mix is constant 0.5 amplitude
    for i in 0..256 {
        mix_buf.set(i, 0, 0.5).unwrap();
        mix_buf.set(i, 1, 0.5).unwrap();
    }

    // Sidechain is a loud pulse at the start
    for i in 0..32 {
        sc_buf.set(i, 0, 1.0).unwrap();
        sc_buf.set(i, 1, 1.0).unwrap();
    }

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Audio(mix_buf));
    inputs.push(DataValue::Audio(sc_buf));

    let mut out = master_bus.process_buffer(inputs, 256, &mut pool, &context);
    let out_audio = out.pop().unwrap().into_audio().unwrap();

    // Because of the loud sidechain pulse, the constant 0.5 mix should be pushed down (ducked).
    let val_start = out_audio.get(31, 0).unwrap().abs();

    // The signal at the end should be higher (recovering) than during the heavy sidechain compression
    // Assert that the level dipped below 0.5.
    assert!(
        val_start < 0.2,
        "Compression did not duck the signal enough (val = {val_start})"
    );

    pool.return_audio_buffer(out_audio);
}
