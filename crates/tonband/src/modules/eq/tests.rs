use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

fn make_eq_batch(in_buf: crate::AudioBuffer, params: [f32; 10]) -> DataBatch {
    let mut inputs = Vec::with_capacity(11);
    inputs.push(DataValue::Audio(in_buf));
    for p in params {
        inputs.push(DataValue::Control(p));
    }
    DataBatch::new(inputs)
}

#[test]
fn test_eq_dsp_comprehensive() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Test basic parameters and that the EQ doesn't crash on high inputs
    let mut in_buf = pool.get_audio_buffer(1024, 1);
    in_buf.as_raw_mut().fill(1.0); // DC offset

    let batch = make_eq_batch(
        in_buf,
        [100.0, -12.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    );
    let out = node.process_buffer(batch, 1024, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    let raw = out_buf.as_raw();
    assert_ne!(raw.len(), 0);
    assert_eq!(raw.len(), 1024);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_eq_neutral_params() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(1024, 1);
    in_buf.as_raw_mut().fill(0.5); // Constant DC

    let batch = make_eq_batch(
        in_buf,
        [
            100.0, 0.0, 1000.0, 0.0, 0.707, 5000.0, 0.0, 0.707, 10000.0, 0.0,
        ],
    );
    let out = node.process_buffer(batch, 1024, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    let raw = out_buf.as_raw();
    assert_ne!(raw.len(), 0);
    for val in raw.iter().take(10) {
        assert!(val.is_finite());
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_eq_zero_q_does_not_produce_infinity() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut().fill(1.0);

    let batch = make_eq_batch(
        in_buf,
        [100.0, 6.0, 1000.0, 6.0, 0.0, 5000.0, 6.0, 0.0, 10000.0, 0.0],
    );
    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    let raw = out_buf.as_raw();
    for (i, val) in raw.iter().enumerate() {
        assert!(val.is_finite(), "Output sample {i} is not finite: {val}");
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_eq_default_values() {
    let node = EqNode::default();
    assert_eq!(node.low_freq, 100.0);
    assert_eq!(node.low_gain, 0.0);
    assert_eq!(node.peak1_freq, 500.0);
    assert_eq!(node.peak1_gain, 0.0);
    assert_eq!(node.peak1_q, 1.0);
    assert_eq!(node.peak2_freq, 2000.0);
    assert_eq!(node.peak2_gain, 0.0);
    assert_eq!(node.peak2_q, 1.0);
    assert_eq!(node.high_freq, 5000.0);
    assert_eq!(node.high_gain, 0.0);
}

#[test]
fn test_eq_reset_clears_state() {
    let mut node = EqNode::default();
    node.state.push(Df2tBiquadState { s1: 1.0, s2: 2.0 });
    node.state.push(Df2tBiquadState { s1: 3.0, s2: 4.0 });
    node.reset_impl();
    for s in &node.state {
        assert!(
            s.s1.abs() < 1e-12,
            "s1 should be zero after reset, got {}",
            s.s1
        );
        assert!(
            s.s2.abs() < 1e-12,
            "s2 should be zero after reset, got {}",
            s.s2
        );
    }
}

/// Verify that a strong low-shelf boost actually increases low-frequency
/// (DC-ish) energy compared to the neutral case.
#[test]
fn test_eq_low_shelf_boost_increases_energy() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let frames = 512;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut node_neutral = EqNode::default();
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    in_buf.as_raw_mut().fill(0.5);
    let batch1 = make_eq_batch(
        in_buf,
        [100.0, 0.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0],
    );
    let out_neutral = node_neutral.process_buffer(batch1, frames, &mut pool, &ctx);
    let neutral_energy: f32 = match out_neutral.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().iter().map(|s| s * s).sum(),
        _ => panic!("Expected audio buffer"),
    };

    let mut node_boosted = EqNode::default();
    let mut in_buf2 = pool.get_audio_buffer(frames, 1);
    in_buf2.as_raw_mut().fill(0.5);
    let batch2 = make_eq_batch(
        in_buf2,
        [100.0, 12.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0],
    );
    let out_boosted = node_boosted.process_buffer(batch2, frames, &mut pool, &ctx);
    let boosted_energy: f32 = match out_boosted.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().iter().map(|s| s * s).sum(),
        _ => panic!("Expected audio buffer"),
    };

    assert!(
        boosted_energy > neutral_energy,
        "Low shelf +12dB should increase DC energy: neutral={neutral_energy:.4}, boosted={boosted_energy:.4}"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Verify that stereo processing produces two-channel output with all
/// samples finite.
#[test]
fn test_eq_stereo_processing() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let frames = 256;
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(frames, 2);
    let raw = in_buf.as_raw_mut();
    for i in 0..frames {
        raw[i * 2] = 0.3;
        raw[i * 2 + 1] = -0.3;
    }

    let batch = make_eq_batch(
        in_buf,
        [
            200.0, 6.0, 1000.0, -3.0, 2.0, 4000.0, 0.0, 1.0, 8000.0, -6.0,
        ],
    );
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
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
            "Stereo EQ output sample {i} is not finite: {s}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Verify that extreme gain values (±24dB on all bands simultaneously)
/// produce finite output without NaN or infinity.
#[test]
fn test_eq_extreme_gains_produce_finite_output() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let frames = 128;
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(frames, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32 / frames as f32 * core::f32::consts::TAU * 5.0).sin();
    }

    let batch = make_eq_batch(
        in_buf,
        [
            80.0, 24.0, 500.0, -24.0, 10.0, 3000.0, 24.0, 0.1, 15000.0, -24.0,
        ],
    );
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    for (i, &s) in out_buf.as_raw().iter().enumerate() {
        assert!(
            s.is_finite(),
            "Extreme gain EQ output sample {i} is not finite: {s}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Verify that the EQ resets SVF state without changing parameter values.
#[test]
fn test_eq_reset_preserves_parameters() {
    let mut node = EqNode {
        low_freq: 200.0,
        low_gain: 6.0,
        peak1_freq: 800.0,
        peak1_gain: -3.0,
        peak1_q: 2.5,
        ..EqNode::default()
    };

    for s in &mut node.state {
        s.s1 = 42.0;
        s.s2 = -17.0;
    }
    node.reset_impl();

    assert_eq!(node.low_freq, 200.0);
    assert_eq!(node.low_gain, 6.0);
    assert_eq!(node.peak1_freq, 800.0);
    assert_eq!(node.peak1_gain, -3.0);
    assert_eq!(node.peak1_q, 2.5);
    for s in &node.state {
        assert!(s.s1.abs() < 1e-12);
        assert!(s.s2.abs() < 1e-12);
    }
}

#[test]
fn test_eq_biquad_state_settled_threshold() {
    assert!(is_biquad_state_settled(&Df2tBiquadState {
        s1: 0.0,
        s2: 0.0
    }));
    assert!(is_biquad_state_settled(&Df2tBiquadState {
        s1: 5.0e-10,
        s2: -5.0e-10
    }));
    assert!(!is_biquad_state_settled(&Df2tBiquadState {
        s1: 1.0e-9,
        s2: 0.0
    }));
    assert!(!is_biquad_state_settled(&Df2tBiquadState {
        s1: 0.0,
        s2: -2.0e-9
    }));
}

/// Verify that high sample rate (96kHz) doesn't cause numerical issues.
#[test]
fn test_eq_high_sample_rate() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let frames = 256;
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 96000.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(frames, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32 / frames as f32 * core::f32::consts::TAU * 10.0).sin() * 0.5;
    }

    let batch = make_eq_batch(
        in_buf,
        [100.0, 6.0, 1000.0, 3.0, 1.4, 4000.0, -3.0, 0.5, 8000.0, 6.0],
    );
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    for (i, &s) in out_buf.as_raw().iter().enumerate() {
        assert!(
            s.is_finite(),
            "96kHz EQ output sample {i} is not finite: {s}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

fn run_eq_block_render(
    sample_rate: f32,
    high_freq: f32,
    high_gain: f32,
    seconds: f32,
) -> (f32, f32, f32, bool) {
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: f64::from(sample_rate),
        ..ProcessContext::default()
    };
    let block = 128usize;
    let total = (sample_rate * seconds) as usize;
    let dp1 = core::f32::consts::TAU * 1000.0 / sample_rate;
    let dp2 = core::f32::consts::TAU * 5000.0 / sample_rate;
    let mut ph1 = 0.0f32;
    let mut ph2 = 0.0f32;
    let mut peak = 0.0f32;
    let mut max_delta = 0.0f32;
    let mut prev = 0.0f32;
    let mut all_finite = true;
    let mut final_sq = 0.0f64;
    let mut final_n = 0usize;
    let mut done = 0usize;
    while done < total {
        let frames = block.min(total - done);
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        {
            let raw = in_buf.as_raw_mut();
            for s in raw.iter_mut() {
                *s = 0.3 * ph1.sin() + 0.3 * ph2.sin();
                ph1 += dp1;
                ph2 += dp2;
            }
        }
        let inputs = vec![
            DataValue::Audio(in_buf),
            DataValue::Control(100.0),     // low_freq
            DataValue::Control(0.0),       // low_gain
            DataValue::Control(500.0),     // peak1_freq
            DataValue::Control(0.0),       // peak1_gain
            DataValue::Control(1.0),       // peak1_q
            DataValue::Control(2000.0),    // peak2_freq
            DataValue::Control(0.0),       // peak2_gain
            DataValue::Control(1.0),       // peak2_q
            DataValue::Control(high_freq), // high_freq
            DataValue::Control(high_gain), // high_gain
        ];
        let out = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        let raw = out_buf.as_raw();
        let is_final = done + frames >= total;
        for &s in raw {
            if !s.is_finite() {
                all_finite = false;
            }
            peak = peak.max(s.abs());
            let d = (s - prev).abs();
            if d > max_delta {
                max_delta = d;
            }
            prev = s;
            if is_final {
                final_sq += f64::from(s) * f64::from(s);
                final_n += 1;
            }
        }
        done += frames;
    }
    let final_rms = if final_n > 0 {
        (final_sq / final_n as f64).sqrt() as f32
    } else {
        0.0
    };
    (peak, final_rms, max_delta, all_finite)
}

#[test]
fn test_eq_high_shelf_above_nyquist_is_stable() {
    for &sr in &[44_100.0_f32, 48_000.0, 96_000.0] {
        assert_eq!(
            12_000.0_f32.min(MAX_FREQ_NYQUIST_FRACTION * sr),
            12_000.0,
            "clamp must be a no-op for a 12 kHz shelf at {sr} Hz"
        );
    }

    for &sr in &[16_000.0_f32, 22_050.0] {
        let (peak, final_rms, max_delta, all_finite) = run_eq_block_render(sr, 12_000.0, 6.0, 0.5);
        assert!(all_finite, "sr={sr}: output must be finite (no NaN/Inf)");
        assert!(
            final_rms > 1e-4,
            "sr={sr}: EQ collapsed to silence (final-window RMS {final_rms})"
        );
        assert!(
            peak <= 1.5,
            "sr={sr}: EQ output overshoots/diverges (peak {peak})"
        );
        assert!(
            max_delta < 1.5,
            "sr={sr}: click detected (max |delta| {max_delta})"
        );
    }

    let (peak48, rms48, delta48, finite48) = run_eq_block_render(48_000.0, 12_000.0, 6.0, 0.5);
    assert!(finite48, "48k: output must be finite");
    assert!(rms48 > 1e-4, "48k: output must not collapse (RMS {rms48})");
    assert!(
        peak48 <= 1.5,
        "48k: output must stay bounded (peak {peak48})"
    );
    assert!(delta48 < 1.5, "48k: no click (max |delta| {delta48})");
}

#[test]
fn test_eq_negative_and_zero_freq_is_stable() {
    for &sr in &[44_100.0_f32, 48_000.0, 96_000.0] {
        for &bad_freq in &[-500.0_f32, 0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let (peak, final_rms, max_delta, all_finite) =
                run_eq_block_render(sr, bad_freq, 6.0, 0.5);
            assert!(
                all_finite,
                "sr={sr} freq={bad_freq}: output must be finite (no NaN/Inf)"
            );
            assert!(
                final_rms > 1e-4,
                "sr={sr} freq={bad_freq}: EQ collapsed to silence (final-window RMS {final_rms})"
            );
            assert!(
                peak <= 1.5,
                "sr={sr} freq={bad_freq}: EQ output overshoots/diverges (peak {peak})"
            );
            assert!(
                max_delta < 1.5,
                "sr={sr} freq={bad_freq}: click detected (max |delta| {max_delta})"
            );
        }
    }
}

#[test]
fn test_eq_audio_rate_mid1_freq_preserves_low_gain_smoothing_and_short_buffer_safety() {
    fn make_mod_inputs(
        in_b: crate::graph::AudioBuffer,
        mod_b: &crate::graph::AudioBuffer,
        low_g: f32,
    ) -> EqNodeInputs<'_> {
        EqNodeInputs {
            r#in: Some(in_b),
            low_freq: crate::graph::Param::constant(100.0),
            low_gain: crate::graph::Param::constant(low_g),
            peak1_freq: crate::graph::Param::from_audio_buffer(mod_b),
            peak1_gain: crate::graph::Param::constant(3.0),
            peak1_q: crate::graph::Param::constant(1.0),
            peak2_freq: crate::graph::Param::constant(2000.0),
            peak2_gain: crate::graph::Param::constant(0.0),
            peak2_q: crate::graph::Param::constant(1.0),
            high_freq: crate::graph::Param::constant(5000.0),
            high_gain: crate::graph::Param::constant(0.0),
            bypass: crate::graph::Param::constant(0.0),
            low_q: crate::graph::Param::constant(SHELF_Q),
            high_q: crate::graph::Param::constant(SHELF_Q),
            low_shape: crate::graph::Param::constant(EqBandShape::LowShelf.to_index() as f32),
            peak1_shape: crate::graph::Param::constant(EqBandShape::Bell.to_index() as f32),
            peak2_shape: crate::graph::Param::constant(EqBandShape::Bell.to_index() as f32),
            high_shape: crate::graph::Param::constant(EqBandShape::HighShelf.to_index() as f32),
            _marker: core::marker::PhantomData,
        }
    }

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let frames = 64;
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut in_buf1 = pool.get_audio_buffer(frames, 1);
    in_buf1.as_raw_mut().fill(0.5);
    let mut init_inputs: Vec<DataValue> = (0..11).map(|_| DataValue::Control(0.0)).collect();
    init_inputs[0] = DataValue::Audio(in_buf1);
    init_inputs[1] = DataValue::Control(100.0);
    init_inputs[3] = DataValue::Control(500.0);
    init_inputs[5] = DataValue::Control(1.0);
    init_inputs[6] = DataValue::Control(2000.0);
    init_inputs[8] = DataValue::Control(1.0);
    init_inputs[9] = DataValue::Control(5000.0);
    node.process_buffer(DataBatch::new(init_inputs), frames, &mut pool, &ctx);
    assert!((node.low_gain_smoother.current_value - 0.0).abs() < 1e-5);

    let mut in_buf2 = pool.get_audio_buffer(frames, 1);
    in_buf2.as_raw_mut().fill(0.5);
    let mut mod_freq_buf = pool.get_audio_buffer(frames, 1);
    for (i, s) in mod_freq_buf.as_raw_mut().iter_mut().enumerate() {
        *s = 500.0 + (i as f32) * 5.0;
    }
    let mut out_batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    node.process(
        make_mod_inputs(in_buf2, &mod_freq_buf, 24.0),
        &mut EqNodeOutputsWriter {
            batch: &mut out_batch,
            port_0_idx: 0,
        },
        frames,
        &mut pool,
        &ctx,
    );
    let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
        panic!("Expected audio buffer");
    };
    assert!(out_buf.as_raw().iter().all(|s| s.is_finite()));
    assert!(
        node.low_gain_smoother.current_value > 0.5 && node.low_gain_smoother.current_value < 23.5,
        "Constant low_gain smoother must advance during audio-rate mid1_freq modulation, got {}",
        node.low_gain_smoother.current_value
    );

    let mut short_in = pool.get_audio_buffer(16, 1);
    short_in.as_raw_mut().fill(0.25);
    let mut short_mod = pool.get_audio_buffer(16, 1);
    short_mod.as_raw_mut().fill(600.0);
    let mut short_out_batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    node.process(
        make_mod_inputs(short_in, &short_mod, 12.0),
        &mut EqNodeOutputsWriter {
            batch: &mut short_out_batch,
            port_0_idx: 0,
        },
        frames,
        &mut pool,
        &ctx,
    );
    let Some(DataValue::Audio(short_out_buf)) = short_out_batch.get(0) else {
        panic!("Expected short audio buffer");
    };
    assert_eq!(short_out_buf.as_raw().len(), frames);
    assert!(short_out_buf.as_raw().iter().all(|s| s.is_finite()));

    crate::buffer_pool::set_allow_pool_expansion(false);
}

fn measure_sine_gain_db(freq_hz: f32, params: [f32; 10]) -> f32 {
    let sr = 44_100.0_f32;
    let total_frames = 4096usize;
    let settle_frames = 2048usize;
    let mut node = EqNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: f64::from(sr),
        ..ProcessContext::default()
    };

    let block = 128usize;
    let mut done = 0usize;
    let mut in_sq = 0.0f64;
    let mut out_sq = 0.0f64;
    while done < total_frames {
        let frames = block.min(total_frames - done);
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
            let t = (done + i) as f32 / sr;
            let v = (core::f32::consts::TAU * freq_hz * t).sin() * 0.5;
            *s = v;
            if done + i >= settle_frames {
                in_sq += f64::from(v) * f64::from(v);
            }
        }
        let batch = make_eq_batch(in_buf, params);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        for (i, &s) in out_buf.as_raw().iter().enumerate() {
            if done + i >= settle_frames {
                out_sq += f64::from(s) * f64::from(s);
            }
        }
        done += frames;
    }
    let ratio = (out_sq / in_sq.max(1e-18)).sqrt();
    20.0 * (ratio as f32).log10()
}

#[test]
fn test_eq_cytomic_shelves_are_monotonic_without_phase_cancellation() {
    // 1. Low-shelf cut (-6 dB at 250 Hz) must attenuate 250 Hz by ~ -3 dB (never boost!)
    let low_cut_params = [250.0, -6.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0];
    let gain_60 = measure_sine_gain_db(60.0, low_cut_params);
    let gain_250 = measure_sine_gain_db(250.0, low_cut_params);
    let gain_2000 = measure_sine_gain_db(2000.0, low_cut_params);
    assert!(
        (gain_60 - (-6.0)).abs() < 0.6,
        "60 Hz should be near -6 dB under low-shelf cut, got {gain_60:.2} dB"
    );
    assert!(
        (gain_250 - (-3.0)).abs() < 0.5,
        "250 Hz shelf corner should be near half-dB (-3 dB) without resonant boost, got {gain_250:.2} dB"
    );
    assert!(
        gain_2000.abs() < 0.2,
        "2000 Hz passband should be ~0 dB, got {gain_2000:.2} dB"
    );

    // 2. High-shelf boost (+6 dB at 5000 Hz) must monotonically boost 3500 Hz and 5000 Hz (never scoop!)
    let high_boost_params = [100.0, 0.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 6.0];
    let gain_500 = measure_sine_gain_db(500.0, high_boost_params);
    let gain_3500 = measure_sine_gain_db(3500.0, high_boost_params);
    let gain_5000 = measure_sine_gain_db(5000.0, high_boost_params);
    let gain_12000 = measure_sine_gain_db(12000.0, high_boost_params);
    assert!(
        gain_500 >= -0.05,
        "500 Hz must not dip under high-shelf boost, got {gain_500:.2} dB"
    );
    assert!(
        gain_3500 > 0.5,
        "3500 Hz must not phase-cancel/scoop under +6 dB 5 kHz high-shelf boost, got {gain_3500:.2} dB"
    );
    assert!(
        (gain_5000 - 3.0).abs() < 0.6,
        "5000 Hz shelf corner should be near +3 dB, got {gain_5000:.2} dB"
    );
    assert!(
        (gain_12000 - 6.0).abs() < 0.8,
        "12000 Hz should approach +6 dB, got {gain_12000:.2} dB"
    );
}

#[test]
fn test_eq_all_six_band_shapes_and_shelf_q_dsp() {
    fn measure_full_eq_gain_db(freq_hz: f32, full_params: [f32; 17]) -> f32 {
        let sr = 44_100.0_f32;
        let total_frames = 4096usize;
        let settle_frames = 2048usize;
        let mut node = EqNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: f64::from(sr),
            ..ProcessContext::default()
        };
        let block = 128usize;
        let mut done = 0usize;
        let mut in_sq = 0.0f64;
        let mut out_sq = 0.0f64;
        while done < total_frames {
            let frames = block.min(total_frames - done);
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
                let t = (done + i) as f32 / sr;
                let v = (core::f32::consts::TAU * freq_hz * t).sin() * 0.5;
                *s = v;
                if done + i >= settle_frames {
                    in_sq += f64::from(v) * f64::from(v);
                }
            }
            let mut inputs = Vec::with_capacity(18);
            inputs.push(DataValue::Audio(in_buf));
            for p in full_params {
                inputs.push(DataValue::Control(p));
            }
            let out = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio buffer");
            };
            for (i, &s) in out_buf.as_raw().iter().enumerate() {
                if done + i >= settle_frames {
                    out_sq += f64::from(s) * f64::from(s);
                }
            }
            done += frames;
        }
        20.0 * ((out_sq / in_sq.max(1e-18)).sqrt() as f32).log10()
    }

    // 1. Low band set to HighPass (#hpf = 0) at 300 Hz with 0 dB gain attenuates 60 Hz by > 20 dB!
    let hpf_params = [
        300.0,
        0.0,
        500.0,
        0.0,
        1.0,
        2000.0,
        0.0,
        1.0,
        5000.0,
        0.0,
        0.0,
        SHELF_Q,
        SHELF_Q,
        EqBandShape::HighPass.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::HighShelf.to_index() as f32,
    ];
    assert!(
        measure_full_eq_gain_db(60.0, hpf_params) < -20.0,
        "300 Hz HPF must strongly attenuate 60 Hz"
    );
    assert!(
        measure_full_eq_gain_db(3000.0, hpf_params).abs() < 0.2,
        "300 Hz HPF must pass 3000 Hz cleanly"
    );

    // 2. Peak1 band set to Notch (#notch = 3) at 1000 Hz with Q = 4.0 deeply rejects 1000 Hz!
    let notch_params = [
        100.0,
        0.0,
        1000.0,
        0.0,
        4.0,
        2000.0,
        0.0,
        1.0,
        5000.0,
        0.0,
        0.0,
        SHELF_Q,
        SHELF_Q,
        EqBandShape::LowShelf.to_index() as f32,
        EqBandShape::Notch.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::HighShelf.to_index() as f32,
    ];
    assert!(
        measure_full_eq_gain_db(1000.0, notch_params) < -24.0,
        "1000 Hz Notch must deeply reject 1000 Hz"
    );
    assert!(
        measure_full_eq_gain_db(200.0, notch_params).abs() < 0.2,
        "1000 Hz Q=4 Notch must leave 200 Hz intact"
    );

    // 3. High band set to LowPass (#lpf = 5) at 2000 Hz attenuates 10 kHz by > 20 dB!
    let lpf_params = [
        100.0,
        0.0,
        500.0,
        0.0,
        1.0,
        2000.0,
        0.0,
        1.0,
        2000.0,
        0.0,
        0.0,
        SHELF_Q,
        SHELF_Q,
        EqBandShape::LowShelf.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::LowPass.to_index() as f32,
    ];
    assert!(
        measure_full_eq_gain_db(10_000.0, lpf_params) < -20.0,
        "2000 Hz LPF must strongly attenuate 10 kHz"
    );

    // 4. Shelf Q (`low_q` / `high_q`) measurably controls resonant knee slope!
    let shelf_gentle = [
        250.0,
        9.0,
        500.0,
        0.0,
        1.0,
        2000.0,
        0.0,
        1.0,
        5000.0,
        0.0,
        0.0,
        0.4,
        SHELF_Q,
        EqBandShape::LowShelf.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::HighShelf.to_index() as f32,
    ];
    let shelf_resonant = [
        250.0,
        9.0,
        500.0,
        0.0,
        1.0,
        2000.0,
        0.0,
        1.0,
        5000.0,
        0.0,
        0.0,
        3.0,
        SHELF_Q,
        EqBandShape::LowShelf.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::Bell.to_index() as f32,
        EqBandShape::HighShelf.to_index() as f32,
    ];
    let knee_gentle = measure_full_eq_gain_db(190.0, shelf_gentle);
    let knee_resonant = measure_full_eq_gain_db(190.0, shelf_resonant);
    assert!(
        (knee_resonant - knee_gentle).abs() > 1.5,
        "low_q must measurably alter low-shelf transition slope: Q=0.4->{knee_gentle:.2}dB vs Q=3.0->{knee_resonant:.2}dB"
    );
}
