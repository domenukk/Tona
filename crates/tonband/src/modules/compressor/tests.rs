use super::*;
use crate::{
    data_model::NodeState,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
};

#[test]
fn test_compressor_process() {
    let mut node = CompressorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::<'_> {
        channels: 2,
        ..Default::default()
    };
    let mut batch = pool.get_data_batch(1);
    let mut audio_in = pool.get_audio_buffer(128, 2);
    audio_in.as_raw_mut().fill(0.5);
    batch.push(DataValue::Audio(audio_in));

    let outputs = node.process_buffer(batch, 128, &mut pool, &context);
    assert_eq!(outputs.len(), 1);
    let out_audio = outputs[0].as_audio().unwrap();
    assert_eq!((out_audio.frames(), out_audio.channels()), (128, 2));
}

#[test]
fn test_compressor_reset_clears_state() {
    let mut node = CompressorNode {
        envelope: 0.5,
        slow_envelope: 0.4,
        rms_state: 0.3,
        delay_buffer_size: 4,
        delay_lines: vec![1.0; 8],
        delay_cursors: vec![2, 3],
        ..Default::default()
    };
    node.reset_impl();
    assert_eq!(
        (node.envelope, node.slow_envelope, node.rms_state),
        (0.0, 0.0, 0.0)
    );
    assert!(node.delay_lines.iter().all(|&v| v == 0.0));
    assert!(node.delay_cursors.iter().all(|&v| v == 0));
}

#[test]
fn test_compressor_reset_preserves_parameters() {
    let mut node = CompressorNode {
        thresh: -10.0,
        ratio: 8.0,
        attack: 5.0,
        release: 100.0,
        lookahead: 5.0,
        sc_hpf_hz: 180.0,
        auto_release: true,
        ..Default::default()
    };
    node.reset_impl();
    assert_eq!(
        (node.thresh, node.ratio, node.attack, node.release),
        (-10.0, 8.0, 5.0, 100.0)
    );
    assert_eq!(
        (node.lookahead, node.sc_hpf_hz, node.auto_release),
        (5.0, 180.0, true)
    );
}

#[test]
fn test_compressor_latency_zero_when_no_lookahead() {
    assert_eq!(CompressorNode::default().latency_samples_impl(), 0);
}

#[test]
fn test_compressor_latency_with_lookahead() {
    let node = CompressorNode {
        lookahead: 5.0,
        sample_rate: 44100.0,
        ..Default::default()
    };
    let latency = node.latency_samples_impl();
    assert!(
        (220..=221).contains(&latency),
        "Expected ~220 samples, got {latency}"
    );
}

#[test]
fn test_compressor_tail_includes_release() {
    let node = CompressorNode {
        lookahead: 5.0,
        release: 200.0,
        sample_rate: 44100.0,
        ..Default::default()
    };
    assert!(node.tail_samples_impl() > node.latency_samples_impl());
}

#[test]
fn test_compressor_default_has_zero_lookahead() {
    assert_eq!(CompressorState::default().lookahead_ms, 0.0);
    assert_eq!(CompressorNode::default().lookahead, 0.0);
}

#[test]
fn test_compressor_state_lookahead_parameter() {
    let mut state = CompressorState::default();
    state.set_parameter(PARAM_LOOKAHEAD, DataValue::Control(5.0));
    assert_eq!(state.lookahead_ms, 5.0);
    assert_eq!(
        state
            .get_parameter(PARAM_LOOKAHEAD)
            .and_then(|p| p.as_control()),
        Some(5.0)
    );
}

