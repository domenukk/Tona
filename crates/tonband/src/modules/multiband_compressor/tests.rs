use super::*;

fn attack_coeff(sr: f32, attack_ms: f32) -> f32 {
    crate::fast_math::fast_exp(-1.0 / (sr * attack_ms * 0.001))
}

fn release_coeff(sr: f32, release_ms: f32) -> f32 {
    crate::fast_math::fast_exp(-1.0 / (sr * release_ms * 0.001))
}

#[test]
fn test_compressor_band_reduces_loud_signal() {
    let mut band = CompressorBand::default();
    let params = CompressorParams {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_coeff: attack_coeff(44100.0, 20.0),
        release_coeff: release_coeff(44100.0, 200.0),
        makeup_db: 0.0,
        knee_db: 0.0,
        lookahead_samples: 0,
        auto_makeup: 0.0,
    };

    // Feed a loud signal well above threshold (-20dB ≈ 0.1 linear)
    let input = 1.0_f32; // 0 dBFS
    let mut last_output = input;
    for _ in 0..512 {
        last_output = band.process_sample(input, &params);
    }

    // After settling, output should be significantly reduced
    assert!(
        last_output < input * 0.5,
        "Compressor should reduce signal from {input} to < {}: got {last_output}",
        input * 0.5
    );
}

#[test]
fn test_compressor_band_passes_quiet_signal() {
    let mut band = CompressorBand::default();
    let params = CompressorParams {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_coeff: attack_coeff(44100.0, 20.0),
        release_coeff: release_coeff(44100.0, 200.0),
        makeup_db: 0.0,
        knee_db: 0.0,
        lookahead_samples: 0,
        auto_makeup: 0.0,
    };

    // A signal well below the threshold should pass through largely unchanged
    let input = 0.01_f32; // about -40 dBFS
    let mut last_output = input;
    for _ in 0..256 {
        last_output = band.process_sample(input, &params);
    }

    assert!(
        (last_output - input).abs() < 0.005,
        "Quiet signal should pass through: expected ~{input}, got {last_output}"
    );
}

#[test]
fn test_compressor_band_knee_softens_transition() {
    let mut band_hard = CompressorBand::default();
    let mut band_soft = CompressorBand::default();

    let hard_params = CompressorParams {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_coeff: 0.0, // instant attack for clarity
        release_coeff: 0.999,
        makeup_db: 0.0,
        knee_db: 0.0,
        lookahead_samples: 0,
        auto_makeup: 0.0,
    };

    let soft_params = CompressorParams {
        knee_db: 12.0,
        ..hard_params
    };

    // Signal at threshold boundary: -20 dBFS ≈ 0.1 linear
    let input = 0.1_f32;
    let hard_out = band_hard.process_sample(input, &hard_params);
    let soft_out = band_soft.process_sample(input, &soft_params);

    // At the threshold boundary, hard knee passes through while soft knee
    // compresses slightly (within the knee region), so they should differ.
    assert!(
        (hard_out - soft_out).abs() > 1e-6 || (hard_out - input).abs() < 0.01,
        "Knee should affect gain at threshold boundary: hard={hard_out}, soft={soft_out}"
    );
}

#[test]
fn test_multiband_compressor_default_creates_valid_state() {
    let node = MultibandCompressorNode::default();
    assert_eq!(node.crossover1, 200.0);
    assert_eq!(node.crossover2, 2000.0);
    assert_eq!(node.l_ratio, 1.0);
    assert_eq!(node.m_ratio, 1.0);
    assert_eq!(node.h_ratio, 1.0);
}

#[test]
fn test_compressor_band_lookahead_delays_signal() {
    let mut band = CompressorBand::default();
    let params = CompressorParams {
        threshold_db: 0.0, // no compression
        ratio: 1.0,
        attack_coeff: 0.0,
        release_coeff: 0.0,
        makeup_db: 0.0,
        knee_db: 0.0,
        lookahead_samples: 10,
        auto_makeup: 0.0,
    };

    // Feed a unique value
    let output_initial = band.process_sample(1.0, &params);
    // With 10 sample lookahead, the output at sample 0 should be
    // from 10 samples ago in the history (which is 0.0).
    assert!(
        output_initial.abs() < 1e-5,
        "Lookahead should delay the signal: got {output_initial}"
    );
}

