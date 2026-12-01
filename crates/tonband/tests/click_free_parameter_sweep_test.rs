//! Integration tests for M1.3 (lock-free `UpdateParam` fast path),
//! M1.4 (per-sample parameter smoothing across `ZdfFilterNode`, `SallenKeyNode`,
//! `LadderFilterNode`, `EqNode`, and `DelayNode`), and
//! M1.5 (click-free graph hot-swap with state preservation and 5 ms equal-power crossfade).

use core::f32::consts::TAU;

use tonband::{
    AudioBufferPool, AudioCommand, AudioThreadState, CommandQueue, DataBatch, DataValue, GraphNode,
    NodeId, ProcessContext,
    commands::RenderWire,
    graph::ExecutionUnit,
    modules::{
        delay::DelayNode,
        eq::EqNode,
        ladder_filter::LadderFilterNode,
        oscillator::OscillatorNode,
        output::OutputNode,
        reverb::ReverbNode,
        zdf_filter::{
            Ms20Filter, PARAM_CUTOFF, PARAM_RESONANCE, SallenKeyMode, SallenKeyNode, ZdfFilterNode,
            ZdfFilterType,
        },
    },
};

const SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 64;
/// Linear second-derivative click ceiling (`< 0.05` linear, and `< -45 dBFS` ≈ `0.00562`).
const CLICK_THRESHOLD_LINEAR: f32 = 0.05;
const CLICK_THRESHOLD_MINUS_45_DBFS: f32 = 0.005_623;

/// Generates a continuous band-limited 110 Hz sawtooth sample at `sample_idx`.
#[inline]
fn bandlimited_saw_110hz(sample_idx: usize, sample_rate: f32) -> f32 {
    let f0 = 110.0_f32;
    let t = (sample_idx as f32) / sample_rate;
    let mut acc = 0.0_f32;
    // Sum first 10 harmonics with 1/k rolloff so the steady-state waveform is a rich saw
    // without raw 1-sample Nyquist wraparound discontinuities.
    let mut k = 1usize;
    while k <= 10 {
        let sign = if k.is_multiple_of(2) { -1.0 } else { 1.0 };
        let kf = k as f32;
        acc += sign * libm::sinf(TAU * (f0 * kf) * t) / kf;
        k += 1;
    }
    acc * (0.35 * 2.0 / core::f32::consts::PI)
}

/// Computes the maximum sample-to-sample second derivative `|x[n] - 2*x[n-1] + x[n-2]|`
/// across `samples[start_idx..]`.
fn max_second_derivative(samples: &[f32], start_idx: usize) -> (f32, usize) {
    let mut max_d2 = 0.0_f32;
    let mut max_idx = start_idx;
    let begin = start_idx.max(2);
    for n in begin..samples.len() {
        let d2 = (samples[n] - 2.0 * samples[n - 1] + samples[n - 2]).abs();
        if d2 > max_d2 {
            max_d2 = d2;
            max_idx = n;
        }
    }
    (max_d2, max_idx)
}