#[test]
fn test_compressor_sidechain_hpf_prevents_sub_bass_choking() {
    let mut state = CompressorState::default();
    state.set_parameter(PARAM_SIDECHAIN_HPF, DataValue::Control(120.0));
    assert_eq!(state.sidechain_hpf, 120.0);
    assert_eq!(
        state
            .get_parameter(PARAM_SC_HPF)
            .and_then(|p| p.as_control()),
        Some(120.0)
    );

    let mut node = CompressorNode {
        sidechain_hpf: 120.0,
        thresh: -20.0,
        ratio: 4.0,
        attack: 5.0,
        release: 50.0,
        ..CompressorNode::default()
    };
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48000.0, 1, 0);
    let frames = 512;
    let mut batch = DataBatch::new(alloc::vec![]);
    let mut buf = pool.get_audio_buffer_zeroed(frames, 1);
    for i in 0..frames {
        buf.as_raw_mut()[i] =
            0.5 * libm::sinf(2.0 * core::f32::consts::PI * 40.0 * (i as f32) / 48000.0);
    }
    batch.push(DataValue::Audio(buf));
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    assert!(!out.is_empty());
    assert!(
        node.envelope < 2.0,
        "Envelope GR should be mitigated by HPF, got {}",
        node.envelope
    );
}

#[test]
fn test_compressor_internal_sc_hpf_ignores_sub_bass() {
    let sr = 48000.0f32;
    let frames = 4096usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);
    let lead_amp = crate::fast_math::db_to_linear(-18.0);
    let build_test_buffer = |pool: &mut AudioBufferPool| {
        let mut buf = pool.get_audio_buffer_zeroed(frames, 1);
        for (n, slot) in buf.as_raw_mut().iter_mut().enumerate() {
            let t = (n as f32) / sr;
            let fade = ((n as f32) / 240.0).min(1.0);
            let sub = fade * libm::sinf(core::f32::consts::TAU * 45.0 * t);
            let lead = lead_amp * libm::sinf(core::f32::consts::TAU * 2000.0 * t);
            *slot = sub + lead;
        }
        buf
    };

    // 1. With sc_hpf_hz = 20.0 Hz (bypassed), 45 Hz sub-bass triggers > 8 dB gain reduction
    let mut comp_unfiltered = CompressorNode::default();
    let base_params = [
        (PARAM_THRESH, -12.0),
        (PARAM_RATIO, 8.0),
        (PARAM_ATTACK, 2.0),
        (PARAM_RELEASE, 200.0),
    ];
    for (k, v) in base_params {
        assert!(comp_unfiltered.set_parameter_impl(k, DataValue::Control(v)));
    }
    assert!(comp_unfiltered.set_parameter_impl(PARAM_SC_HPF_HZ, DataValue::Control(20.0)));
    let mut batch_unfiltered = DataBatch::new(alloc::vec![]);
    batch_unfiltered.push(DataValue::Audio(build_test_buffer(&mut pool)));
    let out_unfiltered = comp_unfiltered.process_buffer(batch_unfiltered, frames, &mut pool, &ctx);
    assert!(!out_unfiltered.is_empty());
    assert!(
        comp_unfiltered.envelope > 8.0,
        "Expected > 8.0 dB GR, got {}",
        comp_unfiltered.envelope
    );

    // 2. With sc_hpf_hz = 150.0 Hz, 45 Hz sub-bass is filtered out and 2 kHz lead (-18 dBFS) < -12 dB
    let mut comp_filtered = CompressorNode::default();
    for (k, v) in base_params {
        assert!(comp_filtered.set_parameter_impl(k, DataValue::Control(v)));
    }
    assert!(comp_filtered.set_parameter_impl(PARAM_SC_HPF_HZ, DataValue::Control(150.0)));
    let mut batch_filtered = DataBatch::new(alloc::vec![]);
    batch_filtered.push(DataValue::Audio(build_test_buffer(&mut pool)));
    let out_filtered = comp_filtered.process_buffer(batch_filtered, frames, &mut pool, &ctx);
    assert!(!out_filtered.is_empty());
    assert!(
        comp_filtered.envelope < 0.5,
        "Expected < 0.5 dB GR, got {}",
        comp_filtered.envelope
    );

    // 3. Verify sc_listen outputs the filtered sidechain signal (attenuating 45 Hz)
    assert!(comp_filtered.set_parameter_impl(PARAM_SC_LISTEN, DataValue::Control(1.0)));
    assert_eq!(
        comp_filtered.get_parameter_impl(PARAM_SC_LISTEN),
        Some(DataValue::Control(1.0))
    );
    let mut batch_listen = DataBatch::new(alloc::vec![]);
    batch_listen.push(DataValue::Audio(build_test_buffer(&mut pool)));
    let out_listen = comp_filtered.process_buffer(batch_listen, frames, &mut pool, &ctx);
    let listen_buf = out_listen[0].as_audio().unwrap();
    let peak_listen = listen_buf.as_raw()[1024..]
        .iter()
        .fold(0.0f32, |a, &x| a.max(x.abs()));
    assert!(
        peak_listen < 0.25,
        "Expected sc_listen peak < 0.25, got {peak_listen:.3}"
    );
}

