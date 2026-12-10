use super::*;

fn measure_horizon_waveform_drift_deg(
    node: &mut dyn GraphNode,
    in_freq_hz: f32,
    pool: &mut AudioBufferPool,
) -> f64 {
    const WINDOW_LEN: usize = 4096;
    const WIN1_START: usize = 48_000; // t = 1.000000 s (settled past startup smoothers/FIR latency)
    const DELTA_SAMPLES: usize = 14_208_000; // ΔT = 296.000000 s (exact integer cycles for 3, 7, 110, 440, 500 Hz)
    const WIN2_START: usize = WIN1_START + DELTA_SAMPLES;

    let def = node.definition();
    let mut win1 = Vec::with_capacity(WINDOW_LEN);
    let mut win2 = Vec::with_capacity(WINDOW_LEN);

    for b in 0..HORIZON_BLOCKS {
        let block_start = b * BENCH_FRAMES;
        let ctx = ProcessContext::new(SAMPLE_RATE_48K, 2, block_start as u64);
        let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(4), pool);
        for (p_idx, p) in def.inputs.iter().enumerate() {
            if p_idx == 0 && p.data_types.contains(&DataType::Audio) {
                if in_freq_hz == 0.0 && p.name == "freq" {
                    batch.push(DataValue::None);
                    continue;
                }
                let mut buf = pool.get_audio_buffer(BENCH_FRAMES, 2);
                let raw = buf.as_raw_mut();
                if in_freq_hz == 0.0 {
                    raw.fill(0.5);
                } else {
                    for f in 0..BENCH_FRAMES {
                        let s = 0.5
                            * (core::f64::consts::TAU
                                * f64::from(in_freq_hz)
                                * ((block_start + f) as f64 / f64::from(SAMPLE_RATE_48K)))
                            .sin() as f32;
                        raw[f * 2] = s;
                        raw[f * 2 + 1] = s;
                    }
                }
                batch.push(DataValue::Audio(buf));
            } else if p.data_types.contains(&DataType::Midi) {
                batch.push(DataValue::Midi(pool.get_midi_buffer()));
            } else {
                batch.push(DataValue::None);
            }
        }
        let out = extract_primary_audio_and_recycle(
            node.process_buffer(batch, BENCH_FRAMES, pool, &ctx),
            pool,
        );
        for (f, ch) in out.chunks(2).enumerate() {
            let gf = block_start + f;
            if (WIN1_START..WIN1_START + WINDOW_LEN).contains(&gf) {
                win1.push(ch[0]);
            }
            if (WIN2_START..WIN2_START + WINDOW_LEN).contains(&gf) {
                win2.push(ch[0]);
            }
        }
    }

    let n = win1.len().min(win2.len());
    assert_eq!(n, WINDOW_LEN);
    let mut max_err = 0.0_f64;
    let mut pk = 0.0_f64;
    for i in 0..n {
        pk = pk.max(f64::from(win1[i].abs()));
        max_err = max_err.max(f64::from((win1[i] - win2[i]).abs()));
    }
    assert!(pk > 1e-3, "Output signal unexpectedly silent (pk={pk})");
    let rel_err = (max_err / pk).clamp(0.0, 2.0);
    2.0 * (rel_err * 0.5).asin().to_degrees()
}