#[test]
fn test_m1_4_zdf_sallen_key_and_ladder_cutoff_step_sweep_is_click_free() {
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);
    ctx.channels = 1;

    // 500 ms total at 48 kHz = 24,000 samples (375 blocks of 64 frames)
    let total_blocks = 375usize;
    let step_up_block = 110usize; // ~146 ms: step 80 Hz -> 12000 Hz
    let step_down_block = 240usize; // ~320 ms: step 12000 Hz -> 80 Hz

    // 1. ZdfFilterNode (SvfLowpass)
    {
        let mut zdf = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
        zdf.set_parameter(PARAM_CUTOFF, DataValue::Control(80.0));
        zdf.set_parameter(PARAM_RESONANCE, DataValue::Control(0.55));

        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES);
        for blk in 0..total_blocks {
            if blk == step_up_block {
                let (s1_before, s2_before) = zdf.integrator_states(0);
                assert!(
                    s1_before.abs() > 1e-6 || s2_before.abs() > 1e-6,
                    "ZdfFilterNode integrators should be active before cutoff step"
                );
                zdf.set_parameter(PARAM_CUTOFF, DataValue::Control(12_000.0));
                assert_eq!(
                    zdf.integrator_states(0),
                    (s1_before, s2_before),
                    "set_parameter must not reset ZdfFilterNode integrator states"
                );
            } else if blk == step_down_block {
                let state_before = zdf.integrator_states(0);
                zdf.set_parameter(PARAM_CUTOFF, DataValue::Control(80.0));
                assert_eq!(
                    zdf.integrator_states(0),
                    state_before,
                    "set_parameter must not reset ZdfFilterNode integrator states on step down"
                );
            }

            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 1);
            for f in 0..BLOCK_FRAMES {
                let sample = bandlimited_saw_110hz(blk * BLOCK_FRAMES + f, SAMPLE_RATE);
                assert!(in_buf.set(f, 0, sample).is_ok());
            }
            let mut batch = DataBatch::default();
            batch.push(DataValue::Audio(in_buf));
            let mut out = zdf.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let Some(out_buf) = out.take_audio(0, &mut pool) else {
                panic!("Expected ZdfFilterNode audio output");
            };
            rendered.extend_from_slice(out_buf.as_raw());
            pool.return_audio_buffer(out_buf);
        }

        let (max_d2, max_idx) = max_second_derivative(&rendered, 256);
        assert!(
            max_d2 < CLICK_THRESHOLD_MINUS_45_DBFS,
            "ZdfFilterNode cutoff sweep 80 -> 12000 -> 80 Hz produced click at sample {max_idx}: |d^2 x| = {max_d2:.6} (expected < {CLICK_THRESHOLD_MINUS_45_DBFS})"
        );
    }

    // 2. SallenKeyNode / Ms20Filter (Korg-35 2-pole Sallen-Key Low-Pass)
    {
        let mut sk = Ms20Filter::new(SallenKeyMode::LowPass12);
        sk.set_parameter(PARAM_CUTOFF, DataValue::Control(80.0));
        sk.set_parameter(PARAM_RESONANCE, DataValue::Control(0.55));

        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES);
        for blk in 0..total_blocks {
            if blk == step_up_block {
                let state_before = sk.integrator_states(0);
                assert!(
                    state_before.0.abs() > 1e-6 || state_before.1.abs() > 1e-6,
                    "SallenKeyNode integrators should be active before cutoff step"
                );
                sk.set_parameter(PARAM_CUTOFF, DataValue::Control(12_000.0));
                assert_eq!(
                    sk.integrator_states(0),
                    state_before,
                    "set_parameter must not reset SallenKeyNode integrator states"
                );
            } else if blk == step_down_block {
                let state_before = sk.integrator_states(0);
                sk.set_parameter(PARAM_CUTOFF, DataValue::Control(80.0));
                assert_eq!(
                    sk.integrator_states(0),
                    state_before,
                    "set_parameter must not reset SallenKeyNode integrator states on step down"
                );
            }

            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 1);
            for f in 0..BLOCK_FRAMES {
                let sample = bandlimited_saw_110hz(blk * BLOCK_FRAMES + f, SAMPLE_RATE);
                assert!(in_buf.set(f, 0, sample).is_ok());
            }
            let mut batch = DataBatch::default();
            batch.push(DataValue::Audio(in_buf));
            let mut out = sk.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let Some(out_buf) = out.take_audio(0, &mut pool) else {
                panic!("Expected SallenKeyNode audio output");
            };
            rendered.extend_from_slice(out_buf.as_raw());
            pool.return_audio_buffer(out_buf);
        }

        let (max_d2, max_idx) = max_second_derivative(&rendered, 256);
        assert!(
            max_d2 < CLICK_THRESHOLD_MINUS_45_DBFS,
            "SallenKeyNode (Ms20Filter) cutoff sweep 80 -> 12000 -> 80 Hz produced click at sample {max_idx}: |d^2 x| = {max_d2:.6} (expected < {CLICK_THRESHOLD_MINUS_45_DBFS})"
        );
    }

    // 3. LadderFilterNode (4-pole Moog transistor ladder)
    {
        let mut ladder = LadderFilterNode::default();
        ladder.activate_impl(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        ladder.set_parameter("oversample", DataValue::Control(0.0));
        ladder.set_parameter("cutoff", DataValue::Control(80.0));
        ladder.set_parameter("resonance", DataValue::Control(1.8));

        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES);
        for blk in 0..total_blocks {
            if blk == step_up_block {
                let state_before = ladder.integrator_states(0);
                assert!(
                    state_before.0.abs() > 1e-6 || state_before.1.abs() > 1e-6,
                    "LadderFilterNode integrators should be active before cutoff step"
                );
                ladder.set_parameter("cutoff", DataValue::Control(12_000.0));
                assert_eq!(
                    ladder.integrator_states(0),
                    state_before,
                    "set_parameter must not reset LadderFilterNode integrator states"
                );
            } else if blk == step_down_block {
                let state_before = ladder.integrator_states(0);
                ladder.set_parameter("cutoff", DataValue::Control(80.0));
                assert_eq!(
                    ladder.integrator_states(0),
                    state_before,
                    "set_parameter must not reset LadderFilterNode integrator states on step down"
                );
            }

            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 1);
            for f in 0..BLOCK_FRAMES {
                let sample = bandlimited_saw_110hz(blk * BLOCK_FRAMES + f, SAMPLE_RATE);
                assert!(in_buf.set(f, 0, sample).is_ok());
            }
            let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
            batch.push_with_pool(DataValue::Audio(in_buf), &mut pool);
            let mut out = ladder.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let Some(out_buf) = out.take_audio(0, &mut pool) else {
                panic!("Expected LadderFilterNode audio output");
            };
            rendered.extend_from_slice(out_buf.as_raw());
            pool.return_audio_buffer(out_buf);
        }

        let (max_d2, max_idx) = max_second_derivative(&rendered, 256);
        assert!(
            max_d2 < CLICK_THRESHOLD_MINUS_45_DBFS,
            "LadderFilterNode cutoff sweep 80 -> 12000 -> 80 Hz produced click at sample {max_idx}: |d^2 x| = {max_d2:.6} (expected < {CLICK_THRESHOLD_MINUS_45_DBFS})"
        );
    }
}