#[test]
fn test_compressor_dual_stage_auto_release_recovery() {
    let sr = 48000.0f32;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);

    let run_burst_and_silence = |burst_frames: usize, pool: &mut AudioBufferPool| -> f32 {
        let mut comp = CompressorNode::default();
        for (k, v) in [
            (PARAM_THRESH, -24.0),
            (PARAM_RATIO, 8.0),
            (PARAM_ATTACK, 0.5),
            (PARAM_AUTO_RELEASE, 1.0),
        ] {
            assert!(comp.set_parameter_impl(k, DataValue::Control(v)));
        }
        assert_eq!(
            comp.get_parameter_impl(PARAM_AUTO_RELEASE),
            Some(DataValue::Control(1.0))
        );

        let mut burst_buf = pool.get_audio_buffer_zeroed(burst_frames, 1);
        burst_buf.as_raw_mut().fill(1.0);
        let mut batch_burst = DataBatch::new(alloc::vec![]);
        batch_burst.push(DataValue::Audio(burst_buf));
        let out_burst = comp.process_buffer(batch_burst, burst_frames, pool, &ctx);
        assert!(!out_burst.is_empty());
        let peak_gr = comp.envelope;

        let recovery_frames = 2880usize; // 60 ms silence
        let silence_buf = pool.get_audio_buffer_zeroed(recovery_frames, 1);
        let mut batch_sil = DataBatch::new(alloc::vec![]);
        batch_sil.push(DataValue::Audio(silence_buf));
        let out_sil = comp.process_buffer(batch_sil, recovery_frames, pool, &ctx);
        assert!(!out_sil.is_empty());
        comp.envelope / peak_gr.max(1e-5)
    };

    // Case A: Short 8 ms transient burst (384 samples) vs Case B: 500 ms sustained (24000 samples)
    let remaining_ratio_transient = run_burst_and_silence(384, &mut pool);
    let remaining_ratio_sustained = run_burst_and_silence(24000, &mut pool);

    assert!(
        remaining_ratio_transient < 0.35,
        "Expected < 0.35, got {remaining_ratio_transient:.3}"
    );
    assert!(
        remaining_ratio_sustained > 0.80,
        "Expected > 0.80, got {remaining_ratio_sustained:.3}"
    );
}

