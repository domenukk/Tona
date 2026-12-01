use alloc::vec::Vec;

use super::*;
use crate::{
    GraphNode,
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
};

#[test]
fn test_tape_effect_crackle_generates_vinyl_noise_on_silent_input() {
    let mut node = TapeEffectNode {
        mix: 0.0,
        crackle: 1.0,
        ..Default::default()
    };
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48000.0, 2, 0);
    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(pool.get_audio_buffer_zeroed(64, 2)));
    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    let energy: f32 = buf.as_raw().iter().map(|s| s * s).sum();
    assert!(
        energy > 0.0,
        "Crackle at 1.0 must produce non-zero vinyl noise on silent input"
    );
}

#[test]
fn test_tape_saturation_and_hiss() {
    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();

    node.mix = 1.0;
    node.drive = 10.0;
    node.wow_depth = 0.2;
    node.flutter_depth = 0.1;

    let ctx = ProcessContext::new(48000.0, 2, 0);

    let mut batch_silent = DataBatch::new(Vec::default());
    batch_silent.push(DataValue::Audio(pool.get_audio_buffer_zeroed(64, 2)));
    let out_silent = node.process_buffer(batch_silent, 64, &mut pool, &ctx);
    if let Some(DataValue::Audio(out)) = out_silent.get(0) {
        for v in out.as_raw() {
            assert!(!v.is_nan());
        }
    }

    let mut batch_overwhelmed = DataBatch::new(Vec::default());
    let mut buf_overwhelmed = pool.get_audio_buffer_zeroed(64, 2);
    for v in buf_overwhelmed.as_raw_mut() {
        *v = 1000.0;
    }
    batch_overwhelmed.push(DataValue::Audio(buf_overwhelmed));
    let out_over = node.process_buffer(batch_overwhelmed, 64, &mut pool, &ctx);
    if let Some(DataValue::Audio(out)) = out_over.get(0) {
        for v in out.as_raw() {
            assert!(!v.is_nan());
            assert!(v.abs() <= 1.05);
        }
    }
}

#[test]
fn test_wow_flutter_modulation() {
    let mut osc = SineOscillator::new();
    osc.sample_rate = 48000.0;
    let mut min = 1.0f32;
    let mut max = -1.0f32;
    for _ in 0..48000 {
        let v = osc.tick(1.0);
        if v < min {
            min = v;
        }
        if v > max {
            max = v;
        }
    }
    assert!(max > 0.9);
    assert!(min < -0.9);
}

#[test]
fn test_tape_delay_propagation() {
    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();

    node.mix = 1.0;
    node.drive = 1.0;
    node.wow_depth = 0.0;
    node.flutter_depth = 0.0;

    let ctx = ProcessContext::new(48000.0, 2, 0);

    let mut buf = pool.get_audio_buffer_zeroed(64, 2);
    buf.as_raw_mut()[0] = 0.8;
    buf.as_raw_mut()[1] = 0.8;

    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(buf));

    let out_batch = node.process_buffer(batch, 64, &mut pool, &ctx);

    if let Some(DataValue::Audio(out)) = out_batch.get(0) {
        assert!(
            (out.as_raw()[0] - 0.0).abs() < 1e-6,
            "Output should be empty initially due to delay"
        );
    } else {
        panic!("Expected audio output");
    }
}

#[test]
fn test_tape_saturation_curve() {
    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();
    node.mix = 1.0;
    node.drive = 100.0;
    let ctx = ProcessContext::new(48000.0, 2, 0);

    let mut batch = DataBatch::new(Vec::default());
    let mut buf = pool.get_audio_buffer_zeroed(64, 2);
    for v in buf.as_raw_mut() {
        *v = 10.0;
    }
    batch.push(DataValue::Audio(buf));

    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    if let Some(DataValue::Audio(out_buf)) = out.get(0) {
        for v in out_buf.as_raw() {
            assert!(!v.is_nan());
            assert!(
                v.abs() <= 1.05,
                "Saturation must clamp cleanly without runaway floats: {v}"
            );
        }
    }
}

