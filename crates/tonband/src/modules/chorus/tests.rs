//! Unit and psychoacoustic tests for [`super::ChorusNode`] (`Classic`, `Ensemble`, `Dimension`,
//! and sample-rate-invariant BBD `warmth`).

use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

const SAMPLE_RATE: f64 = 44_100.0;
const FRAMES: usize = 128;

#[test]
fn test_chorus_modulates_signal() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

    for _ in 0..10 {
        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
        ]);
        node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    }

    let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
    let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
    let batch = DataBatch::new(alloc::vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),
        DataValue::Control(1.0),
        DataValue::Control(0.5),
    ]);
    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output")
    };

    let diff_energy: f64 = dry_copy
        .iter()
        .zip(out_buf.as_raw().iter())
        .map(|(&d, &w)| {
            let delta = f64::from(d) - f64::from(w);
            delta * delta
        })
        .sum();
    assert!(
        diff_energy > 0.01,
        "Chorus should modify the signal, diff_energy={diff_energy}"
    );
}

#[test]
fn test_chorus_silence_in_silence_out() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

    let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
    let batch = DataBatch::new(alloc::vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
    ]);
    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output")
    };

    let max_abs = out_buf
        .as_raw()
        .iter()
        .fold(0.0_f32, |a, &s| a.max(s.abs()));
    assert!(
        max_abs < 1e-6,
        "Silence input should produce silence output, max_abs={max_abs}"
    );
}

#[test]
fn test_chorus_zero_mix_passthrough() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

    for _ in 0..5 {
        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
        ]);
        node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    }

    let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
    let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
    let batch = DataBatch::new(alloc::vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),
        DataValue::Control(0.5),
        DataValue::Control(0.0),
    ]);
    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output")
    };

    for (i, (&d, &w)) in dry_copy.iter().zip(out_buf.as_raw().iter()).enumerate() {
        assert!(
            (d - w).abs() < 0.01,
            "Zero mix should passthrough at sample {i}: dry={d}, wet={w}"
        );
    }
}

#[test]
fn test_chorus_reset_clears_state() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    for _ in 0..10 {
        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.7),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.8),
        ]);
        node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    }

    node.reset_impl();
    assert_eq!(node.write_cursor, 0);
    assert_eq!(node.phase, 0.0);
    assert_eq!(node.bbd_state.fast_phase_u64, 0);
    assert_eq!(node.bbd_state.warmth_lp, [0.0; MAX_CHORUS_CHANNELS]);
    assert_eq!(node.bbd_state.dim_hp_prev_out, [0.0, 0.0]);
    assert!(
        node.buffer.iter().all(|&s| s == 0.0),
        "Buffer should be zeroed after reset"
    );
}

#[test]
fn test_chorus_zero_length_buffer() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

    let in_buf = pool.get_audio_buffer_zeroed(0, 1);
    let batch = DataBatch::new(alloc::vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
    ]);
    let _out = node.process_buffer(batch, 0, &mut pool, &ctx);
}

#[test]
fn test_chorus_tail_samples_reflects_depth() {
    let mut node = ChorusNode::new();
    for mode_idx in [0.0_f32, 1.0, 2.0] {
        node.mode = mode_idx;
        node.depth = 0.0;
        let tail_zero_depth = node.tail_samples_impl();
        node.depth = 1.0;
        let tail_full_depth = node.tail_samples_impl();
        assert!(
            tail_full_depth > tail_zero_depth,
            "mode {mode_idx}: full depth tail ({tail_full_depth}) should exceed zero depth ({tail_zero_depth})"
        );
    }
}