#[test]
fn test_compressor_stereo_linked_sc_hpf_detects_antiphase_and_preserves_image() {
    let sr = 48_000.0_f32;
    let frames = 2048_usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);

    let mut comp = CompressorNode::default();
    assert!(comp.set_parameter_impl(PARAM_THRESH, DataValue::Control(-18.0)));
    assert!(comp.set_parameter_impl(PARAM_RATIO, DataValue::Control(6.0)));
    assert!(comp.set_parameter_impl(PARAM_ATTACK, DataValue::Control(1.0)));
    assert!(comp.set_parameter_impl(PARAM_RELEASE, DataValue::Control(100.0)));
    assert!(comp.set_parameter_impl(PARAM_SC_HPF_HZ, DataValue::Control(120.0)));

    // Part 1: Out-of-phase 1 kHz stereo signal (L = +0.8, R = -0.8) must still compress
    let mut anti_buf = pool.get_audio_buffer_zeroed(frames, 2);
    for i in 0..frames {
        let s = 0.8 * libm::sinf(core::f32::consts::TAU * 1000.0 * (i as f32) / sr);
        assert!(anti_buf.set(i, 0, s).is_ok());
        assert!(anti_buf.set(i, 1, -s).is_ok());
    }
    let mut batch = DataBatch::new(alloc::vec![DataValue::Audio(anti_buf)]);
    let out = comp.process_buffer(batch, frames, &mut pool, &ctx);
    assert!(!out.is_empty());
    assert!(
        comp.envelope > 8.0,
        "Anti-phase 1 kHz stereo signal above SC HPF must trigger > 8 dB GR, got {}",
        comp.envelope
    );

    // Part 2: Asymmetric stereo signal (L = 0.8, R = 0.2) must preserve 4:1 L/R ratio
    comp.reset_impl();
    let mut asym_buf = pool.get_audio_buffer_zeroed(frames, 2);
    for i in 0..frames {
        let s = libm::sinf(core::f32::consts::TAU * 1000.0 * (i as f32) / sr);
        assert!(asym_buf.set(i, 0, 0.8 * s).is_ok());
        assert!(asym_buf.set(i, 1, 0.2 * s).is_ok());
    }
    batch = DataBatch::new(alloc::vec![DataValue::Audio(asym_buf)]);
    let out_asym = comp.process_buffer(batch, frames, &mut pool, &ctx);
    let out_audio = out_asym[0].as_audio().unwrap();
    for i in 256..frames {
        let l = out_audio.get(i, 0).unwrap_or(0.0);
        let r = out_audio.get(i, 1).unwrap_or(0.0);
        if r.abs() > 1e-4 {
            let ratio_lr = l / r;
            assert!(
                (ratio_lr - 4.0).abs() < 1e-4,
                "Stereo image shifted at frame {i}: L/R ratio = {ratio_lr}"
            );
        }
    }
}

#[test]
fn test_compressor_sample_rate_invariant_ballistics_and_makeup_reset() {
    let mut comp = CompressorNode::default();
    assert!(comp.set_parameter_impl(PARAM_MAKEUP, DataValue::Control(6.0)));
    comp.reset_impl();
    assert!(
        (comp.makeup_smoother.current - 6.0).abs() < 1e-5,
        "reset_impl must snap makeup_smoother to configured makeup (6.0 dB), got {}",
        comp.makeup_smoother.current
    );

    let measure_gr_after_10ms = |sr: f32| -> f32 {
        let mut node = CompressorNode::default();
        node.activate_impl(f64::from(sr), 2048);
        assert!(node.set_parameter_impl(PARAM_THRESH, DataValue::Control(-20.0)));
        assert!(node.set_parameter_impl(PARAM_RATIO, DataValue::Control(4.0)));
        assert!(node.set_parameter_impl(PARAM_ATTACK, DataValue::Control(10.0)));
        assert!(node.set_parameter_impl(PARAM_RELEASE, DataValue::Control(100.0)));
        node.reset_impl();

        let frames = (0.010 * sr) as usize;
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, 1, 0);
        let mut buf = pool.get_audio_buffer_zeroed(frames, 1);
        buf.as_raw_mut().fill(1.0);
        let batch = DataBatch::new(alloc::vec![DataValue::Audio(buf)]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        assert_eq!(out.len(), 1);
        out.return_to_pool(&mut pool);
        node.envelope
    };

    let gr_44k = measure_gr_after_10ms(44_100.0);
    let gr_96k = measure_gr_after_10ms(96_000.0);
    assert!(
        (gr_44k - gr_96k).abs() < 0.25,
        "Attack ballistics must be sample-rate invariant: 44.1k={gr_44k:.3} dB, 96k={gr_96k:.3} dB"
    );
}

#[test]
fn test_compressor_reports_gain_reduction_at_low_rate() {
    const REDUCTION_DB: f32 = 3.0;
    let mut comp = CompressorNode {
        envelope: REDUCTION_DB,
        ..CompressorNode::default()
    };
    match comp.poll_status_impl() {
        Some(crate::status::StatusUpdate::GainReduction(_, reduction)) => {
            assert!((reduction - REDUCTION_DB).abs() < f32::EPSILON);
        }
        other => panic!("expected a GainReduction report, got {other:?}"),
    }
    for _ in 0..GAIN_REDUCTION_STATUS_INTERVAL_BLOCKS {
        assert!(
            comp.poll_status_impl().is_none(),
            "reports must be rate limited"
        );
    }
    assert!(
        comp.poll_status_impl().is_some(),
        "reporting resumes after the interval"
    );
}