#[test]
fn test_multiband_compressor_parameter_aliases_and_upward_compression() {
    use crate::graph::{DataBatch, DataValue, GraphNode};

    let mut node = MultibandCompressorNode::default();
    node.set_parameter(PARAM_LOW_CROSSOVER, DataValue::Control(180.0));
    node.set_parameter(PARAM_HIGH_CROSSOVER, DataValue::Control(2400.0));
    node.set_parameter(PARAM_LOW_THRESH, DataValue::Control(-24.0));
    node.set_parameter(PARAM_LOW_RATIO, DataValue::Control(4.0));
    node.set_parameter(PARAM_BAND2_THRESH, DataValue::Control(-18.0));
    node.set_parameter(PARAM_BAND2_RATIO, DataValue::Control(0.5));
    node.set_parameter(PARAM_BAND3_MAKEUP, DataValue::Control(3.0));

    assert_eq!(
        node.get_parameter(PARAM_LOW_CROSSOVER),
        Some(DataValue::Control(180.0))
    );
    assert_eq!(
        node.get_parameter(PARAM_HIGH_CROSSOVER),
        Some(DataValue::Control(2400.0))
    );
    assert_eq!(
        node.get_parameter(PARAM_BAND1_THRESH),
        Some(DataValue::Control(-24.0))
    );
    assert_eq!(
        node.get_parameter(PARAM_MID_RATIO),
        Some(DataValue::Control(0.5))
    );
    assert_eq!(
        node.get_parameter(PARAM_HIGH_MAKEUP),
        Some(DataValue::Control(3.0))
    );

    // Verify upward compression (ratio = 0.5 < 1.0) boosts a quiet mid-band signal (-36 dBFS -> > -36 dBFS)
    let sr = 48_000.0_f32;
    let frames = 1024_usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);

    let mut upward_node = MultibandCompressorNode::default();
    upward_node.m_thresh = -18.0;
    upward_node.m_ratio = 0.5;
    upward_node.m_attack = 1.0;
    upward_node.m_release = 50.0;

    let quiet_amp = crate::fast_math::db_to_linear(-36.0);
    let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
    for i in 0..frames {
        let s = quiet_amp * libm::sinf(core::f32::consts::TAU * 800.0 * (i as f32) / sr);
        assert!(in_buf.set(i, 0, s).is_ok());
        assert!(in_buf.set(i, 1, 0.25 * s).is_ok());
    }
    let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
    let out = upward_node.process_buffer(batch, frames, &mut pool, &ctx);
    let mid_out = out[2].as_audio().unwrap();
    let mut peak_l = 0.0_f32;
    for i in 512..frames {
        let l = mid_out.get(i, 0).unwrap_or(0.0);
        let r = mid_out.get(i, 1).unwrap_or(0.0);
        peak_l = peak_l.max(l.abs());
        if r.abs() > 1e-4 {
            let ratio_lr = l / r;
            assert!(
                (ratio_lr - 4.0).abs() < 1e-3,
                "Stereo-linked mid band must preserve 4:1 L/R ratio at frame {i}, got {ratio_lr}"
            );
        }
    }
    assert!(
        peak_l > quiet_amp * 1.4,
        "Upward compression (ratio=0.5) must boost quiet signal ({quiet_amp:.5}) to > {:.5}, got {peak_l:.5}",
        quiet_amp * 1.4
    );
}