#[test]
fn test_m1_4_eq_and_delay_per_sample_parameter_smoothing() {
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);
    ctx.channels = 1;

    let total_blocks = 200usize;

    // 1. EqNode band gain step: 0 dB -> +12 dB -> -12 dB
    {
        let mut eq = EqNode::default();
        eq.activate_impl(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES);

        for blk in 0..total_blocks {
            if blk == 60 {
                eq.set_parameter("low_gain", DataValue::Control(12.0));
                eq.set_parameter("peak1_gain", DataValue::Control(10.0));
            } else if blk == 130 {
                eq.set_parameter("low_gain", DataValue::Control(-12.0));
                eq.set_parameter("peak1_gain", DataValue::Control(-10.0));
            }
            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 1);
            for f in 0..BLOCK_FRAMES {
                let sample = 0.25 * bandlimited_saw_110hz(blk * BLOCK_FRAMES + f, SAMPLE_RATE);
                assert!(in_buf.set(f, 0, sample).is_ok());
            }
            let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
            batch.push_with_pool(DataValue::Audio(in_buf), &mut pool);
            let mut out = eq.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let Some(out_buf) = out.take_audio(0, &mut pool) else {
                panic!("Expected EqNode audio output");
            };
            rendered.extend_from_slice(out_buf.as_raw());
            pool.return_audio_buffer(out_buf);
        }

        let (max_d2, max_idx) = max_second_derivative(&rendered, 256);
        assert!(
            max_d2 < CLICK_THRESHOLD_LINEAR,
            "EqNode band gain step produced click at sample {max_idx}: |d^2 x| = {max_d2:.6}"
        );
    }

    // 2. DelayNode wet/dry mix step: 0.0 -> 1.0 -> 0.0
    {
        let mut delay = DelayNode::new();
        delay.set_parameter("time", DataValue::Control(0.05));
        delay.set_parameter("feedback", DataValue::Control(0.35));
        delay.set_parameter("mix", DataValue::Control(0.0));
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES);

        for blk in 0..total_blocks {
            if blk == 60 {
                delay.set_parameter("mix", DataValue::Control(1.0));
            } else if blk == 130 {
                delay.set_parameter("mix", DataValue::Control(0.0));
            }
            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 1);
            for f in 0..BLOCK_FRAMES {
                let sample = bandlimited_saw_110hz(blk * BLOCK_FRAMES + f, SAMPLE_RATE);
                assert!(in_buf.set(f, 0, sample).is_ok());
            }
            let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
            batch.push_with_pool(DataValue::Audio(in_buf), &mut pool);
            let mut out = delay.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let Some(out_buf) = out.take_audio(0, &mut pool) else {
                panic!("Expected DelayNode audio output");
            };
            rendered.extend_from_slice(out_buf.as_raw());
            pool.return_audio_buffer(out_buf);
        }

        let (max_d2, max_idx) = max_second_derivative(&rendered, 256);
        assert!(
            max_d2 < CLICK_THRESHOLD_LINEAR,
            "DelayNode mix step produced click at sample {max_idx}: |d^2 x| = {max_d2:.6}"
        );
    }
}

