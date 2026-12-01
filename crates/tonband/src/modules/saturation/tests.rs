use alloc::vec;

use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

/// Helper to build a saturation input batch.
fn make_batch(
    audio: crate::AudioBuffer,
    drive: f32,
    mix: f32,
    model: f32,
    tone: f32,
    oversample: f32,
) -> DataBatch {
    DataBatch::new(vec![
        DataValue::Audio(audio),
        DataValue::Control(drive),
        DataValue::Control(mix),
        DataValue::Control(model),
        DataValue::Control(tone),
        DataValue::Control(oversample),
    ])
}

fn default_ctx(sample_rate: f64, channels: usize) -> ProcessContext<'static> {
    ProcessContext {
        sample_rate,
        channels,
        ..ProcessContext::default()
    }
}

/// Tape model should produce soft-clipped, bounded output even with maximum drive.
#[test]
fn test_tape_model_soft_clipping_bounded() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = default_ctx(44100.0, 1);

    let num_frames = 512;
    let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, num_frames, 44100.0);

    let batch = make_batch(in_buf, 1.0, 1.0, 0.0, 0.5, 0.0);
    let out = node.process_buffer(batch, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    let raw = out_buf.as_raw();
    let max_val = raw.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
    assert!(
        max_val <= 1.5,
        "Tape saturation output should be soft-clipped and bounded, max={max_val}"
    );
    for (i, &s) in raw.iter().enumerate() {
        assert!(s.is_finite(), "Sample {i} should be finite, got {s}");
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Tube model should add even harmonics at the 2nd harmonic frequency.
#[test]
fn test_tube_model_adds_even_harmonics() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();
    let sample_rate = 44100.0;
    let ctx = default_ctx(sample_rate, 1);

    let freq = 1000.0;
    let num_frames = 2048;
    let mut in_buf = pool.get_audio_buffer(num_frames, 1);
    for i in 0..num_frames {
        let t = i as f32 / sample_rate as f32;
        in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * freq * t).sin() * 0.5;
    }

    let batch = make_batch(in_buf, 0.8, 1.0, 1.0, 0.5, 0.0);
    let out = node.process_buffer(batch, num_frames, &mut pool, &ctx);
    let raw: alloc::vec::Vec<f32> = match out.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
        _ => panic!("Expected audio buffer"),
    };

    let n = num_frames;
    let k_fundamental = (freq * n as f32 / sample_rate as f32).round() as usize;
    let k_2nd = k_fundamental * 2;

    let dft_magnitude = |signal: &[f32], k: usize| -> f64 {
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, &s) in signal.iter().enumerate() {
            let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
            re += s as f64 * angle.cos();
            im += s as f64 * angle.sin();
        }
        re.hypot(im)
    };

    let mag_2nd = dft_magnitude(&raw, k_2nd);

    let mut node_dry = SaturationNode::default();
    let mut in_buf2 = pool.get_audio_buffer(num_frames, 1);
    for i in 0..num_frames {
        let t = i as f32 / sample_rate as f32;
        in_buf2.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * freq * t).sin() * 0.5;
    }
    let batch_dry = make_batch(in_buf2, 0.0, 1.0, 1.0, 0.5, 0.0);
    let out_dry = node_dry.process_buffer(batch_dry, num_frames, &mut pool, &ctx);
    let raw_dry: alloc::vec::Vec<f32> = match out_dry.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
        _ => panic!("Expected audio buffer"),
    };
    let mag_2nd_dry = dft_magnitude(&raw_dry, k_2nd);

    assert!(
        mag_2nd > mag_2nd_dry + 1.0,
        "Tube model should produce significant 2nd harmonic energy: saturated={mag_2nd:.2}, dry={mag_2nd_dry:.2}"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// With mix=0 the output should be the unaltered dry signal.
#[test]
fn test_mix_zero_produces_dry_signal() {
    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = default_ctx(44100.0, 1);

    for _ in 0..50 {
        let warmup = pool.get_audio_buffer_zeroed(64, 1);
        let warmup_batch = make_batch(warmup, 1.0, 0.0, 0.0, 0.5, 0.0);
        let warmup_out = node.process_buffer(warmup_batch, 64, &mut pool, &ctx);
        warmup_out.return_to_pool(&mut pool);
    }

    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut()[0] = 0.7;

    let batch = make_batch(in_buf, 1.0, 0.0, 0.0, 0.5, 0.0);
    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    assert!(
        (out_buf.as_raw()[0] - 0.7).abs() < 0.01,
        "Mix=0 should pass signal through unchanged, got {}",
        out_buf.as_raw()[0]
    );
}

/// With drive=0 the saturation curves should act close to unity gain.
#[test]
fn test_drive_zero_passes_signal_through() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = default_ctx(44100.0, 1);

    for _ in 0..50 {
        let warmup = pool.get_audio_buffer_zeroed(64, 1);
        let warmup_batch = make_batch(warmup, 0.0, 1.0, 0.0, 0.5, 0.0);
        let warmup_out = node.process_buffer(warmup_batch, 64, &mut pool, &ctx);
        warmup_out.return_to_pool(&mut pool);
    }

    let num_frames = 256;
    let mut in_buf = pool.get_audio_buffer(num_frames, 1);
    let test_values: alloc::vec::Vec<f32> = (0..num_frames)
        .map(|i| {
            let t = i as f32 / 44100.0;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.3
        })
        .collect();
    in_buf.as_raw_mut()[..num_frames].copy_from_slice(&test_values);

    let batch = make_batch(in_buf, 0.0, 1.0, 0.0, 0.5, 0.0);
    let out = node.process_buffer(batch, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    let raw = out_buf.as_raw();
    for i in 0..num_frames {
        let diff = (raw[i] - test_values[i]).abs();
        assert!(
            diff < 0.15,
            "drive=0 should approximately pass signal through, sample {i}: in={}, out={}, diff={diff}",
            test_values[i],
            raw[i]
        );
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Silence in should produce silence out regardless of settings.
#[test]
fn test_silence_passthrough() {
    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = default_ctx(44100.0, 1);

    let in_buf = pool.get_audio_buffer_zeroed(64, 1);
    let batch = make_batch(in_buf, 1.0, 1.0, 0.0, 0.5, 0.0);
    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    for &s in out_buf.as_raw() {
        assert!(
            s.abs() < f32::EPSILON,
            "Silence in should produce silence out, got {s}"
        );
    }
}

/// Zero-frame buffers should not panic.
#[test]
fn test_zero_frames_no_panic() {
    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = default_ctx(44100.0, 1);

    let in_buf = pool.get_audio_buffer_zeroed(0, 1);
    let batch = make_batch(in_buf, 0.5, 1.0, 0.0, 0.5, 0.0);
    let out = node.process_buffer(batch, 0, &mut pool, &ctx);
    assert_eq!(out.len(), 1);
}

/// Verify oversampling path does not produce NaN or infinite values.
#[test]
fn test_oversampled_no_nan() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = default_ctx(44100.0, 1);

    let num_frames = 512;
    let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, num_frames, 44100.0);
    let batch = make_batch(in_buf, 1.0, 1.0, 0.0, 0.5, 1.0);
    let out = node.process_buffer(batch, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    for (i, &s) in out_buf.as_raw().iter().enumerate() {
        assert!(
            s.is_finite(),
            "Oversampled sample {i} should be finite, got {s}"
        );
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// The asymmetric tape curve rectifies a symmetric sine unevenly, injecting
/// signal-dependent DC that the static per-sample `dc_comp` cannot remove.
#[test]
fn test_saturation_dc_blocker_removes_asymmetric_dc() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 44100.0_f32;
    let freq = 441.0;
    let block = 500;
    let num_blocks = 16;

    let ctx = default_ctx(f64::from(sample_rate), 1);

    let mut node = SaturationNode::default();
    let mut pool = AudioBufferPool::new();

    let mut phase = 0usize;
    let mut last_block: alloc::vec::Vec<f32> = alloc::vec::Vec::new();
    for _ in 0..num_blocks {
        let mut in_buf = pool.get_audio_buffer(block, 1);
        for i in 0..block {
            let t = phase as f32 / sample_rate;
            in_buf.as_raw_mut()[i] = (core::f32::consts::TAU * freq * t).sin() * 0.7;
            phase += 1;
        }
        let batch = make_batch(in_buf, 1.0, 1.0, 0.0, 0.5, 0.0);
        let out = node.process_buffer(batch, block, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        last_block = out_buf.as_raw().to_vec();
    }
    let mean: f32 = last_block.iter().copied().sum::<f32>() / last_block.len() as f32;

    let params = SaturationParams::new(1.0, 1.0, 0.5, SaturationMode::Tape, TILT_COEFF_1X);
    let mut ref_lp = 0.0f32;
    let mut ref_sum = 0.0f32;
    let total = num_blocks * block;
    for n in 0..total {
        let t = n as f32 / sample_rate;
        let x = (core::f32::consts::TAU * freq * t).sin() * 0.7;
        let y = SaturationNode::shape_sample(x, &params, &mut ref_lp);
        if n >= total - block {
            ref_sum += y;
        }
    }
    let ref_mean = ref_sum / block as f32;

    assert!(
        ref_mean.abs() > 0.02,
        "test precondition: un-blocked tape saturation should carry DC, got {ref_mean}"
    );
    assert!(
        mean.abs() < 0.005,
        "DC blocker should remove asymmetric DC, got {mean} (unblocked {ref_mean})"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Regression guard for the wet-only DC-blocker fix.
#[test]
fn test_saturation_dry_mix_passthrough() {
    const DC_BIAS: f32 = 0.4;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let ctx = default_ctx(44100.0, 1);
    let mut pool = AudioBufferPool::new();

    let num_frames = 256;
    let input: alloc::vec::Vec<f32> = (0..num_frames)
        .map(|i| {
            let t = i as f32 / 44100.0;
            DC_BIAS + (core::f32::consts::TAU * 30.0 * t).sin() * 0.3
        })
        .collect();

    let mut node = SaturationNode::default();
    for _ in 0..100 {
        let warmup = pool.get_audio_buffer_zeroed(64, 1);
        let warmup_batch = make_batch(warmup, 1.0, 0.0, 0.0, 0.5, 0.0);
        let warmup_out = node.process_buffer(warmup_batch, 64, &mut pool, &ctx);
        warmup_out.return_to_pool(&mut pool);
    }

    let mut in_buf = pool.get_audio_buffer(num_frames, 1);
    in_buf.as_raw_mut()[..num_frames].copy_from_slice(&input);
    let batch = make_batch(in_buf, 1.0, 0.0, 0.0, 0.5, 0.0);
    let out = node.process_buffer(batch, num_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };
    let raw = out_buf.as_raw();
    for i in 0..num_frames {
        assert!(
            (raw[i] - input[i]).abs() < 1e-6,
            "mix=0 must be bit-faithful dry passthrough at sample {i}: in={}, out={}",
            input[i],
            raw[i]
        );
    }
    let in_mean: f32 = input.iter().copied().sum::<f32>() / num_frames as f32;
    let out_mean: f32 = raw.iter().copied().sum::<f32>() / num_frames as f32;
    assert!(
        in_mean > 0.3 && (out_mean - in_mean).abs() < 1e-6,
        "mix=0 must preserve the dry DC offset: in_mean={in_mean}, out_mean={out_mean}"
    );

    let mut node_wet = SaturationNode::default();
    let block = 500;
    let num_blocks = 16;
    let mut tail_mean = 0.0f32;
    for b in 0..num_blocks {
        let mut wet_in = pool.get_audio_buffer(block, 1);
        for i in 0..block {
            let t = i as f32 / 44100.0;
            wet_in.as_raw_mut()[i] = DC_BIAS + (core::f32::consts::TAU * 30.0 * t).sin() * 0.3;
        }
        let wet_batch = make_batch(wet_in, 1.0, 1.0, 0.0, 0.5, 0.0);
        let wet_out = node_wet.process_buffer(wet_batch, block, &mut pool, &ctx);
        let Some(DataValue::Audio(wb)) = wet_out.get(0) else {
            panic!("Expected audio buffer")
        };
        if b == num_blocks - 1 {
            let r = wb.as_raw();
            tail_mean = r.iter().copied().sum::<f32>() / r.len() as f32;
        }
    }
    assert!(
        in_mean > 0.02,
        "test precondition: input must carry DC, got {in_mean}"
    );
    assert!(
        tail_mean.abs() < 0.01,
        "mix=1 DC blocker should remove DC from the wet path, got {tail_mean}"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oversampled_tilt_eq_frequency_response_invariance() {
    const SAMPLE_RATE: f32 = 44100.0;
    const NUM_FRAMES: usize = 1024;
    const LOW_FREQ_HZ: f32 = 200.0;
    const HIGH_FREQ_HZ: f32 = 3000.0;
    const SIGNAL_AMP: f32 = 0.2;
    const DARK_TONE: f32 = 0.15;
    const LOW_DRIVE: f32 = 0.05;
    const MAX_RELATIVE_DIFF: f32 = 0.18;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let ctx = default_ctx(f64::from(SAMPLE_RATE), 1);
    let mut pool = AudioBufferPool::new();

    let mut measure_tilt_ratio = |oversample_val: f32| -> f32 {
        let mut node = SaturationNode::default();
        let mut last_raw = alloc::vec::Vec::new();
        for block_idx in 0..8 {
            let mut buf = pool.get_audio_buffer(NUM_FRAMES, 1);
            for i in 0..NUM_FRAMES {
                let t = ((block_idx * NUM_FRAMES + i) as f32) / SAMPLE_RATE;
                buf.as_raw_mut()[i] = (core::f32::consts::TAU * LOW_FREQ_HZ * t).sin() * SIGNAL_AMP
                    + (core::f32::consts::TAU * HIGH_FREQ_HZ * t).sin() * SIGNAL_AMP;
            }
            let batch = make_batch(buf, LOW_DRIVE, 1.0, 0.0, DARK_TONE, oversample_val);
            let out = node.process_buffer(batch, NUM_FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio buffer")
            };
            if block_idx == 7 {
                last_raw = out_buf.as_raw().to_vec();
            }
        }

        let bin_magnitude = |target_hz: f32| -> f32 {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (i, &s) in last_raw.iter().enumerate() {
                let phase = -core::f64::consts::TAU * f64::from(target_hz) * (i as f64)
                    / f64::from(SAMPLE_RATE);
                re += f64::from(s) * phase.cos();
                im += f64::from(s) * phase.sin();
            }
            (re.hypot(im) / (NUM_FRAMES as f64)) as f32
        };

        let low_mag = bin_magnitude(LOW_FREQ_HZ);
        let high_mag = bin_magnitude(HIGH_FREQ_HZ);
        low_mag / high_mag.max(1e-6)
    };

    let ratio_1x = measure_tilt_ratio(0.0);
    let ratio_2x = measure_tilt_ratio(1.0);
    let rel_diff = (ratio_1x - ratio_2x).abs() / ratio_1x;

    assert!(
        ratio_1x > 1.3,
        "Dark tilt EQ must boost lows relative to highs at 1x, got ratio {ratio_1x}"
    );
    assert!(
        rel_diff < MAX_RELATIVE_DIFF,
        "2x oversampled tilt EQ ratio ({ratio_2x:.3}) diverged from 1x ({ratio_1x:.3}), rel_diff={rel_diff:.3}"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_tube_and_tape_drive_makeup_prevents_gain_explosion() {
    const NUM_SAMPLES: usize = 1000;
    const INPUT_AMP: f32 = 0.5;
    const LOW_DRIVE: f32 = 0.1;
    const HIGH_DRIVE: f32 = 1.0;
    const MAX_PEAK_CEILING: f32 = 1.0;
    const MAX_RMS_GROWTH_RATIO: f32 = 1.35;

    let measure_rms_and_peak = |model_fn: fn(f32, f32) -> f32, drive: f32| -> (f32, f32) {
        let mut sum_sq = 0.0f32;
        let mut peak = 0.0f32;
        for i in 0..NUM_SAMPLES {
            let phase = core::f32::consts::TAU * (i as f32) / (NUM_SAMPLES as f32);
            let x = phase.sin() * INPUT_AMP;
            let y = model_fn(x, drive);
            sum_sq += y * y;
            peak = peak.max(y.abs());
        }
        let rms = (sum_sq / (NUM_SAMPLES as f32)).sqrt();
        (rms, peak)
    };

    let (tube_rms_low, _) = measure_rms_and_peak(SaturationNode::tube_saturate, LOW_DRIVE);
    let (tube_rms_high, tube_peak_high) =
        measure_rms_and_peak(SaturationNode::tube_saturate, HIGH_DRIVE);

    let (tape_rms_low, _) = measure_rms_and_peak(SaturationNode::tape_saturate, LOW_DRIVE);
    let (tape_rms_high, tape_peak_high) =
        measure_rms_and_peak(SaturationNode::tape_saturate, HIGH_DRIVE);

    assert!(
        tube_peak_high <= MAX_PEAK_CEILING,
        "Tube saturation peak at full drive ({tube_peak_high}) must not exceed {MAX_PEAK_CEILING}"
    );
    assert!(
        tape_peak_high <= MAX_PEAK_CEILING,
        "Tape saturation peak at full drive ({tape_peak_high}) must not exceed {MAX_PEAK_CEILING}"
    );
    assert!(
        tube_rms_high / tube_rms_low <= MAX_RMS_GROWTH_RATIO,
        "Tube drive makeup must prevent RMS explosion: low={tube_rms_low:.3}, high={tube_rms_high:.3}"
    );
    assert!(
        tape_rms_high / tape_rms_low <= MAX_RMS_GROWTH_RATIO,
        "Tape drive makeup must prevent RMS explosion: low={tape_rms_low:.3}, high={tape_rms_high:.3}"
    );
}

#[test]
fn test_stereo_interleaved_oversampling_fast_path_no_realloc() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = SaturationNode::default();
    assert!(
        node.oversample_channel_bufs[0].len() >= MAX_OVERSAMPLE_BLOCK * 2,
        "Default oversample_channel_bufs[0] must pre-allocate MAX_OVERSAMPLE_BLOCK * 2 floats, got {}",
        node.oversample_channel_bufs[0].len()
    );
    let wet_ptr_before = node.oversample_channel_bufs[0].as_ptr();
    let wet_cap_before = node.oversample_channel_bufs[0].capacity();

    let mut pool = AudioBufferPool::new();
    let sample_rate = 44_100.0;
    let ctx = ProcessContext {
        channels: 2,
        sample_rate,
        ..ProcessContext::default()
    };

    let frames = 512;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        in_buf.as_raw_mut()[i * 2] = (core::f32::consts::TAU * 440.0 * t).sin() * 0.6;
        in_buf.as_raw_mut()[i * 2 + 1] = (core::f32::consts::TAU * 660.0 * t).sin() * 0.5;
    }

    let batch = make_batch(in_buf, 0.75, 1.0, 0.0, 0.5, 1.0);
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected stereo audio buffer");
    };

    assert_eq!(node.oversample_channel_bufs[0].as_ptr(), wet_ptr_before);
    assert_eq!(node.oversample_channel_bufs[0].capacity(), wet_cap_before);

    let raw = out_buf.as_raw();
    assert_eq!(raw.len(), frames * 2);
    assert!(raw.iter().all(|s| s.is_finite()));
    let energy_l: f32 = raw.iter().step_by(2).map(|s| s * s).sum();
    let energy_r: f32 = raw.iter().skip(1).step_by(2).map(|s| s * s).sum();
    assert!(
        energy_l > 1.0,
        "Left channel must be non-silent, got {energy_l}"
    );
    assert!(
        energy_r > 1.0,
        "Right channel must be non-silent, got {energy_r}"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}
