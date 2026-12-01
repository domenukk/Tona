use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

/// Helper to create a linear-phase EQ input batch.
fn make_batch(audio: crate::AudioBuffer, params: EqBandParams) -> DataBatch {
    let p = params.to_snapshot();
    DataBatch::new(alloc::vec![
        DataValue::Audio(audio),
        DataValue::Control(p[0]),
        DataValue::Control(p[1]),
        DataValue::Control(p[2]),
        DataValue::Control(p[3]),
        DataValue::Control(p[4]),
        DataValue::Control(p[5]),
        DataValue::Control(p[6]),
        DataValue::Control(p[7]),
        DataValue::Control(p[8]),
        DataValue::Control(p[9]),
    ])
}

/// Neutral settings (all gains 0 dB) should pass signal through unchanged
/// after the FIR latency has been flushed.
#[test]
fn test_neutral_passthrough() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = LinearPhaseEqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Process a longer buffer to flush through FIR latency
    let frames = FIR_TAPS + 512;
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    let raw = in_buf.as_raw_mut();
    for (i, sample) in raw.iter_mut().enumerate() {
        *sample = (i as f32 / frames as f32 * core::f32::consts::TAU * 5.0).sin() * 0.5;
    }

    // Keep copy for comparison (with FIR_CENTRE offset)
    let input_copy: Vec<f32> = raw.to_vec();

    let batch = make_batch(
        in_buf,
        EqBandParams::from_snapshot(&[100.0, 0.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0]),
    );
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let out_raw = out_buf.as_raw();
    // After FIR_CENTRE samples, output should match input delayed by FIR_CENTRE
    for i in FIR_CENTRE..frames {
        let expected = input_copy[i - FIR_CENTRE];
        let got = out_raw[i];
        assert!(
            (got - expected).abs() < 0.01,
            "Neutral EQ should pass through (delayed), sample {i}: expected={expected:.4}, got={got:.4}"
        );
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Low shelf boost should increase DC-like energy.
#[test]
fn test_low_shelf_boost_increases_low_energy() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let frames = FIR_TAPS + 512;

    // Neutral pass
    let mut node_neutral = LinearPhaseEqNode::default();
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    in_buf.as_raw_mut().fill(0.5);
    let batch = make_batch(
        in_buf,
        EqBandParams::from_snapshot(&[100.0, 0.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0]),
    );
    let out = node_neutral.process_buffer(batch, frames, &mut pool, &ctx);
    let neutral_energy: f32 = match out.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().iter().skip(FIR_CENTRE).map(|s| s * s).sum(),
        _ => panic!("Expected audio buffer"),
    };

    // Boosted pass
    let mut node_boosted = LinearPhaseEqNode::default();
    let mut in_buf2 = pool.get_audio_buffer(frames, 1);
    in_buf2.as_raw_mut().fill(0.5);
    let batch2 = make_batch(
        in_buf2,
        EqBandParams::from_snapshot(&[100.0, 12.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0]),
    );
    let out2 = node_boosted.process_buffer(batch2, frames, &mut pool, &ctx);
    let boosted_energy: f32 = match out2.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().iter().skip(FIR_CENTRE).map(|s| s * s).sum(),
        _ => panic!("Expected audio buffer"),
    };

    assert!(
        boosted_energy > neutral_energy,
        "Low shelf +12dB should boost DC-like signal: neutral={neutral_energy:.4}, boosted={boosted_energy:.4}"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Kernel symmetry — the FIR kernel must be symmetric for linear phase.
#[test]
fn test_kernel_is_symmetric() {
    let kernel = LinearPhaseEqNode::build_kernel(
        EqBandParams::from_snapshot(&[
            200.0, 6.0, 1000.0, -3.0, 2.0, 4000.0, 3.0, 1.0, 8000.0, -6.0,
        ]),
        44100.0,
    );
    assert_eq!(kernel.len(), FIR_TAPS);

    for i in 0..FIR_CENTRE {
        let diff = (kernel[i] - kernel[FIR_TAPS - 1 - i]).abs();
        assert!(
            diff < 1e-6,
            "Kernel should be symmetric: kernel[{i}]={}, kernel[{}]={}",
            kernel[i],
            FIR_TAPS - 1 - i,
            kernel[FIR_TAPS - 1 - i]
        );
    }
}

/// All output samples must be finite even with extreme gain settings.
#[test]
fn test_extreme_gains_produce_finite_output() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = LinearPhaseEqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let frames = 512;
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32 / frames as f32 * core::f32::consts::TAU * 5.0).sin();
    }

    let batch = make_batch(
        in_buf,
        EqBandParams::from_snapshot(&[
            80.0, 24.0, 500.0, -24.0, 10.0, 3000.0, 24.0, 0.1, 15000.0, -24.0,
        ]),
    );
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    for (i, &s) in out_buf.as_raw().iter().enumerate() {
        assert!(s.is_finite(), "Output sample {i} should be finite, got {s}");
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Zero-frame processing should not panic.
#[test]
fn test_zero_frames_no_panic() {
    let mut node = LinearPhaseEqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let in_buf = pool.get_audio_buffer_zeroed(0, 1);
    let batch = make_batch(
        in_buf,
        EqBandParams::from_snapshot(&[100.0, 0.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0]),
    );
    node.process_buffer(batch, 0, &mut pool, &ctx);
}

/// Reset clears history state.
#[test]
fn test_reset_clears_state() {
    let mut node = LinearPhaseEqNode::default();
    node.history[0][0] = 42.0;
    node.rev_history[0][0] = -17.0;
    node.write_pos[0] = 10;

    node.reset_impl();

    for hist in &node.history {
        for &s in hist {
            assert_eq!(s, 0.0, "History should be zeroed after reset");
        }
    }
    for rev in &node.rev_history {
        for &s in rev {
            assert_eq!(s, 0.0, "Reverse history should be zeroed after reset");
        }
    }
    for &pos in &node.write_pos {
        assert_eq!(pos, 0, "Write position should be zeroed after reset");
    }
}

/// Stereo processing should produce finite output with correct sample count.
#[test]
fn test_stereo_processing() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = LinearPhaseEqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let frames = 256;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    let raw = in_buf.as_raw_mut();
    for i in 0..frames {
        raw[i * 2] = 0.3;
        raw[i * 2 + 1] = -0.3;
    }

    let batch = make_batch(
        in_buf,
        EqBandParams::from_snapshot(&[
            200.0, 6.0, 1000.0, -3.0, 2.0, 4000.0, 0.0, 1.0, 8000.0, -6.0,
        ]),
    );
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw_out = out_buf.as_raw();
    assert_eq!(
        raw_out.len(),
        frames * 2,
        "Output should have {frames}×2 samples"
    );
    for (i, &s) in raw_out.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Stereo linear-phase EQ output sample {i} is not finite: {s}"
        );
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Default node definition should have correct name.
#[test]
fn test_definition_name() {
    let node = LinearPhaseEqNode::default();
    assert_eq!(node.definition().name, "LinearPhaseEq");
}