#[test]
fn test_m1_3_lock_free_120_update_param_events_zero_graph_rebuilds() {
    let cmd_q = CommandQueue::new();
    let mut state = AudioThreadState::new(1, f64::from(SAMPLE_RATE));

    let osc_id = NodeId::new();
    let flt_id = NodeId::new();
    let out_id = NodeId::new();

    let mut osc = OscillatorNode::new(None);
    osc.set_parameter("freq", DataValue::Control(110.0));
    osc.set_parameter("waveform", DataValue::Control(0.0)); // Sine 110 Hz for strict phase-continuity check

    let mut flt = SallenKeyNode::new(SallenKeyMode::LowPass12);
    flt.set_parameter(PARAM_CUTOFF, DataValue::Control(80.0));
    flt.set_parameter(PARAM_RESONANCE, DataValue::Control(0.5));

    let out_node = OutputNode::new(None);
    let osc_def = osc.definition();
    let flt_def = flt.definition();
    let out_def = out_node.definition();

    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(osc_id, Box::new(osc)))
            .is_ok()
    );
    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(flt_id, Box::new(flt)))
            .is_ok()
    );
    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(out_id, Box::new(out_node)))
            .is_ok()
    );
    assert!(
        cmd_q
            .push(AudioCommand::SetMasterOutput(Some(out_id)))
            .is_ok()
    );
    cmd_q
        .push(AudioCommand::UpdateTopology {
            wires: vec![
                RenderWire {
                    source: osc_id,
                    source_port: 0,
                    target: flt_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: flt_id,
                    source_port: 0,
                    target: out_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc_id)],
                vec![ExecutionUnit::Node(flt_id)],
                vec![ExecutionUnit::Node(out_id)],
            ],
            definitions: vec![(osc_id, osc_def), (flt_id, flt_def), (out_id, out_def)],
            modulations: Vec::new(),
        })
        .expect("push initial UpdateTopology");

    // Warmup initial build (4 blocks)
    let mut block_out = [0.0_f32; BLOCK_FRAMES];
    for _ in 0..4 {
        state.process(&mut block_out, None, &cmd_q);
    }
    let initial_rebuilds = state.topology_rebuild_count();
    assert_eq!(
        initial_rebuilds, 1,
        "Initial graph setup should build topology once"
    );

    // 1 second at 48 kHz = 48,000 samples = 750 blocks of 64 frames.
    // Send 120 UpdateParam commands spaced across the 1-second render (every ~6 blocks).
    let total_blocks = 750usize;
    let mut param_updates_sent = 0usize;
    let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES);

    for blk in 0..total_blocks {
        if blk % 6 == 0 && param_updates_sent < 120 {
            let progress = (param_updates_sent as f32) / 119.0;
            // Triangle sweep in log2 frequency from 80 Hz -> 12,000 Hz -> 80 Hz
            let tri = if progress <= 0.5 {
                progress * 2.0
            } else {
                (1.0 - progress) * 2.0
            };
            let min_log = libm::log2f(80.0);
            let max_log = libm::log2f(12_000.0);
            let target_fc = libm::exp2f(min_log + tri * (max_log - min_log));

            assert!(
                cmd_q
                    .push(AudioCommand::UpdateParam(
                        flt_id,
                        PARAM_CUTOFF.into(),
                        target_fc,
                    ))
                    .is_ok()
            );
            param_updates_sent += 1;
        }

        state.process(&mut block_out, None, &cmd_q);
        rendered.extend_from_slice(&block_out);
    }

    assert_eq!(
        param_updates_sent, 120,
        "Must have sent exactly 120 UpdateParam commands"
    );
    assert_eq!(
        state.topology_rebuild_count(),
        initial_rebuilds,
        "120 rapid UpdateParam commands must trigger 0 graph rebuilds"
    );

    let (max_d2, max_idx) = max_second_derivative(&rendered, 64);
    assert!(
        max_d2 < CLICK_THRESHOLD_MINUS_45_DBFS,
        "120 rapid UpdateParam events caused discontinuity at sample {max_idx}: |d^2 x| = {max_d2:.6}"
    );
}