#[test]
fn test_tape_hiss_and_flutter_edge_cases() {
    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();
    node.mix = 1.0;
    node.wow_depth = 1.0;
    node.flutter_depth = 1.0;
    node.flutter_rate = 100.0;
    node.wow_rate = 10.0;

    let ctx = ProcessContext::new(48000.0, 2, 0);

    let mut batch = DataBatch::new(Vec::default());
    let mut buf = pool.get_audio_buffer_zeroed(64, 2);
    buf.as_raw_mut()[0] = 1.0;
    batch.push(DataValue::Audio(buf));

    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    if let Some(DataValue::Audio(out_buf)) = out.get(0) {
        for v in out_buf.as_raw() {
            assert!(!v.is_nan());
        }
    }
}

#[test]
fn test_tape_bypass() {
    let mut node = TapeEffectNode {
        mix: 0.0,
        oversample: 0.0,
        wow_depth: 0.0,
        flutter_depth: 0.0,
        ..TapeEffectNode::default()
    };
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48000.0, 2, 0);

    let frames = 320;
    let mut buf = pool.get_audio_buffer_zeroed(frames, 2);
    buf.as_raw_mut()[4] = 0.5;

    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(buf));

    let out_batch = node.process_buffer(batch, frames, &mut pool, &ctx);

    if let Some(DataValue::Audio(out)) = out_batch.get(0) {
        let delayed_idx = (2 + node.latency_samples_impl() as usize) * 2;
        assert!(
            (out.as_raw()[delayed_idx] - 0.5).abs() < 1e-6,
            "Output should match delayed dry input at latency_samples() when mixed dry"
        );
    } else {
        panic!("Expected audio output");
    }
}

#[test]
fn test_sine_oscillator_wrap() {
    let mut osc = SineOscillator::new();
    osc.sample_rate = 100.0;
    osc.inv_sample_rate = 1.0 / 100.0;

    assert!(osc.tick(25.0).is_finite(), "tick 1 must be finite");
    assert!(osc.tick(25.0).is_finite(), "tick 2 must be finite");
    assert!(osc.tick(25.0).is_finite(), "tick 3 must be finite");
    let out4 = osc.tick(25.0);

    assert!(osc.phase >= 0.0 && osc.phase < 0.25);
    assert!((out4 - (-1.0)).abs() < 1e-5);
}

#[test]
fn test_tape_buffer_wrap_around() {
    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();

    let frames = 64;
    let channels = 2;
    let buffer_length_frames = node.buffer.len() / channels;

    node.write_cursor = buffer_length_frames - (frames / 2);

    let ctx = ProcessContext::new(48000.0, 2, 0);
    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(
        pool.get_audio_buffer_zeroed(frames, channels),
    ));

    let _out = node.process_buffer(batch, frames, &mut pool, &ctx);

    assert_eq!(node.write_cursor, frames / 2);
}

#[test]
fn test_tape_silent_input_none() {
    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();
    node.mix = 1.0;

    let ctx = ProcessContext::new(48000.0, 2, 0);
    let batch = DataBatch::new(Vec::default());

    let out_batch = node.process_buffer(batch, 64, &mut pool, &ctx);

    if let Some(DataValue::Audio(out)) = out_batch.get(0) {
        for v in out.as_raw() {
            assert!(!v.is_nan(), "Should not produce NaNs when input is missing");
            assert_eq!(*v, 0.0, "Should produce silence when input is missing");
        }
    } else {
        panic!("Expected audio output even when input is missing");
    }
}

#[test]
fn test_tape_dc_blocker_removes_saturation_dc_offset() {
    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();
    node.drive = 5.0;
    node.mix = 1.0;

    let ctx = ProcessContext::new(48000.0, 2, 0);
    let frames = 512;

    let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
    for s in in_buf.as_raw_mut() {
        *s = 0.5;
    }

    for _ in 0..10 {
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Audio(in_buf.clone_with_pool(&mut pool)));
        let intermediate_batch = node.process_buffer(batch, frames, &mut pool, &ctx);
        assert_eq!(intermediate_batch.len(), 1);
    }

    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(in_buf));
    let out_batch = node.process_buffer(batch, frames, &mut pool, &ctx);

    if let Some(DataValue::Audio(out)) = out_batch.get(0) {
        let last_sample = out.as_raw().last().copied().unwrap_or(1.0);
        assert!(
            last_sample.abs() < 0.05,
            "DC blocker should attenuate DC offset, got {last_sample}"
        );
    }
}