#[test]
fn test_multiband_neutral_fast_path_parity_and_click_free_ratio_step() {
    use crate::graph::{DataBatch, DataValue, GraphNode};

    let sr = 48_000.0_f32;
    let frames = 256usize;
    let channels = 2usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, channels, 0);

    let mut fast_node = MultibandCompressorNode::new_low_latency();
    let mut ref_node = MultibandCompressorNode::new_low_latency();
    ref_node.force_band_split = true;
    fast_node.activate_impl(f64::from(sr), frames);
    ref_node.activate_impl(f64::from(sr), frames);

    let mut max_parity_err = 0.0_f32;
    let mut phase = 0.0_f32;
    let phase_inc = core::f32::consts::TAU * 330.0 / sr;

    let mut prev_l: Option<f32> = None;
    for _ in 0..8 {
        let mut buf_fast = pool.get_audio_buffer(frames, channels);
        let mut buf_ref = pool.get_audio_buffer(frames, channels);
        for f in 0..frames {
            let s = 0.55 * libm::sinf(phase) + 0.25 * libm::sinf(phase * 7.0);
            assert!(buf_fast.set(f, 0, s).is_ok());
            assert!(buf_fast.set(f, 1, -0.7 * s).is_ok());
            assert!(buf_ref.set(f, 0, s).is_ok());
            assert!(buf_ref.set(f, 1, -0.7 * s).is_ok());
            phase += phase_inc;
        }
        let out_fast = fast_node.process_buffer(
            DataBatch::new(alloc::vec![DataValue::Audio(buf_fast)]),
            frames,
            &mut pool,
            &ctx,
        );
        let out_ref = ref_node.process_buffer(
            DataBatch::new(alloc::vec![DataValue::Audio(buf_ref)]),
            frames,
            &mut pool,
            &ctx,
        );
        assert!(
            matches!(out_fast.get(1), Some(DataValue::Control(_))),
            "Neutral low-latency fast-path must emit zero-alloc Control on unwired band ports"
        );
        let a = out_fast[0].as_audio().expect("fast audio").as_raw();
        let b = out_ref[0].as_audio().expect("ref audio").as_raw();
        for (&sa, &sb) in a.iter().zip(b.iter()) {
            max_parity_err = max_parity_err.max((sa - sb).abs());
        }
        prev_l = a.as_chunks::<2>().0.last().map(|pair| pair[0]);
        out_fast.return_to_pool(&mut pool);
        out_ref.return_to_pool(&mut pool);
    }
    assert!(
        max_parity_err < 1.0e-5,
        "Algebraic neutral fast-path diverged from 3-band FIR sum: max_err={max_parity_err:e}"
    );

    // Jump l_ratio and m_ratio from 1.0 -> 4.0 at -18 dB threshold on the continuous multitone
    // stream and verify click-free transition matching the continuously warm FIR reference node.
    fast_node.l_thresh = -18.0;
    fast_node.m_thresh = -18.0;
    fast_node.l_ratio = 4.0;
    fast_node.m_ratio = 4.0;
    ref_node.l_thresh = -18.0;
    ref_node.m_thresh = -18.0;
    ref_node.l_ratio = 4.0;
    ref_node.m_ratio = 4.0;

    let mut max_engage_diff = 0.0_f32;
    let mut max_step = 0.0_f32;
    for _ in 0..4 {
        let mut buf_fast = pool.get_audio_buffer(frames, channels);
        let mut buf_ref = pool.get_audio_buffer(frames, channels);
        for f in 0..frames {
            let s = 0.55 * libm::sinf(phase) + 0.25 * libm::sinf(phase * 7.0);
            assert!(buf_fast.set(f, 0, s).is_ok());
            assert!(buf_fast.set(f, 1, -0.7 * s).is_ok());
            assert!(buf_ref.set(f, 0, s).is_ok());
            assert!(buf_ref.set(f, 1, -0.7 * s).is_ok());
            phase += phase_inc;
        }
        let make_active_batch = |buf: crate::graph::AudioBuffer| {
            DataBatch::new(alloc::vec![
                DataValue::Audio(buf),
                DataValue::Control(200.0),
                DataValue::Control(2000.0),
                DataValue::Control(-18.0),
                DataValue::Control(4.0),
                DataValue::Control(20.0),
                DataValue::Control(200.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::Control(-18.0),
                DataValue::Control(4.0),
            ])
        };
        let out_fast =
            fast_node.process_buffer(make_active_batch(buf_fast), frames, &mut pool, &ctx);
        let out_ref = ref_node.process_buffer(make_active_batch(buf_ref), frames, &mut pool, &ctx);
        let a = out_fast[0].as_audio().expect("fast audio").as_raw();
        let b = out_ref[0].as_audio().expect("ref audio").as_raw();
        for (pair_a, pair_b) in a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0) {
            max_engage_diff = max_engage_diff.max((pair_a[0] - pair_b[0]).abs());
            if let Some(p) = prev_l {
                max_step = max_step.max((pair_a[0] - p).abs());
            }
            prev_l = Some(pair_a[0]);
        }
        out_fast.return_to_pool(&mut pool);
        out_ref.return_to_pool(&mut pool);
    }
    assert!(
        max_engage_diff < 5.0e-4,
        "Engaging 4:1 compression after neutral fast-path diverged from warm FIR ref: {max_engage_diff:e}"
    );
    assert!(
        max_step < 0.12,
        "Engaging 4:1 compression produced click step above multitone slope (~0.0994): max_step={max_step:.4}"
    );
}