#[test]
fn test_m1_5_click_free_graph_hot_swap_with_state_preservation_and_5ms_crossfade() {
    let cmd_q = CommandQueue::new();
    let mut state = AudioThreadState::new(1, f64::from(SAMPLE_RATE));

    let osc_id = NodeId::new();
    let fx_id = NodeId::new();
    let reverb_id = NodeId::new();
    let out_id = NodeId::new();

    let mut osc = OscillatorNode::new(None);
    osc.set_parameter("freq", DataValue::Control(110.0));
    osc.set_parameter("waveform", DataValue::Control(0.0)); // 110 Hz sine wave

    // Effect 1: Low-pass filter at 180 Hz (significant attenuation/phase shift vs dry osc)
    let mut fx_filter = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    fx_filter.set_parameter(PARAM_CUTOFF, DataValue::Control(180.0));
    fx_filter.set_parameter(PARAM_RESONANCE, DataValue::Control(0.4));

    // Effect 2: ReverbNode (mix = 0.3)
    let mut reverb = ReverbNode::default();
    reverb.set_parameter("mix", DataValue::Control(0.3));

    let out_node = OutputNode::new(None);

    let osc_def = osc.definition();
    let fx_def = fx_filter.definition();
    let rev_def = reverb.definition();
    let out_def = out_node.definition();

    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(osc_id, Box::new(osc)))
            .is_ok()
    );
    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(fx_id, Box::new(fx_filter)))
            .is_ok()
    );
    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(reverb_id, Box::new(reverb)))
            .is_ok()
    );
    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(out_id, Box::new(out_node)))
            .is_ok()
    );
    assert!(
        cmd_q
            .push(AudioCommand::SetMasterOutput(Some(out_id)))
            .is_ok()
    );

    // Initial topology: Osc -> Out (dry synth track)
    cmd_q
        .push(AudioCommand::UpdateTopology {
            wires: vec![RenderWire {
                source: osc_id,
                source_port: 0,
                target: out_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc_id)],
                vec![ExecutionUnit::Node(out_id)],
            ],
            definitions: vec![
                (osc_id, osc_def.clone()),
                (fx_id, fx_def.clone()),
                (reverb_id, rev_def.clone()),
                (out_id, out_def.clone()),
            ],
            modulations: Vec::new(),
        })
        .expect("push initial dry UpdateTopology");

    let mut rendered = Vec::new();
    let mut block_out = [0.0_f32; BLOCK_FRAMES];

    // Render 20 blocks (1280 samples); at sample 1280, sin(2*pi*110*1280/48000) ≈ -0.96 (near peak!)
    // An un-crossfaded swap at sample 1280 would jump from -0.96 to 0.0 (|d^2 x| ≈ 0.96).
    for _ in 0..20 {
        state.process(&mut block_out, None, &cmd_q);
        rendered.extend_from_slice(&block_out);
    }

    // Hot-swap 1: Insert Filter + Reverb chain (Osc -> Filter -> Reverb -> Out)
    // Also re-send SpawnNode with same osc_id to verify matching NodeId preserves oscillator phase!
    let mut replacement_osc = OscillatorNode::new(None);
    replacement_osc.set_parameter("freq", DataValue::Control(110.0));
    replacement_osc.set_parameter("waveform", DataValue::Control(0.0));
    assert!(
        cmd_q
            .push(AudioCommand::SpawnNode(osc_id, Box::new(replacement_osc)))
            .is_ok()
    );
    cmd_q
        .push(AudioCommand::UpdateTopology {
            wires: vec![
                RenderWire {
                    source: osc_id,
                    source_port: 0,
                    target: fx_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: fx_id,
                    source_port: 0,
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: reverb_id,
                    source_port: 0,
                    target: out_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc_id)],
                vec![ExecutionUnit::Node(fx_id)],
                vec![ExecutionUnit::Node(reverb_id)],
                vec![ExecutionUnit::Node(out_id)],
            ],
            definitions: vec![
                (osc_id, osc_def.clone()),
                (fx_id, fx_def.clone()),
                (reverb_id, rev_def.clone()),
                (out_id, out_def.clone()),
            ],
            modulations: Vec::new(),
        })
        .expect("push hot-swap 1 UpdateTopology");

    // Render 15 blocks (960 samples > 240-sample 5ms crossfade)
    for blk in 0..15 {
        state.process(&mut block_out, None, &cmd_q);
        if blk == 0 {
            assert_eq!(
                state.topology_crossfade_total_samples, 240,
                "5 ms crossfade at 48 kHz must be 240 samples"
            );
        }
        rendered.extend_from_slice(&block_out);
    }

    // Hot-swap 2: Remove effects (Osc -> Out) while playing
    cmd_q
        .push(AudioCommand::UpdateTopology {
            wires: vec![RenderWire {
                source: osc_id,
                source_port: 0,
                target: out_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc_id)],
                vec![ExecutionUnit::Node(out_id)],
            ],
            definitions: vec![
                (osc_id, osc_def),
                (fx_id, fx_def),
                (reverb_id, rev_def),
                (out_id, out_def),
            ],
            modulations: Vec::new(),
        })
        .expect("push hot-swap 2 UpdateTopology");

    for _ in 0..15 {
        state.process(&mut block_out, None, &cmd_q);
        rendered.extend_from_slice(&block_out);
    }

    let (max_d2, max_idx) = max_second_derivative(&rendered, 128);
    assert!(
        max_d2 < CLICK_THRESHOLD_LINEAR,
        "Topology hot-swap produced discontinuity spike at sample {max_idx}: |d^2 x| = {max_d2:.6} (expected < {CLICK_THRESHOLD_LINEAR})"
    );
}