#[test]
fn test_chorus_stereo_phase_coherence_and_width() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let mut dot_lr = 0.0_f64;
    let mut energy_l = 0.0_f64;
    let mut energy_r = 0.0_f64;
    let mut side_sq = 0.0_f64;
    let mut sample_idx = 0_usize;

    for block in 0..32 {
        let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
        let raw_in = in_buf.as_raw_mut();
        for i in 0..FRAMES {
            let t = (sample_idx + i) as f32 / SAMPLE_RATE as f32;
            let val = libm::sinf(t * 440.0 * core::f32::consts::TAU) * 0.5
                + libm::sinf(t * 880.0 * core::f32::consts::TAU) * 0.25;
            raw_in[i * 2] = val;
            raw_in[i * 2 + 1] = val;
        }
        sample_idx += FRAMES;

        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.8),
            DataValue::Control(0.8),
            DataValue::Control(1.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        if block >= 10 {
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output")
            };
            let raw = out_buf.as_raw();
            for i in 0..FRAMES {
                let l = f64::from(raw[i * 2]);
                let r = f64::from(raw[i * 2 + 1]);
                let side = 0.5 * (l - r);
                side_sq += side * side;
                dot_lr += l * r;
                energy_l += l * l;
                energy_r += r * r;
            }
        }
    }

    let count = (22 * FRAMES) as f64;
    let side_rms = libm::sqrt(side_sq / count);
    let corr = dot_lr / libm::sqrt(energy_l * energy_r).max(1e-12);
    assert!(
        side_rms > 0.05,
        "Stereo chorus must generate rich stereo width, got side_rms={side_rms}"
    );
    assert!(
        corr > 0.15,
        "Stereo chorus must preserve stereo phase correlation > 0.15 even at 100% wet, got corr={corr}"
    );
}

#[test]
fn test_chorus_depth_step_is_smoothed_without_click() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let mut sample_idx = 0_usize;
    let mut prev_l = 0.0_f32;
    let mut max_step_at_transition = 0.0_f32;

    for block in 0..16 {
        let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
        let raw_in = in_buf.as_raw_mut();
        for i in 0..FRAMES {
            let t = (sample_idx + i) as f32 / SAMPLE_RATE as f32;
            let val = libm::sinf(t * 330.0 * core::f32::consts::TAU) * 0.6;
            raw_in[i * 2] = val;
            raw_in[i * 2 + 1] = val;
        }
        sample_idx += FRAMES;

        let depth = if block < 12 { 0.0 } else { 1.0 };
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.2),
            DataValue::Control(depth),
            DataValue::Control(1.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };
        let raw = out_buf.as_raw();
        for i in 0..FRAMES {
            let cur_l = raw[i * 2];
            if block >= 11 {
                max_step_at_transition = max_step_at_transition.max((cur_l - prev_l).abs());
            }
            prev_l = cur_l;
        }
    }

    assert!(
        max_step_at_transition < 0.08,
        "Abrupt depth step must be smoothed without delay-jump click, got {max_step_at_transition}"
    );
}

#[test]
fn test_chorus_mono_to_stereo_upmix_preserves_second_half() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let mut mono_in = pool.get_audio_buffer_zeroed(FRAMES, 1);
    for s in &mut mono_in.as_raw_mut()[FRAMES / 2..] {
        *s = 0.75;
    }
    let batch = DataBatch::new(alloc::vec![
        DataValue::Audio(mono_in),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
    ]);
    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output")
    };
    assert_eq!(out_buf.channels(), 2);
    let raw = out_buf.as_raw();
    for f in (FRAMES / 2)..FRAMES {
        assert!(
            (raw[f * 2] - 0.75).abs() < 1e-5 && (raw[f * 2 + 1] - 0.75).abs() < 1e-5,
            "Second half corrupted at frame {f}: L={}, R={}",
            raw[f * 2],
            raw[f * 2 + 1]
        );
    }
}

fn measure_saw_stereo_metrics(mode: ChorusMode, mix: f32, warmth: f32) -> (f64, f64, f64) {
    let sr = 48_000.0_f64;
    let mut node = ChorusNode::new();
    node.activate(sr, 256);
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, sr);
    let (mut el, mut er, mut dot, mut em, mut es) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mode_val = f32::from(mode as u8);

    for blk in 0..220 {
        let mut in_buf = pool.get_audio_buffer_zeroed(256, 2);
        let raw_in = in_buf.as_raw_mut();
        for i in 0..256 {
            let t = ((blk * 256 + i) as f32) / (sr as f32);
            let mut s = 0.0_f32;
            for k in 1..=24 {
                let sign = if (k & 1) == 1 { 1.0 } else { -1.0 };
                s +=
                    sign * libm::sinf(core::f32::consts::TAU * 220.0 * (k as f32) * t) / (k as f32);
            }
            raw_in[i * 2] = s * 0.3;
            raw_in[i * 2 + 1] = s * 0.3;
        }
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.9),
            DataValue::Control(0.7),
            DataValue::Control(mix),
            DataValue::Control(mode_val),
            DataValue::Control(warmth),
        ]);
        let out = node.process_buffer(batch, 256, &mut pool, &ctx);
        if blk >= 30
            && let Some(DataValue::Audio(b)) = out.get(0)
        {
            for pair in b.as_raw().as_chunks::<2>().0 {
                let (l, r) = (f64::from(pair[0]), f64::from(pair[1]));
                let (m, sd) = (f64::midpoint(l, r), 0.5 * (l - r));
                el += l * l;
                er += r * r;
                dot += l * r;
                em += m * m;
                es += sd * sd;
            }
        }
    }
    let width = libm::sqrt(es / em.max(1e-12));
    let corr = dot / libm::sqrt(el * er).max(1e-12);
    let mono_loss_db = -10.0 * libm::log10(em / f64::midpoint(el, er).max(1e-12));
    (width, corr, mono_loss_db)
}