#[test]
fn test_compressor_sub_15ms_attack_times_have_distinct_ballistics() {
    let sr = 48_000.0_f32;
    let frames = (0.002 * sr) as usize; // 2 ms step burst
    let measure_gr = |attack_ms: f32| -> f32 {
        let mut node = CompressorNode::default();
        node.activate_impl(f64::from(sr), 1024);
        assert!(node.set_parameter_impl(PARAM_THRESH, DataValue::Control(-20.0)));
        assert!(node.set_parameter_impl(PARAM_RATIO, DataValue::Control(4.0)));
        assert!(node.set_parameter_impl(PARAM_ATTACK, DataValue::Control(attack_ms)));
        assert!(node.set_parameter_impl(PARAM_RELEASE, DataValue::Control(100.0)));
        assert!(node.set_parameter_impl(PARAM_MAKEUP, DataValue::Control(6.0)));
        node.reset_impl();

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, 1, 0);
        let mut buf = pool.get_audio_buffer_zeroed(frames, 1);
        buf.as_raw_mut().fill(1.0);
        let batch = DataBatch::new(alloc::vec![DataValue::Audio(buf)]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        assert_eq!(out.len(), 1);
        out.return_to_pool(&mut pool);
        node.envelope
    };

    let gr_1ms = measure_gr(1.0);
    let gr_5ms = measure_gr(5.0);
    let gr_12ms = measure_gr(12.0);
    assert!(
        gr_1ms > gr_5ms + 4.0 && gr_5ms > gr_12ms + 1.5,
        "Sub-15ms attacks must follow distinct exponential ballistics: 1ms={gr_1ms:.2} dB, 5ms={gr_5ms:.2} dB, 12ms={gr_12ms:.2} dB"
    );
}

#[test]
fn test_compressor_range_caps_hot_sidechain_gain_reduction() {
    let sr = 48_000.0_f32;
    let frames = 2_400_usize; // 50 ms
    let run_with_range = |range_db: f32| -> f32 {
        let mut node = CompressorNode::default();
        node.activate_impl(f64::from(sr), frames);
        assert!(node.set_parameter_impl(PARAM_THRESH, DataValue::Control(-20.0)));
        assert!(node.set_parameter_impl(PARAM_RATIO, DataValue::Control(8.0)));
        assert!(node.set_parameter_impl(PARAM_ATTACK, DataValue::Control(2.0)));
        assert!(node.set_parameter_impl(PARAM_RELEASE, DataValue::Control(80.0)));
        assert!(node.set_parameter_impl(PARAM_RANGE, DataValue::Control(range_db)));
        node.reset_impl();

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, 1, 0);
        let mut carrier = pool.get_audio_buffer_zeroed(frames, 1);
        carrier.as_raw_mut().fill(0.5);
        // +14 dBFS (linear 5.0) sidechain key: 34 dB overshoot above -20 dB at 8:1 -> ~29.75 dB uncapped!
        let mut hot_sc = pool.get_audio_buffer_zeroed(frames, 1);
        hot_sc.as_raw_mut().fill(5.0);
        let mut batch = DataBatch::new(alloc::vec![]);
        batch.push(DataValue::Audio(carrier));
        batch.push(DataValue::Audio(hot_sc));
        // Push explicit control values up to `range` so sync_block_inputs does not overwrite with defaults
        // when disconnected inputs use their node base (CompressorNodeInputs uses node fields when None).
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        assert_eq!(out.len(), 1);
        out.return_to_pool(&mut pool);
        node.envelope
    };

    let uncapped_gr = run_with_range(0.0);
    let capped_gr = run_with_range(6.0);
    assert!(
        uncapped_gr > 25.0,
        "Uncapped +14 dBFS sidechain must exceed 25 dB GR, got {uncapped_gr:.2} dB"
    );
    assert!(
        (5.5..=6.01).contains(&capped_gr),
        "Range=6.0 dB must smoothly cap +14 dBFS sidechain GR inside [5.5, 6.0] dB, got {capped_gr:.2} dB"
    );
}
