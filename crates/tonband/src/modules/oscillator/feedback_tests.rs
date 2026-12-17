use alloc::{boxed::Box, vec, vec::Vec};

use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

#[test]
fn test_oscillator_extreme_and_non_finite_modulation_stays_bounded_and_recovers() {
    const FRAMES: usize = 128;
    const SR: f64 = 48_000.0;
    const MAX_ABS_OUTPUT: f32 = 1.6;
    const PATHOLOGICAL: [f32; 8] = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1.0e-40,
        -1.0e-40,
        1.0e6,
        -1.0e6,
        0.0,
    ];

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate: SR,
        channels: 1,
        ..Default::default()
    };

    for oversample in [0.0_f32, 1.0_f32] {
        for waveform in [0.0_f32, 1.0_f32, 2.0_f32, 3.0_f32] {
            let mut osc = OscillatorNode::default();

            let mut fill_pattern = |shift: usize| {
                let mut buf = pool.get_audio_buffer(FRAMES, 1);
                for (i, slot) in buf.as_raw_mut().iter_mut().enumerate() {
                    *slot = PATHOLOGICAL[(i + shift) % PATHOLOGICAL.len()];
                }
                buf
            };

            let inputs = DataBatch::new(vec![
                DataValue::Audio(fill_pattern(0)),
                DataValue::Audio(fill_pattern(1)),
                DataValue::Control(waveform),
                DataValue::Control(oversample),
                DataValue::Audio(fill_pattern(2)),
                DataValue::Audio(fill_pattern(3)),
            ]);
            let out = osc.process_buffer(inputs, FRAMES, &mut pool, &context);
            let DataValue::Audio(buf) = &out[0] else {
                panic!("Expected audio output");
            };
            for (idx, &s) in buf.as_raw().iter().enumerate() {
                assert!(
                    s.is_finite() && s.abs() <= MAX_ABS_OUTPUT,
                    "Non-finite or unbounded sample at idx={idx} (wf={waveform}, os={oversample}): {s}"
                );
            }
            out.return_to_pool(&mut pool);

            // Explicitly exercise `+Inf * 0.0` on `fm * fm_depth`.
            let mut inf_fm = pool.get_audio_buffer(FRAMES, 1);
            inf_fm.as_raw_mut().fill(f32::INFINITY);
            let out_inf = osc.process_buffer(
                DataBatch::new(vec![
                    DataValue::Control(440.0),
                    DataValue::Control(0.5),
                    DataValue::Control(waveform),
                    DataValue::Control(oversample),
                    DataValue::Audio(inf_fm),
                    DataValue::Control(0.0),
                ]),
                FRAMES,
                &mut pool,
                &context,
            );
            let DataValue::Audio(inf_buf) = &out_inf[0] else {
                panic!("Expected audio output");
            };
            assert!(
                inf_buf
                    .as_raw()
                    .iter()
                    .all(|s| s.is_finite() && s.abs() <= MAX_ABS_OUTPUT),
                "Inf * 0.0 FM produced non-finite/unbounded output (wf={waveform}, os={oversample})"
            );
            out_inf.return_to_pool(&mut pool);

            // Verify full recovery once clean control inputs return (no latched NaN in smoothers).
            let mut peak = 0.0_f32;
            for _ in 0..3 {
                let clean = osc.process_buffer(
                    DataBatch::new(vec![
                        DataValue::Control(440.0),
                        DataValue::Control(0.5),
                        DataValue::Control(waveform),
                        DataValue::Control(oversample),
                        DataValue::Control(0.0),
                        DataValue::Control(1.0),
                    ]),
                    FRAMES,
                    &mut pool,
                    &context,
                );
                let DataValue::Audio(cbuf) = &clean[0] else {
                    panic!("Expected audio output");
                };
                for &s in cbuf.as_raw() {
                    assert!(
                        s.is_finite(),
                        "Latched non-finite sample after recovery: {s}"
                    );
                    peak = peak.max(s.abs());
                }
                clean.return_to_pool(&mut pool);
            }
            assert!(
                peak > 0.75,
                "Oscillator failed to recover full amplitude (wf={waveform}, os={oversample}, peak={peak})"
            );
        }
    }

    #[cfg(feature = "simd")]
    {
        use wide::f32x8;
        let mut lite = crate::dsp::oscillator::LiteOscillator::default();
        let bad_pw = f32x8::from_array([
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -10.0,
            10.0,
            0.0,
            1.0,
            0.5,
        ]);
        let lanes: [f32; 8] = lite
            .process_vector_pw(
                f32x8::splat(440.0 / 48_000.0),
                bad_pw,
                crate::data_model::Waveform::Square,
            )
            .into();
        for (i, s) in lanes.iter().enumerate() {
            assert!(
                s.is_finite() && s.abs() <= 1.0,
                "SIMD square lane {i} leaked non-finite/unbounded sample: {s}"
            );
        }
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_hot_and_oversampled_square_audio_on_freq_stays_in_fm_mode() {
    const FRAMES: usize = 512;
    const SR: f64 = 48_000.0;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate: SR,
        channels: 1,
        ..Default::default()
    };

    // Peak 1.25 covers oversampled square/saw Gibbs ringing; peak 3.5 covers hot +11 dBFS audio.
    for mod_amp in [1.25_f32, 3.5_f32] {
        let mut osc = OscillatorNode::default();
        let mut zero_crossings = 0usize;
        let mut prev = 0.0_f32;
        for block in 0..3 {
            let mut mod_buf = pool.get_audio_buffer(FRAMES, 1);
            for (i, slot) in mod_buf.as_raw_mut().iter_mut().enumerate() {
                let t = (block * FRAMES + i) as f32 / SR as f32;
                *slot = libm::sinf(core::f32::consts::TAU * 60.0 * t) * mod_amp;
            }
            let out = osc.process_buffer(
                DataBatch::new(vec![DataValue::Audio(mod_buf)]),
                FRAMES,
                &mut pool,
                &context,
            );
            let DataValue::Audio(buf) = &out[0] else {
                panic!("Expected audio output");
            };
            for &s in buf.as_raw() {
                assert!(
                    s.is_finite(),
                    "Non-finite output for mod_amp={mod_amp}: {s}"
                );
                if block >= 1 && ((prev <= 0.0 && s > 0.0) || (prev >= 0.0 && s < 0.0)) {
                    zero_crossings += 1;
                }
                prev = s;
            }
            out.return_to_pool(&mut pool);
        }
        // Raw 1.25–3.5 Hz DC mode would have <= 1 zero crossing over 21.3 ms; 440 Hz FM has > 8.
        assert!(
            zero_crossings >= 8,
            "Hot bipolar audio (amp={mod_amp}) collapsed out of FM mode (zero_crossings={zero_crossings})"
        );
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_engine_feedback_storage_sanitizes_nan_inf_subnormals_and_runaway_gain() {
    use crate::{
        commands::{AudioCommand, RenderWire},
        engine::AudioThreadState,
        graph::{NodeId, Wire},
        scheduler::GraphScheduler,
    };

    const FRAMES: usize = 128;
    const SR: f64 = 48_000.0;
    const FEEDBACK_RAIL: f32 = 64.0;

    struct LocalCmdRx(core::cell::RefCell<alloc::collections::VecDeque<AudioCommand>>);

    impl crate::queues::CommandReceiver for LocalCmdRx {
        fn try_receive(&self) -> Option<AudioCommand> {
            self.0.borrow_mut().pop_front()
        }
    }

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let osc_id = NodeId::new();
    let osc_def = OscillatorNode::default().definition();
    let wires = vec![
        Wire {
            output_node: osc_id,
            output_port: 0,
            input_node: osc_id,
            input_port: 4, // fm
        },
        Wire {
            output_node: osc_id,
            output_port: 0,
            input_node: osc_id,
            input_port: 1, // pw
        },
    ];
    let mut scheduler = GraphScheduler::new();
    scheduler.analyze_graph(&[osc_id], &wires);

    let mut osc = OscillatorNode::default();
    osc.waveform = 2.0; // Square (exercises pw)
    osc.oversample = 1.0; // 2x oversampled
    osc.fm_depth = 4.0; // Maximum 4-octave exponential self-FM

    let mut state = AudioThreadState::new(1, SR);
    let rx = LocalCmdRx(core::cell::RefCell::new(
        alloc::collections::VecDeque::from(vec![
            AudioCommand::SpawnNode(osc_id, Box::new(osc)),
            AudioCommand::SetMasterOutput(Some(osc_id)),
            AudioCommand::UpdateTopology {
                wires: vec![
                    RenderWire {
                        source: osc_id,
                        source_port: 0,
                        target: osc_id,
                        target_port: 4,
                        feedback: true,
                    },
                    RenderWire {
                        source: osc_id,
                        source_port: 0,
                        target: osc_id,
                        target_port: 1,
                        feedback: true,
                    },
                ],
                execution_order: scheduler.execution_order,
                definitions: vec![(osc_id, osc_def)],
                modulations: Vec::new(),
            },
        ]),
    ));

    let mut out_block = vec![0.0_f32; FRAMES];
    state.process(&mut out_block, None, &rx);

    // Directly poison every feedback slot with NaN, +/-Inf, subnormals, and runaway +/-10_000.
    let fb_indices: Vec<usize> = state.feedback_storage.keys().copied().collect();
    assert!(!fb_indices.is_empty(), "Expected active feedback slot");
    for idx in &fb_indices {
        if let Some(DataValue::Audio(fb)) = state.feedback_storage.get_mut(idx) {
            let raw = fb.as_raw_mut();
            raw[0] = f32::NAN;
            raw[1] = f32::INFINITY;
            raw[2] = f32::NEG_INFINITY;
            raw[3] = 1.0e-38;
            raw[4] = -1.0e-38;
            raw[5] = 10_000.0;
            raw[6] = -10_000.0;
            raw[7] = 0.5;
            fb.gain = f32::NAN;
            fb.pan = f32::INFINITY;
        }
    }

    // Verify `collect_node_inputs` sanitizes the poisoned feedback slot deterministically.
    let dense_id = state.resolve_dense_id(osc_id).expect("osc dense id");
    let collected = state.collect_node_inputs(dense_id);
    let Some(DataValue::Audio(sanitized)) = collected.get(4) else {
        panic!("Expected sanitized audio feedback on fm port");
    };
    let sraw = sanitized.as_raw();
    assert_eq!(sraw[0], 0.0, "NaN must sanitize to 0.0");
    assert_eq!(sraw[1], 0.0, "+Inf must sanitize to 0.0");
    assert_eq!(sraw[2], 0.0, "-Inf must sanitize to 0.0");
    assert_eq!(sraw[3], 0.0, "positive subnormal must flush to 0.0");
    assert_eq!(sraw[4], 0.0, "negative subnormal must flush to 0.0");
    assert_eq!(sraw[5], FEEDBACK_RAIL, "+10_000 must clamp to +64.0");
    assert_eq!(sraw[6], -FEEDBACK_RAIL, "-10_000 must clamp to -64.0");
    assert_eq!(sraw[7], 0.5, "normal sample must pass bit-identically");
    assert_eq!(sanitized.gain, 0.0, "NaN gain must sanitize to 0.0");
    assert_eq!(sanitized.pan, 0.0, "+Inf pan must sanitize to 0.0");
    collected.return_to_pool(&mut state.pool);

    // Run 32 consecutive blocks of max-depth 2x-oversampled square self-FM + self-PWM.
    let mut peak = 0.0_f32;
    for block in 0..32 {
        out_block.fill(0.0);
        state.process(&mut out_block, None, &rx);
        for (i, &s) in out_block.iter().enumerate() {
            assert!(
                s.is_finite() && s.abs() <= 1.6,
                "Unstable self-feedback sample block={block} idx={i}: {s}"
            );
            peak = peak.max(s.abs());
        }
    }
    assert!(
        peak > 0.5,
        "Self-feedback oscillator went silent (peak={peak})"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}