fn tape_upper_band_energy(oversample: f32) -> f64 {
    let sample_rate = 48000.0_f32;
    let freq = 5000.0_f32;
    let frames = 512usize;
    let warmup_blocks = 4;

    let mut node = TapeEffectNode::default();
    let mut pool = AudioBufferPool::new();
    node.mix = 1.0;
    node.drive = 10.0;
    node.wow_depth = 0.0;
    node.flutter_depth = 0.0;
    node.oversample = oversample;

    let ctx = ProcessContext::new(sample_rate, 1, 0);

    let mut phase = 0usize;
    let mut last_block: alloc::vec::Vec<f32> = alloc::vec::Vec::new();
    for _ in 0..warmup_blocks {
        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
        for i in 0..frames {
            let t = phase as f32 / sample_rate;
            in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * freq * t).sin() * 0.8;
            phase += 1;
        }
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Audio(in_buf));
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(b)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        last_block = b.as_raw().to_vec();
    }

    let n = last_block.len();
    let mut total = 0.0f64;
    for k in (n / 4)..(n / 2) {
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, &s) in last_block.iter().enumerate() {
            let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
            re += f64::from(s) * angle.cos();
            im += f64::from(s) * angle.sin();
        }
        total += re * re + im * im;
    }
    total
}

#[test]
fn test_tape_oversampling_reduces_aliasing() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let energy_no_os = tape_upper_band_energy(0.0);
    let energy_os = tape_upper_band_energy(1.0);

    assert!(
        energy_os < energy_no_os,
        "Oversampled tape aliasing energy ({energy_os:.2}) should be less than non-oversampled ({energy_no_os:.2})"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}
const RESET_TEST_SAMPLE_RATE: f32 = 48_000.0;
const RESET_TEST_CHANNELS: usize = 2;
const RESET_TEST_FRAMES: usize = 512;
const RESET_TEST_WARMUP_BLOCKS: usize = 4;
const RESET_TEST_TONE_HZ: f32 = 330.0;
const RESET_TEST_AMPLITUDE: f32 = 0.7;
const RESET_TEST_DRIVE: f32 = 4.0;
const RESET_TEST_TOLERANCE: f32 = 1e-6;

fn tape_block(node: &mut TapeEffectNode, pool: &mut AudioBufferPool) -> Vec<f32> {
    let ctx = ProcessContext::new(RESET_TEST_SAMPLE_RATE, RESET_TEST_CHANNELS, 0);
    let mut in_buf = pool.get_audio_buffer_zeroed(RESET_TEST_FRAMES, RESET_TEST_CHANNELS);
    let (frames, _) = in_buf.as_raw_mut().as_chunks_mut::<RESET_TEST_CHANNELS>();
    for (i, frame) in frames.iter_mut().enumerate() {
        let t = i as f32 / RESET_TEST_SAMPLE_RATE;
        frame.fill((core::f32::consts::TAU * RESET_TEST_TONE_HZ * t).sin() * RESET_TEST_AMPLITUDE);
    }
    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(in_buf));
    let out = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    out_buf.as_raw().to_vec()
}

#[test]
fn test_tape_reset_matches_fresh_instance() {
    let mut pool = AudioBufferPool::new();
    let mut fresh = TapeEffectNode {
        drive: RESET_TEST_DRIVE,
        ..TapeEffectNode::default()
    };
    let expected = tape_block(&mut fresh, &mut pool);

    let mut node = TapeEffectNode {
        drive: RESET_TEST_DRIVE,
        ..TapeEffectNode::default()
    };
    for _ in 0..RESET_TEST_WARMUP_BLOCKS {
        tape_block(&mut node, &mut pool);
    }
    assert!(node.wow_osc.phase > 0.0, "warm-up must advance wow phase");
    node.reset();
    let actual = tape_block(&mut node, &mut pool);

    assert_eq!(actual.len(), expected.len());
    for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
        assert!(
            (a - e).abs() <= RESET_TEST_TOLERANCE,
            "sample {i}: reset {a} vs fresh {e}"
        );
    }
}