#[test]
fn test_chorus_ensemble_and_dimension_stereo_and_warmth_contracts() {
    let (ens_w, ens_corr, ens_loss) = measure_saw_stereo_metrics(ChorusMode::Ensemble, 0.8, 0.25);
    assert!(
        ens_w >= 0.35,
        "Ensemble width S/M must be >= 0.35, got {ens_w:.3}"
    );
    assert!(
        ens_corr >= 0.25,
        "Ensemble correlation must be >= +0.25, got {ens_corr:.3}"
    );
    assert!(
        ens_loss < 2.0,
        "Ensemble mono fold loss must be < 2.0 dB, got {ens_loss:.2} dB"
    );

    let (dim_w, dim_corr, dim_loss) = measure_saw_stereo_metrics(ChorusMode::Dimension, 0.8, 0.15);
    assert!(
        dim_w >= 0.24,
        "Dimension mode must widen mono input, got S/M={dim_w:.3}"
    );
    assert!(
        dim_corr >= 0.50,
        "Dimension correlation must be >= +0.50, got {dim_corr:.3}"
    );
    assert!(
        dim_loss < 1.5,
        "Dimension mono fold loss must be < 1.5 dB, got {dim_loss:.2} dB"
    );

    let mode_def = ChorusNode::new()
        .parameters()
        .into_iter()
        .find(|p| p.name == "mode")
        .unwrap_or_else(|| panic!("missing mode param"));
    for alias in ["ensemble", "bbd", "string", "tri_phase"] {
        assert_eq!(mode_def.resolve_enum_tag(alias), Some(1.0));
    }
    for alias in ["dimension", "spatial", "cross", "wide"] {
        assert_eq!(mode_def.resolve_enum_tag(alias), Some(2.0));
    }

    assert!((bbd_warmth_cutoff_hz(0.0) - WARMTH_MAX_CUTOFF_HZ).abs() < 1.0);
    assert!((bbd_warmth_cutoff_hz(1.0) - WARMTH_MIN_CUTOFF_HZ).abs() < 1.0);
}

#[test]
fn test_chorus_bakes_input_lazy_gain() {
    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
    in_buf.as_raw_mut().fill(1.0);
    in_buf.set_gain(0.25);

    let batch = DataBatch::new(alloc::vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(0.0), // 100% dry
    ]);
    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    for (i, &s) in out_buf.as_raw().iter().enumerate() {
        assert!(
            (s - 0.25).abs() < 1e-5,
            "ChorusNode must bake lazy input gain (expected 0.25 at {i}, got {s})"
        );
    }
    out.return_to_pool(&mut pool);
}

#[test]
fn test_chorus_3ch_wraparound_preserves_channel_isolation() {
    const CHANNELS: usize = 3;
    const CH0_LEVEL: f32 = 0.8;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = ChorusNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(CHANNELS, SAMPLE_RATE);

    for block in 0..35 {
        let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        let raw_in = in_buf.as_raw_mut();
        for f in 0..FRAMES {
            raw_in[f * CHANNELS] = CH0_LEVEL;
        }
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        if block >= 30 {
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected 3ch audio output");
            };
            let raw = out_buf.as_raw();
            for f in 0..FRAMES {
                assert!(
                    (raw[f * CHANNELS] - CH0_LEVEL).abs() < 1e-3,
                    "ch0 corrupted after wrap at block {block} frame {f}: {}",
                    raw[f * CHANNELS]
                );
                assert!(
                    raw[f * CHANNELS + 1].abs() < 1e-5 && raw[f * CHANNELS + 2].abs() < 1e-5,
                    "ch0 leaked into silent ch1/ch2 after 3ch wrap at block {block} frame {f}"
                );
            }
        }
        out.return_to_pool(&mut pool);
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}