#[test]
fn test_ml70d2_300s_phase_accumulators_under_0_05_degrees() {
    let _serial = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(64);
    let u64_unit = |p: u64| (p as f64) / ((1_u128 << 64) as f64);

    // 1. LiteOscillator @ 440.73 Hz (non-dyadic!) for 14,400,000 samples (300 s)
    {
        const TEST_HZ: f32 = 440.73;
        let mut osc = LiteOscillator::new();
        osc.set_sample_rate(SAMPLE_RATE_48K);
        let mut last_sample = 0.0_f32;
        for _ in 0..HORIZON_SAMPLES {
            last_sample = osc.process_sample_hz(TEST_HZ, Waveform::Sine);
        }
        assert!(last_sample.is_finite());
        let exact_unit =
            ((HORIZON_SAMPLES as f64) * f64::from(TEST_HZ) / f64::from(SAMPLE_RATE_48K)).fract();
        let deg_err = wrapped_angle_diff_deg(u64_unit(osc.phase_u64), exact_unit);
        assert!(
            deg_err < MAX_PHASE_DRIFT_DEG,
            "LiteOscillator 300s phase drift {deg_err:.6}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 2. OscillatorNode (440 Hz)
    {
        let mut node = OscillatorNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("freq", DataValue::Control(440.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 0.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 440.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.osc.phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "OscillatorNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 3. PhaserNode (rate = 3.0 Hz)
    {
        let mut node = PhaserNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("rate", DataValue::Control(3.0));
        node.set_parameter("mix", DataValue::Control(1.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 500.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 3.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.lfo_phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "PhaserNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 4. ChorusNode (rate = 3.0 Hz)
    {
        let mut node = ChorusNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("rate", DataValue::Control(3.0));
        node.set_parameter("mix", DataValue::Control(1.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 500.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 3.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "ChorusNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 5. FlangerNode (rate = 3.0 Hz)
    {
        let mut node = FlangerNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("rate", DataValue::Control(3.0));
        node.set_parameter("mix", DataValue::Control(1.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 500.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 3.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "FlangerNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 6. FrequencyShifterNode (shift = 110.0 Hz)
    {
        let mut node = FrequencyShifterNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("shift", DataValue::Control(110.0));
        node.set_parameter("mix", DataValue::Control(1.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 500.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 110.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "FrequencyShifterNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 7. AutoPanNode (rate = 7.0 Hz)
    {
        let mut node = AutoPanNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("rate", DataValue::Control(7.0));
        node.set_parameter("depth", DataValue::Control(1.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 0.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 7.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "AutoPanNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 8. RingModulatorNode (frequency = 440.0 Hz)
    {
        let mut node = RingModulatorNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("frequency", DataValue::Control(440.0));
        node.set_parameter("mix", DataValue::Control(1.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 0.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 440.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "RingModulatorNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }

    // 9. TremoloNode (rate = 7.0 Hz)
    {
        let mut node = TremoloNode::default();
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("rate", DataValue::Control(7.0));
        node.set_parameter("depth", DataValue::Control(1.0));
        let wf_deg = measure_horizon_waveform_drift_deg(&mut node, 0.0, &mut pool);
        let exact_unit = ((HORIZON_SAMPLES as f64) * 7.0 / f64::from(SAMPLE_RATE_48K)).fract();
        let ph_deg = wrapped_angle_diff_deg(u64_unit(node.phase_u64), exact_unit);
        assert!(
            wf_deg < MAX_PHASE_DRIFT_DEG && ph_deg < MAX_PHASE_DRIFT_DEG,
            "TremoloNode 300s drift wf={wf_deg:.5}° ph={ph_deg:.5}° >= {MAX_PHASE_DRIFT_DEG}°"
        );
    }
}

fn measure_param_step_max_d2(
    node: &mut dyn GraphNode,
    param_name: &str,
    val_from: f32,
    val_to: f32,
    pool: &mut AudioBufferPool,
) -> (f32, f32) {
    const BLOCK_FRAMES: usize = 256;
    const TOTAL_BLOCKS: usize = 16;
    const STEP_BLOCK: usize = 8;

    node.activate(f64::from(SAMPLE_RATE_48K), BLOCK_FRAMES);
    node.set_parameter(param_name, DataValue::Control(val_from));
    let def = node.definition();
    let mut left = Vec::with_capacity(TOTAL_BLOCKS * BLOCK_FRAMES);
    let mut right = Vec::with_capacity(TOTAL_BLOCKS * BLOCK_FRAMES);

    for b in 0..TOTAL_BLOCKS {
        if b == STEP_BLOCK {
            node.set_parameter(param_name, DataValue::Control(val_to));
        }
        let ctx = ProcessContext::new(SAMPLE_RATE_48K, 2, (b * BLOCK_FRAMES) as u64);
        let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(4), pool);
        for (p_idx, p) in def.inputs.iter().enumerate() {
            if p_idx == 0 && p.data_types.contains(&DataType::Audio) {
                let mut buf = pool.get_audio_buffer(BLOCK_FRAMES, 2);
                let raw = buf.as_raw_mut();
                for f in 0..BLOCK_FRAMES {
                    let t = ((b * BLOCK_FRAMES + f) as f32) / SAMPLE_RATE_48K;
                    // Stereo 440 Hz sine with non-zero phase offset so step occurs near signal peak
                    raw[f * 2] =
                        0.5 * (core::f32::consts::TAU * STEP_TEST_SINE_HZ * t + 0.43).sin();
                    raw[f * 2 + 1] =
                        0.5 * (core::f32::consts::TAU * STEP_TEST_SINE_HZ * t + 1.28).sin();
                }
                batch.push(DataValue::Audio(buf));
            } else {
                batch.push(DataValue::None);
            }
        }
        let out = extract_primary_audio_and_recycle(
            node.process_buffer(batch, BLOCK_FRAMES, pool, &ctx),
            pool,
        );
        for &[s_l, s_r] in out.as_chunks::<2>().0 {
            left.push(s_l);
            right.push(s_r);
        }
    }

    let max_d2 = |s: &[f32]| -> f32 {
        s.windows(3)
            .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
            .fold(0.0_f32, f32::max)
    };
    let start = STEP_BLOCK * BLOCK_FRAMES - 4;
    let end = (STEP_BLOCK + 3) * BLOCK_FRAMES;
    (max_d2(&left[start..end]), max_d2(&right[start..end]))
}

#[test]
fn test_ml70d2_click_free_parameter_smoothing_step_response() {
    let _serial = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(64);

    // 1. AmplifierNode::pan step (-1.0 -> +1.0) on 440 Hz sine
    {
        let mut amp = AmplifierNode::default();
        let (d2_l, d2_r) = measure_param_step_max_d2(&mut amp, "pan", -1.0, 1.0, &mut pool);
        let worst = d2_l.max(d2_r);
        assert!(
            worst < MAX_STEP_SECOND_DIFF,
            "Amplifier::pan step (-1.0 -> +1.0) produced click max |Δ²y| = {worst:.5} >= {MAX_STEP_SECOND_DIFF}"
        );
    }

    // 2. StereoImagerNode::width step (0.0 -> 2.0) on 440 Hz sine
    {
        let mut si = StereoImagerNode::default();
        let (d2_l, d2_r) = measure_param_step_max_d2(&mut si, "width", 0.0, 2.0, &mut pool);
        let worst = d2_l.max(d2_r);
        assert!(
            worst < MAX_STEP_SECOND_DIFF,
            "StereoImager::width step (0.0 -> 2.0) produced click max |Δ²y| = {worst:.5} >= {MAX_STEP_SECOND_DIFF}"
        );
    }

    // 3. DistortionNode::mix step (0.0 -> 1.0) on 440 Hz sine (both 2x oversampled and 1x)
    for &oversample_val in &[1.0_f32, 0.0_f32] {
        let mut dist = DistortionNode::default();
        dist.set_parameter("drive", DataValue::Control(0.8));
        dist.set_parameter("oversample", DataValue::Control(oversample_val));
        let (d2_l, d2_r) = measure_param_step_max_d2(&mut dist, "mix", 0.0, 1.0, &mut pool);
        let worst = d2_l.max(d2_r);
        assert!(
            worst < MAX_STEP_SECOND_DIFF,
            "Distortion::mix (oversample={oversample_val}) step (0.0 -> 1.0) produced click max |Δ²y| = {worst:.5} >= {MAX_STEP_SECOND_DIFF}"
        );
    }
}

const AMM_PORT_COUNT: usize = 16;
const AMM_TEST_FRAMES: usize = 64;
const AMM_TEST_CHANNELS: usize = 2;

fn build_amm_multiroute_inputs(pool: &mut AudioBufferPool) -> (DataBatch, [Vec<f32>; 3]) {
    let mut batch = DataBatch::with_capacity_and_pool(AMM_PORT_COUNT, pool);
    let mut refs = [Vec::new(), Vec::new(), Vec::new()];
    for port in 0..AMM_PORT_COUNT {
        if port < 4 {
            let mut buf = pool.get_audio_buffer(AMM_TEST_FRAMES, AMM_TEST_CHANNELS);
            let raw = buf.as_raw_mut();
            for f in 0..AMM_TEST_FRAMES {
                let ph = (f as f32) / (AMM_TEST_FRAMES as f32) * core::f32::consts::TAU;
                let (s_l, s_r) = match port {
                    0 => (0.85 * (ph + 0.25).sin(), -0.65 * (ph + 0.7).cos()),
                    1 => (0.70 * (2.0 * ph + 0.9).cos(), 0.55 * (2.0 * ph - 0.3).sin()),
                    2 => (
                        0.60 * (3.0 * ph - 0.5).sin(),
                        -0.45 * (3.0 * ph + 1.1).cos(),
                    ),
                    _ => (0.95, -0.95),
                };
                raw[f * 2] = s_l;
                raw[f * 2 + 1] = s_r;
            }
            if let Some(slot) = refs.get_mut(port) {
                slot.extend_from_slice(buf.as_raw());
            }
            batch.push(DataValue::Audio(buf));
        } else {
            batch.push(DataValue::None);
        }
    }
    (batch, refs)
}

fn configure_amm_multiroute(node: &mut AudioModMatrixNode) {
    for (p, v) in [
        ("m0_0", 0.5),
        ("m0_1", -0.75),
        ("m0_2", -0.5),
        ("m0_3", 0.9),
    ] {
        node.set_parameter(p, DataValue::Control(v));
    }
    node.set_route_polarity(0, 1, PolarityMode::Unipolar);
    node.set_route_curve(0, 2, ScalingCurve::Exponential);
    node.mute_source(3, true);
    node.set_parameter("m1_1", DataValue::Control(0.625));
    node.set_route_polarity(1, 1, PolarityMode::Unipolar);
    node.set_parameter("m2_2", DataValue::Control(0.25));
    node.set_parameter("m5_6", DataValue::Control(0.8));
}

#[must_use]
fn audio_port_buf(batch: &DataBatch, port: usize) -> &tonband::graph::AudioBuffer {
    let Some(DataValue::Audio(buf)) = batch.get(port) else {
        panic!("Expected audio buffer on port {port}");
    };
    buf
}

#[test]
fn test_ml80_audio_mod_matrix_multiroute_bit_identical_and_reset() {
    let _serial = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(256);

    let mut amm = AudioModMatrixNode::default();
    amm.activate(f64::from(SAMPLE_RATE_48K), AMM_TEST_FRAMES);
    configure_amm_multiroute(&mut amm);

    let ctx0 = ProcessContext::new(SAMPLE_RATE_48K, AMM_TEST_CHANNELS, 0);
    let (in_b0, refs_b0) = build_amm_multiroute_inputs(&mut pool);
    let (out_b0, alloc_cnt, alloc_bytes) = {
        let _scope = RtAllocScope::enter();
        let out = amm.process_buffer(in_b0, AMM_TEST_FRAMES, &mut pool, &ctx0);
        let (cnt, bytes) = RtAllocScope::alloc_stats();
        (out, cnt, bytes)
    };
    assert_eq!(alloc_cnt, 0, "Block 0 allocs={alloc_cnt} ({alloc_bytes} B)");
    assert_eq!(out_b0.len(), AMM_PORT_COUNT);

    let (r0_raw, r1_raw) = (
        audio_port_buf(&out_b0, 0).as_raw(),
        audio_port_buf(&out_b0, 1).as_raw(),
    );
    for k in 0..(AMM_TEST_FRAMES * AMM_TEST_CHANNELS) {
        let u1 = refs_b0[1][k] * (-0.75_f32);
        let exp_r0 =
            (refs_b0[0][k] * 0.5_f32 + if u1 > 0.0 { u1 } else { 0.0 }) + refs_b0[2][k] * (-0.25);
        assert_eq!(r0_raw[k].to_bits(), exp_r0.to_bits());
        let u_r1 = refs_b0[1][k] * 0.625_f32;
        let exp_r1 = if u_r1 > 0.0 { u_r1 } else { 0.0 };
        assert_eq!(r1_raw[k].to_bits(), exp_r1.to_bits());
    }
    for idle_port in 3..AMM_PORT_COUNT {
        let idle_buf = audio_port_buf(&out_b0, idle_port);
        assert!(idle_buf.is_silent());
        assert!(
            idle_buf
                .as_raw()
                .iter()
                .all(|s| s.to_bits() == 0.0_f32.to_bits())
        );
    }
    recycle_batch(out_b0, &mut pool);

    // Block 1: smoothed `m2_0` (0.0 -> 0.5) + settled `m2_2` (0.25) on Row 2.
    let mut ramp_only = AudioModMatrixNode::default();
    ramp_only.activate(f64::from(SAMPLE_RATE_48K), AMM_TEST_FRAMES);
    let (in_r0, _r0) = build_amm_multiroute_inputs(&mut pool);
    recycle_batch(
        ramp_only.process_buffer(in_r0, AMM_TEST_FRAMES, &mut pool, &ctx0),
        &mut pool,
    );
    amm.set_parameter("m2_0", DataValue::Control(0.5));
    ramp_only.set_parameter("m2_0", DataValue::Control(0.5));

    let ctx1 = ProcessContext::new(SAMPLE_RATE_48K, AMM_TEST_CHANNELS, AMM_TEST_FRAMES as u64);
    let (in_b1, refs_b1) = build_amm_multiroute_inputs(&mut pool);
    let (in_r1, _r1) = build_amm_multiroute_inputs(&mut pool);
    let out_b1 = amm.process_buffer(in_b1, AMM_TEST_FRAMES, &mut pool, &ctx1);
    let out_r1 = ramp_only.process_buffer(in_r1, AMM_TEST_FRAMES, &mut pool, &ctx1);
    let (dual_r2, ramp_r2) = (
        audio_port_buf(&out_b1, 2).as_raw(),
        audio_port_buf(&out_r1, 2).as_raw(),
    );
    for k in 0..(AMM_TEST_FRAMES * AMM_TEST_CHANNELS) {
        let exp_r2 = ramp_r2[k] + refs_b1[2][k] * 0.25_f32;
        assert_eq!(dual_r2[k].to_bits(), exp_r2.to_bits());
    }
    recycle_batch(out_b1, &mut pool);
    recycle_batch(out_r1, &mut pool);

    // Dirty at 96 kHz, reset(), and verify 100% bit-identical 16-port output vs fresh node.
    amm.set_parameter("m0_0", DataValue::Control(-4.0));
    amm.set_parameter("m2_0", DataValue::Control(0.0));
    let ctx_96k = ProcessContext::new(96_000.0, AMM_TEST_CHANNELS, 0);
    let (in_dirty, _d) = build_amm_multiroute_inputs(&mut pool);
    recycle_batch(
        amm.process_buffer(in_dirty, AMM_TEST_FRAMES, &mut pool, &ctx_96k),
        &mut pool,
    );
    configure_amm_multiroute(&mut amm);
    amm.reset();

    let mut fresh = AudioModMatrixNode::default();
    fresh.activate(f64::from(SAMPLE_RATE_48K), AMM_TEST_FRAMES);
    configure_amm_multiroute(&mut fresh);

    let (in_ar, _ar) = build_amm_multiroute_inputs(&mut pool);
    let (in_fr, _fr) = build_amm_multiroute_inputs(&mut pool);
    let out_reset = amm.process_buffer(in_ar, AMM_TEST_FRAMES, &mut pool, &ctx0);
    let out_fresh = fresh.process_buffer(in_fr, AMM_TEST_FRAMES, &mut pool, &ctx0);
    for port in 0..AMM_PORT_COUNT {
        let (b_res, b_fr) = (
            audio_port_buf(&out_reset, port),
            audio_port_buf(&out_fresh, port),
        );
        assert_eq!(b_res.is_silent(), b_fr.is_silent());
        for (&a, &b) in b_res.as_raw().iter().zip(b_fr.as_raw().iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
    recycle_batch(out_reset, &mut pool);
    recycle_batch(out_fresh, &mut pool);
}