#[test]
fn test_tape_effect_half_mix_has_no_comb_cancellation_notch() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sr = 44_100.0_f32;
    let frames = 2048usize;
    for &test_hz in &[
        86.1328_f32,
        258.3984_f32,
        430.664_f32,
        1000.0_f32,
        3500.0_f32,
        6000.0_f32,
        9000.0_f32,
        12000.0_f32,
    ] {
        let mut node = TapeEffectNode {
            mix: 0.5,
            drive: 1.0,
            wow_depth: 0.004,
            flutter_depth: 0.002,
            tone: 20_000.0,
            oversample: 1.0,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, 1, 0);

        let mut last_out = alloc::vec::Vec::new();
        for block in 0..4 {
            let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
            for i in 0..frames {
                let t = (block * frames + i) as f32 / sr;
                in_buf.as_raw_mut()[i] = libm::sinf(core::f32::consts::TAU * test_hz * t) * 0.5;
            }
            let mut batch = DataBatch::new(Vec::default());
            batch.push(DataValue::Audio(in_buf));
            let out = node.process_buffer(batch, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(b)) = out.get(0) else {
                panic!("Expected audio output");
            };
            last_out = b.as_raw().to_vec();
        }
        let rms = libm::sqrtf(last_out.iter().map(|s| s * s).sum::<f32>() / frames as f32);
        assert!(
            rms > 0.25,
            "TapeEffect at mix=0.5 comb-cancelled {test_hz} Hz! Expected RMS ~0.35, got {rms}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_map_drive_gain_is_c1_continuous_and_strictly_monotonic() {
    assert!((TapeEffectNode::map_drive_gain(0.0) - 1.0).abs() <= f32::EPSILON);
    let mut step = 0usize;
    while step < 1000 {
        let d0 = (step as f32) * 0.01;
        let d1 = ((step + 1) as f32) * 0.01;
        let g0 = TapeEffectNode::map_drive_gain(d0);
        let g1 = TapeEffectNode::map_drive_gain(d1);
        assert!(
            g1 > g0,
            "map_drive_gain must be strictly increasing: g({d0})={g0} vs g({d1})={g1}"
        );
        assert!(
            (g1 - g0).abs() < 0.05,
            "map_drive_gain jumped at d={d0}: |{g1} - {g0}| = {}",
            (g1 - g0).abs()
        );
        step += 1;
    }
    assert_eq!(
        TapeEffectNode::default().flutter_rate,
        DEFAULT_FLUTTER_RATE_HZ
    );
}

#[test]
fn test_head_bump_bypass_transparency_and_72hz_boost() {
    let sr = 48_000.0_f32;
    let measure_hz = |freq: f32, bump: f32| -> f32 {
        let mut node = TapeEffectNode {
            drive: 0.0,
            wow_depth: 0.0,
            flutter_depth: 0.0,
            tone: 20_000.0,
            mix: 1.0,
            head_bump: bump,
            ..TapeEffectNode::new()
        };
        node.activate(f64::from(sr), 512);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, 1, 0);
        let mut sum_sq = 0.0_f64;
        let mut count = 0usize;
        for blk in 0..24 {
            let mut in_buf = pool.get_audio_buffer_zeroed(512, 1);
            for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
                let t = ((blk * 512 + i) as f32) / sr;
                *s = 0.15 * libm::sinf(core::f32::consts::TAU * freq * t);
            }
            let mut batch = DataBatch::new(Vec::default());
            batch.push(DataValue::Audio(in_buf));
            let out = node.process_buffer(batch, 512, &mut pool, &ctx);
            if blk >= 8
                && let Some(DataValue::Audio(b)) = out.get(0)
            {
                for &v in b.as_raw() {
                    sum_sq += f64::from(v) * f64::from(v);
                    count += 1;
                }
            }
        }
        libm::sqrt(sum_sq / (count as f64)) as f32
    };

    let mut st = HeadBumpState::default();
    let bypass_coeffs = HeadBumpCoeffs::from_amount(0.0, sr);
    assert_eq!(
        st.process_sample(0.345_678_9, bypass_coeffs).to_bits(),
        0.345_678_9_f32.to_bits()
    );

    let r72_flat = measure_hz(72.0, 0.0);
    let r72_bump = measure_hz(72.0, 1.0);
    let boost_db = 20.0 * libm::log10f(r72_bump / r72_flat);
    assert!(
        (boost_db - HEAD_BUMP_MAX_DB).abs() < 0.35,
        "head_bump=1.0 should boost 72 Hz by ~{HEAD_BUMP_MAX_DB} dB, got {boost_db:.2} dB"
    );
    let r1k_flat = measure_hz(1000.0, 0.0);
    let r1k_bump = measure_hz(1000.0, 1.0);
    let mid_diff_db = (20.0 * libm::log10f(r1k_bump / r1k_flat)).abs();
    assert!(
        mid_diff_db < 0.15,
        "head_bump=1.0 must leave 1 kHz flat, got {mid_diff_db:.3} dB"
    );
}

#[test]
fn test_magnetic_hysteresis_and_hf_self_erasure() {
    let sr = 96_000.0_f32;
    let coeffs = TapeMagneticCoeffs::for_sample_rate(sr);
    let mut state = TapeMagneticState::default();
    let period = 192usize;
    let mut y_rise = 0.0_f32;
    let mut y_fall = 0.0_f32;
    for cycle in 0..8 {
        for n in 0..period {
            let phase = (n as f32) / (period as f32);
            let x = 1.6 * libm::sinf(core::f32::consts::TAU * phase);
            let y = state.process_sample(x, coeffs);
            assert!(y.is_finite() && y.abs() <= 1.0);
            if cycle == 7 && n == 0 {
                y_rise = y;
            }
            if cycle == 7 && n == period / 2 {
                y_fall = y;
            }
        }
    }
    assert!(
        y_fall > y_rise + 0.01,
        "Hysteresis loop must exhibit remanence gap at x=0: y_fall={y_fall:.4}, y_rise={y_rise:.4}"
    );
    for &bad in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0e30, -1.0e30] {
        let out = state.process_sample(bad, coeffs);
        assert!(out.is_finite() && out.abs() <= 1.0);
    }
    state.reset();
    assert_eq!(state.hyst_mem, 0.0);
    assert_eq!(state.flux_env, 0.0);

    // Long-wavelength 55 Hz sub-bass must not pump short-wavelength HF self-erasure,
    // whereas hot 10 kHz HF energy must engage flux_env cleanly.
    for n in 0..4_800 {
        let t = (n as f32) / sr;
        let bass = 1.5 * libm::sinf(core::f32::consts::TAU * 55.0 * t);
        assert!(state.process_sample(bass, coeffs).is_finite());
    }
    assert!(
        state.flux_env < 0.01,
        "55 Hz sub-bass must not pump HF self-erasure flux_env, got {}",
        state.flux_env
    );
    state.reset();
    for n in 0..4_800 {
        let t = (n as f32) / sr;
        let hot_hf = 3.0 * libm::sinf(core::f32::consts::TAU * 10_000.0 * t);
        assert!(state.process_sample(hot_hf, coeffs).is_finite());
    }
    assert!(
        state.flux_env > 0.5,
        "Hot 10 kHz flux must engage HF self-erasure flux_env, got {}",
        state.flux_env
    );
}

struct EmptyCmdRx;

impl crate::engine::CommandReceiver for EmptyCmdRx {
    fn try_receive(&self) -> Option<crate::commands::AudioCommand> {
        None
    }
}

#[test]
fn test_tape_effect_active_voices_wakes_over_silent_mixer_bus_in_engine() {
    use alloc::boxed::Box;

    use crate::{
        commands::{AudioCommand, RenderWire},
        engine::AudioThreadState,
        graph::{ExecutionUnit, GraphMessage, NodeId},
        modules::mixer::MixerNode,
    };

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut state = AudioThreadState::new(2, 44_100.0);
    let mixer_id = NodeId::new();
    let tape_id = NodeId::new();
    let mixer = MixerNode::default();
    let tape = TapeEffectNode {
        mix: 0.0,
        crackle: 0.0,
        is_bypassed: true,
        ..TapeEffectNode::default()
    };
    let defs = alloc::vec![(mixer_id, mixer.definition()), (tape_id, tape.definition())];

    state.handle_command(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)));
    state.handle_command(AudioCommand::SpawnNode(tape_id, Box::new(tape)));
    state.handle_command(AudioCommand::UpdateTopology {
        wires: alloc::vec![RenderWire {
            source: mixer_id,
            source_port: 0,
            target: tape_id,
            target_port: 0,
            feedback: false,
        }],
        execution_order: alloc::vec![alloc::vec![
            ExecutionUnit::Node(mixer_id),
            ExecutionUnit::Node(tape_id),
        ]],
        definitions: defs,
        modulations: Vec::new(),
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(tape_id)));

    let empty_rx = EmptyCmdRx;
    let mut out = [0.0_f32; 128];
    for _ in 0..8 {
        state.process(&mut out, None, &empty_rx);
    }
    assert!(
        out.iter().all(|&s| s == 0.0),
        "Bypassed zero-crackle TapeEffectNode over silent MixerNode must stay silent"
    );
    let tape_dense = *state.node_id_to_dense.get(&tape_id).expect("tape dense id");
    assert_eq!(
        state.nodes[tape_dense]
            .as_ref()
            .expect("tape")
            .active_voices(),
        0
    );

    // Sub-threshold crackle (`<= 1e-4`) stays at `0` active voices so near-zero hiss stays suspended.
    let sub_threshold_tape = TapeEffectNode {
        crackle: 5.0e-5,
        is_bypassed: false,
        ..TapeEffectNode::default()
    };
    assert_eq!(sub_threshold_tape.active_voices(), 0);

    // Enabling vinyl crackle clears bypass and reports active_voices() == 1 so AudioThreadState wakes it!
    state.handle_command(AudioCommand::UpdateParam(tape_id, "crackle".into(), 0.9));
    assert_eq!(
        state.nodes[tape_dense]
            .as_ref()
            .expect("tape")
            .active_voices(),
        1
    );

    let mut crackle_energy = 0.0_f32;
    for _ in 0..16 {
        state.process(&mut out, None, &empty_rx);
        crackle_energy += out.iter().map(|&s| s * s).sum::<f32>();
    }
    assert!(
        crackle_energy > 1.0e-5,
        "Unbypassed crackle over silent MixerNode bus must wake TapeEffectNode and emit vinyl noise: energy={crackle_energy}"
    );

    // Re-bypassing drops active_voices() back to 0 so auto-suspend resumes and output returns to silence.
    state.handle_command(AudioCommand::SendNodeMessage(
        tape_id,
        GraphMessage::SetBypass(true),
    ));
    assert_eq!(
        state.nodes[tape_dense]
            .as_ref()
            .expect("tape")
            .active_voices(),
        0
    );
    // First post-bypass block performs the click-free 1-block equal-power fade-out to dry silence;
    // subsequent blocks emit exact 0.0 silence via zero-copy bypass passthrough.
    state.process(&mut out, None, &empty_rx);
    state.process(&mut out, None, &empty_rx);
    assert!(
        out.iter().all(|&s| s == 0.0),
        "Re-bypassed TapeEffectNode must resume silent output after 1-block declick crossfade"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_tape_effect_sample_rate_fallback_handles_non_positive_and_nan() {
    let mut node = TapeEffectNode::new();
    for bad_sr in [0.0_f64, -48_000.0, f64::NAN, f64::INFINITY] {
        node.activate_impl(bad_sr, 64);
        assert!(
            node.sample_rate.is_finite() && node.sample_rate >= 1.0,
            "invalid activate sr {bad_sr:?} produced bad sample_rate {}",
            node.sample_rate
        );
    }
}

#[test]
fn test_tape_effect_control_rate_drive_sweep_and_settled_fast_path_stay_click_free() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);
    let mut node = TapeEffectNode::new();
    node.activate_impl(48_000.0, 128);

    let mut phase = 0.0_f32;
    let mut prev_l = 0.0_f32;
    for blk in 0..8 {
        let drive = if blk == 0 { 1.0 } else { 8.5 };
        let mut in_buf = pool.get_audio_buffer(128, 2);
        let raw_in = in_buf.as_raw_mut();
        for f in 0..128 {
            let s = 0.25 * crate::fast_math::sin_exact_f32(phase);
            phase += core::f32::consts::TAU * 220.0 / 48_000.0;
            raw_in[f * 2] = s;
            raw_in[f * 2 + 1] = s;
        }
        let out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(drive),
                DataValue::Control(0.5),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
            ]),
            128,
            &mut pool,
            &ctx,
        );
        let raw_out = out[0].as_audio().expect("audio").as_raw();
        for f in 0..128 {
            let l = raw_out[f * 2];
            assert!(l.is_finite(), "non-finite sample at blk={blk} frame={f}");
            if blk > 0 || f > 0 {
                assert!(
                    (l - prev_l).abs() < 0.25,
                    "click discontinuity across control-rate drive sweep at blk={blk} frame={f}: {prev_l} -> {l}"
                );
            }
            prev_l = l;
        }
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}
