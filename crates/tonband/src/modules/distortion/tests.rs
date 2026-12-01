use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

#[test]
fn test_distortion_dsp_comprehensive() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut()[0] = 0.5;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0), // mode (Tanh)
        DataValue::Control(1.0), // drive
        DataValue::Control(1.0), // mix
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample off
        DataValue::Control(0.5), // tone
        DataValue::Control(0.0), // symmetry
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    // 0.5 * (1.0 + 1.0 * 10.0) = 5.5
    // tanh(5.5) ~ 0.9999
    assert!(raw[0] > 0.9);
    assert!(raw[0] < 1.01);
}

#[test]
fn test_distortion_zero_drive_and_mix() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Warm up smoothers so drive and mix converge from defaults to target.
    // GraphParameterSmoother uses a 5ms one-pole filter (α ≈ 0.0045 at 44.1kHz).
    // Each block advances ~65 samples (1 block-level + 64 per-sample), so we
    // need ~50 blocks (≈ 3250 steps) to cross the 1e-6 snap threshold.
    for _ in 0..50 {
        let warmup = pool.get_audio_buffer_zeroed(64, 1);
        let warmup_batch = DataBatch::new(vec![
            DataValue::Audio(warmup),
            DataValue::Control(0.0), // mode
            DataValue::Control(0.0), // drive 0
            DataValue::Control(0.0), // mix 0 (dry)
            DataValue::Control(1.0), // gain 1
            DataValue::Control(0.0), // oversample off
            DataValue::Control(0.5), // tone
            DataValue::Control(0.0), // symmetry
            DataValue::Control(8.0), // bits
            DataValue::Control(1.0), // downsample
        ]);
        node.process_buffer(warmup_batch, 64, &mut pool, &ctx);
    }

    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut()[0] = 0.5;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0), // mode
        DataValue::Control(0.0), // drive 0
        DataValue::Control(0.0), // mix 0 (dry)
        DataValue::Control(1.0), // gain 1
        DataValue::Control(0.0), // oversample off
        DataValue::Control(0.5), // tone
        DataValue::Control(0.0), // symmetry
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    assert!((raw[0] - 0.5).abs() < 0.001); // pure dry signal
}

/// Verify that 2× oversampling reduces aliasing energy from distortion.
///
/// We generate a 5kHz sine wave, distort it heavily, and compare the
/// spectral energy above Nyquist/2 with and without oversampling.
#[test]
fn test_distortion_oversampling_reduces_aliasing() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 44100.0;
    let freq = 5000.0;
    let num_frames = 512;

    // Generate a sine wave input
    let mut sine_input = Vec::with_capacity(num_frames);
    for i in 0..num_frames {
        let t = i as f32 / sample_rate as f32;
        sine_input.push((2.0 * core::f32::consts::PI * freq * t).sin() * 0.8);
    }

    let ctx = ProcessContext {
        channels: 1,
        sample_rate,
        ..ProcessContext::default()
    };

    // Process WITHOUT oversampling
    let mut node_no_os = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let mut in_buf = pool.get_audio_buffer(num_frames, 1);
    in_buf.as_raw_mut()[..num_frames].copy_from_slice(&sine_input);
    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0), // mode
        DataValue::Control(1.0), // drive max
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample OFF
        DataValue::Control(0.5), // tone
        DataValue::Control(0.0), // symmetry
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);
    let out_no_os = node_no_os.process_buffer(input_batch, num_frames, &mut pool, &ctx);
    let raw_no_os: Vec<f32> = match out_no_os.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
        _ => panic!("Expected audio buffer"),
    };

    // Process WITH oversampling
    let mut node_os = DistortionNode::default();
    let mut in_buf2 = pool.get_audio_buffer(num_frames, 1);
    in_buf2.as_raw_mut()[..num_frames].copy_from_slice(&sine_input);
    let input_batch2 = DataBatch::new(vec![
        DataValue::Audio(in_buf2),
        DataValue::Control(0.0), // mode
        DataValue::Control(1.0), // drive max
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(1.0), // oversample ON
        DataValue::Control(0.5), // tone
        DataValue::Control(0.0), // symmetry
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);
    let out_os = node_os.process_buffer(input_batch2, num_frames, &mut pool, &ctx);
    let raw_os: Vec<f32> = match out_os.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
        _ => panic!("Expected audio buffer"),
    };

    // Measure energy above Nyquist/2 using DFT
    let n = num_frames;
    let upper_start = n / 4;

    let energy_upper = |signal: &[f32]| -> f64 {
        let mut total = 0.0f64;
        for k in upper_start..n / 2 {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (i, &s) in signal.iter().enumerate() {
                let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
                re += s as f64 * angle.cos();
                im += s as f64 * angle.sin();
            }
            total += re * re + im * im;
        }
        total
    };

    let energy_no_os = energy_upper(&raw_no_os);
    let energy_os = energy_upper(&raw_os);

    // Oversampled version should have noticeably less aliasing energy
    assert!(
        energy_os < energy_no_os,
        "Oversampled aliasing energy ({energy_os:.2}) should be less than non-oversampled ({energy_no_os:.2})"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_distortion_default_values() {
    let node = DistortionNode::default();
    assert_eq!(node.mode, 0.0);
    assert_eq!(node.drive, 0.5);
    assert_eq!(node.mix, 1.0);
    assert_eq!(node.gain, 1.0);
    assert_eq!(
        node.oversample,
        if cfg!(feature = "embedded-dsp") {
            0.0
        } else {
            1.0
        }
    );
    assert_eq!(node.tone, 0.5);
    assert_eq!(node.symmetry, 0.0);
    assert_eq!(node.bits, 8.0);
    assert_eq!(node.downsample, 1.0);
}

#[test]
fn test_distortion_wavefolder_produces_folded_output() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut()[0] = 0.8;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(2.0), // mode: Wavefolder
        DataValue::Control(4.0), // drive (folds)
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample off
        DataValue::Control(0.5), // tone
        DataValue::Control(0.0), // symmetry
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    // Wavefolder should fold signal, output should be within [-1, 1]
    assert!(
        raw[0].abs() <= 1.0,
        "Wavefolder should produce bounded output, got {}",
        raw[0]
    );
    // Output should differ from input since folds > 1
    assert!(
        (raw[0] - 0.8).abs() > 0.01,
        "Wavefolder should alter the signal"
    );
}

#[test]
fn test_distortion_max_drive_no_nan() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(128, 1);
    for (i, sample) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *sample = (i as f32 / 128.0 * core::f32::consts::TAU * 3.0).sin();
    }

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0),  // mode: Tanh
        DataValue::Control(10.0), // drive at absolute max
        DataValue::Control(1.0),  // mix full wet
        DataValue::Control(1.0),  // gain
        DataValue::Control(0.0),  // oversample off
        DataValue::Control(0.5),  // tone
        DataValue::Control(0.0),  // symmetry
        DataValue::Control(8.0),  // bits
        DataValue::Control(1.0),  // downsample
    ]);

    let out = node.process_buffer(input_batch, 128, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    for (i, &sample) in out_buf.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Distortion sample {i} should be finite at max drive, got {sample}"
        );
    }
}

#[test]
fn test_distortion_zero_length_buffer() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let in_buf = pool.get_audio_buffer_zeroed(0, 1);
    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(1.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(0.0),
        DataValue::Control(8.0),
        DataValue::Control(1.0),
    ]);

    // Should not panic
    let _out = node.process_buffer(input_batch, 0, &mut pool, &ctx);
}

#[test]
fn test_distortion_all_modes_max_drive_stability() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Test all 10 distortion modes (0..=9) with max drive
    for mode in 0..=9 {
        let mut node = DistortionNode::default();

        let mut in_buf = pool.get_audio_buffer(64, 1);
        for (i, sample) in in_buf.as_raw_mut().iter_mut().enumerate() {
            *sample = (i as f32 / 64.0 * core::f32::consts::TAU * 2.0).sin() * 0.9;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(mode as f32), // mode
            DataValue::Control(10.0),        // max drive
            DataValue::Control(1.0),         // full wet
            DataValue::Control(1.0),         // gain
            DataValue::Control(0.0),         // no oversample
            DataValue::Control(0.5),         // tone
            DataValue::Control(0.0),         // symmetry
            DataValue::Control(8.0),         // bits
            DataValue::Control(1.0),         // downsample
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer for mode {mode}");
        };

        for (i, &sample) in out_buf.as_raw().iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Distortion mode {mode} sample {i} should be finite at max drive, got {sample}"
            );
        }
    }
}

/// Verify that overdrive mode applies the tone low-pass filter.
#[test]
fn test_distortion_overdrive_tone_filter() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Process with low tone (heavy filtering)
    let mut node_lo = DistortionNode::default();
    let mut in_buf = pool.get_audio_buffer(256, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32 / 256.0 * core::f32::consts::TAU * 20.0).sin() * 0.5;
    }
    let batch_lo = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),  // mode: Overdrive
        DataValue::Control(5.0),  // drive
        DataValue::Control(1.0),  // mix full wet
        DataValue::Control(1.0),  // gain
        DataValue::Control(0.0),  // oversample off
        DataValue::Control(0.05), // tone very low (heavy LP)
        DataValue::Control(0.0),  // symmetry
        DataValue::Control(8.0),  // bits
        DataValue::Control(1.0),  // downsample
    ]);
    let out_lo = node_lo.process_buffer(batch_lo, 256, &mut pool, &ctx);
    let energy_lo: f32 = match out_lo.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().iter().map(|s| s * s).sum(),
        _ => panic!("Expected audio buffer"),
    };

    // Process with high tone (no filtering)
    let mut node_hi = DistortionNode::default();
    let mut in_buf2 = pool.get_audio_buffer(256, 1);
    for (i, s) in in_buf2.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32 / 256.0 * core::f32::consts::TAU * 20.0).sin() * 0.5;
    }
    let batch_hi = DataBatch::new(vec![
        DataValue::Audio(in_buf2),
        DataValue::Control(1.0), // mode: Overdrive
        DataValue::Control(5.0), // drive
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample off
        DataValue::Control(1.0), // tone max (no LP)
        DataValue::Control(0.0), // symmetry
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);
    let out_hi = node_hi.process_buffer(batch_hi, 256, &mut pool, &ctx);
    let energy_hi: f32 = match out_hi.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw().iter().map(|s| s * s).sum(),
        _ => panic!("Expected audio buffer"),
    };

    assert!(
        energy_lo < energy_hi,
        "Low tone should produce less energy than high tone: lo={energy_lo:.4} hi={energy_hi:.4}"
    );
}

/// Verify that bitcrusher mode quantizes the signal.
#[test]
fn test_distortion_bitcrusher_quantization() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(128, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = i as f32 / 128.0; // smooth ramp from 0 to 1
    }

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(3.0), // mode: Bitcrusher
        DataValue::Control(1.0), // drive (unused for bitcrusher)
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample off
        DataValue::Control(0.5), // tone (unused)
        DataValue::Control(0.0), // symmetry (unused)
        DataValue::Control(4.0), // bits = 4 (coarse quantization: 16 steps)
        DataValue::Control(1.0), // downsample = 1
    ]);

    let out = node.process_buffer(input_batch, 128, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    // With 4-bit depth (16 steps), the output should have discrete steps.
    // Count unique values — should be far fewer than 128 unique input values.
    let mut unique = alloc::vec::Vec::new();
    for &s in raw {
        let quantized = (s * 1000.0).round() as i32; // reduce float noise
        if !unique.contains(&quantized) {
            unique.push(quantized);
        }
    }
    assert!(
        unique.len() < 30,
        "4-bit bitcrusher should produce few unique values, got {}",
        unique.len()
    );
}

/// Verify that wavefolder symmetry offset shifts the fold center.
#[test]
fn test_distortion_wavefolder_symmetry_offset() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Process with zero symmetry
    let mut node_sym0 = DistortionNode::default();
    let mut in_buf = pool.get_audio_buffer(64, 1);
    in_buf.as_raw_mut()[0] = 0.5;
    let batch_sym0 = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(2.0), // mode: Wavefolder
        DataValue::Control(4.0), // drive (folds)
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample off
        DataValue::Control(0.5), // tone
        DataValue::Control(0.0), // symmetry = 0
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);
    let out_sym0 = node_sym0.process_buffer(batch_sym0, 64, &mut pool, &ctx);
    let val_sym0 = match out_sym0.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw()[0],
        _ => panic!("Expected audio buffer"),
    };

    // Process with positive symmetry offset
    let mut node_sym1 = DistortionNode::default();
    let mut in_buf2 = pool.get_audio_buffer(64, 1);
    in_buf2.as_raw_mut()[0] = 0.5;
    let batch_sym1 = DataBatch::new(vec![
        DataValue::Audio(in_buf2),
        DataValue::Control(2.0), // mode: Wavefolder
        DataValue::Control(4.0), // drive (folds)
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample off
        DataValue::Control(0.5), // tone
        DataValue::Control(0.8), // symmetry = 0.8
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);
    let out_sym1 = node_sym1.process_buffer(batch_sym1, 64, &mut pool, &ctx);
    let val_sym1 = match out_sym1.get(0) {
        Some(DataValue::Audio(b)) => b.as_raw()[0],
        _ => panic!("Expected audio buffer"),
    };

    assert!(
        (val_sym0 - val_sym1).abs() > 0.01,
        "Symmetry offset should change the wavefolder output: sym0={val_sym0}, sym1={val_sym1}"
    );
}

/// Verify that the `fold()` function produces correct boundary reflections.
#[test]
fn test_distortion_fold_function_boundaries() {
    // fold(0) should give 0 (input 0 + 1 = 1, 1 % 4 = 1, < 2 => 1-1 = 0)
    assert!(
        (DistortionNode::fold(0.0)).abs() < 0.01,
        "fold(0) should be ~0"
    );
    // fold(1) should give 1 (input 1 + 1 = 2, 2 % 4 = 2, >= 2 => 3-2 = 1)
    assert!(
        (DistortionNode::fold(1.0) - 1.0).abs() < 0.01,
        "fold(1) should be ~1, got {}",
        DistortionNode::fold(1.0)
    );
    // fold(-1) should give -1 (input -1 + 1 = 0, 0 % 4 = 0, < 2 => 0-1 = -1)
    assert!(
        (DistortionNode::fold(-1.0) - (-1.0)).abs() < 0.01,
        "fold(-1) should be ~-1, got {}",
        DistortionNode::fold(-1.0)
    );
    // All outputs should be in [-1, 1]
    for i in -100..=100 {
        let x = i as f32 * 0.1;
        let folded = DistortionNode::fold(x);
        assert!(
            (-1.0..=1.0).contains(&folded),
            "fold({x}) = {folded} should be in [-1, 1]"
        );
    }
}

/// Verify stereo distortion processing produces the correct number of
/// output samples and all are finite.
#[test]
fn test_distortion_stereo_processing() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let frames = 64;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32 / (frames * 2) as f32 * core::f32::consts::TAU * 3.0).sin() * 0.6;
    }

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0), // mode: Tanh
        DataValue::Control(2.0), // moderate drive
        DataValue::Control(1.0), // mix full wet
        DataValue::Control(1.0), // gain
        DataValue::Control(0.0), // oversample off
        DataValue::Control(0.5), // tone
        DataValue::Control(0.0), // symmetry
        DataValue::Control(8.0), // bits
        DataValue::Control(1.0), // downsample
    ]);

    let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    assert_eq!(raw.len(), frames * 2, "Should have {frames}×2 samples");
    for (i, &s) in raw.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Stereo distortion sample {i} should be finite, got {s}"
        );
    }
}

#[test]
fn test_distortion_dc_blocker_attenuates_dc() {
    let mut node = DistortionNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Send a constant DC value of 0.5 through wavefolder distortion with symmetry=0.5
    let frames = 512;
    for _ in 0..10 {
        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
        for s in in_buf.as_raw_mut() {
            *s = 0.5;
        }
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0), // mode: Wavefolder
            DataValue::Control(2.0), // drive
            DataValue::Control(1.0), // mix
            DataValue::Control(1.0), // gain
            DataValue::Control(0.0), // oversample
            DataValue::Control(0.5), // tone
            DataValue::Control(0.5), // symmetry
            DataValue::Control(8.0), // bits
            DataValue::Control(1.0), // downsample
        ]);
        let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);
        assert_ne!(out.len(), 0);
    }

    // After settling, DC component should be close to zero
    let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
    for s in in_buf.as_raw_mut() {
        *s = 0.5;
    }
    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(2.0),
        DataValue::Control(2.0),
        DataValue::Control(1.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(8.0),
        DataValue::Control(1.0),
    ]);
    let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };
    let last_sample = *out_buf.as_raw().last().unwrap();
    assert!(
        last_sample.abs() < 0.05,
        "DC blocker should attenuate constant DC offset, got {last_sample}"
    );
}

#[test]
fn test_sq_fx_distortion_oversampled_parallel_mix_phase_coherence_and_latency() {
    const SR_HZ: f64 = 48_000.0;
    const TEST_FREQ_HZ: f32 = 8_000.0;
    const SMALL_SIGNAL_AMP: f32 = 0.04;
    const FRAMES: usize = 512;
    const EXPECTED_OS_LATENCY: u32 = 2;
    const MIN_PARALLEL_RATIO: f32 = 0.92;

    let mut node = DistortionNode::default();
    node.oversample = 1.0;
    assert_eq!(
        node.latency_samples(),
        EXPECTED_OS_LATENCY,
        "2x oversampled DistortionNode must report 2-sample group delay for PDC"
    );
    node.oversample = 0.0;
    assert_eq!(node.latency_samples(), 0);
    node.oversample = 1.0;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: SR_HZ,
        ..ProcessContext::default()
    };
    node.activate(SR_HZ, FRAMES);

    let mut settled_out = Vec::new();
    for blk in 0..4 {
        let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
            let t = ((blk * FRAMES + i) as f32) / (SR_HZ as f32);
            *s = SMALL_SIGNAL_AMP * libm::sinf(core::f32::consts::TAU * TEST_FREQ_HZ * t);
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0), // Tanh
            DataValue::Control(0.0), // drive = 0 (unity slope)
            DataValue::Control(0.5), // 50/50 parallel dry/wet blend
            DataValue::Control(1.0), // gain = 1
            DataValue::Control(1.0), // oversample ON
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(8.0),
            DataValue::Control(1.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        if blk == 3
            && let Some(DataValue::Audio(b)) = out.get(0)
        {
            settled_out.extend_from_slice(b.as_raw());
        }
        out.return_to_pool(&mut pool);
    }

    let expected_rms = SMALL_SIGNAL_AMP * core::f32::consts::FRAC_1_SQRT_2;
    let out_rms =
        libm::sqrtf(settled_out.iter().map(|s| s * s).sum::<f32>() / (settled_out.len() as f32));
    assert!(
        out_rms >= expected_rms * MIN_PARALLEL_RATIO,
        "50/50 oversampled parallel mix comb-cancelled HF at 8 kHz: out_rms={out_rms:.5}, expected>={:.5}",
        expected_rms * MIN_PARALLEL_RATIO
    );
}

#[test]
fn test_ml88_oversampled_zero_mix_unity_passthrough_and_click_free_mix_sweep() {
    const SR_HZ: f64 = 48_000.0;
    const FRAMES: usize = 256;
    const DC_BIAS: f32 = 0.4;
    const SINE_AMP: f32 = 0.3;
    const SINE_HZ: f32 = 30.0;
    const SWEEP_AMP: f32 = 0.35;
    const SWEEP_HZ: f32 = 440.0;
    const MAX_DRY_DIFF: f32 = 1.0e-6;
    const MAX_SWEEP_STEP: f32 = 0.16;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: SR_HZ,
        ..ProcessContext::default()
    };

    let dry_in: Vec<f32> = (0..FRAMES)
        .map(|i| {
            DC_BIAS
                + SINE_AMP * libm::sinf(core::f32::consts::TAU * SINE_HZ * (i as f32) / 48_000.0)
        })
        .collect();
    let mut node = DistortionNode {
        mode: 2.0,
        drive: 2.0,
        mix: 0.0,
        gain: 1.0,
        oversample: 1.0,
        symmetry: 0.5,
        ..DistortionNode::default()
    };
    let mut in_buf = pool.get_audio_buffer(FRAMES, 1);
    in_buf.as_raw_mut()[..FRAMES].copy_from_slice(&dry_in);
    let batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(2.0),
        DataValue::Control(2.0),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
        DataValue::Control(1.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(8.0),
        DataValue::Control(1.0),
    ]);
    let mut out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    if let Some(out_buf) = out.take_audio(0, &mut pool) {
        let max_diff = out_buf
            .as_raw()
            .iter()
            .zip(&dry_in)
            .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
        pool.return_audio_buffer(out_buf);
        assert!(
            max_diff < MAX_DRY_DIFF,
            "Oversampled mix=0.0 must pass DC + 30 Hz untouched within 1e-6, got {max_diff:.8}"
        );
    } else {
        panic!("expected audio output");
    }

    let mut prev = 0.0_f32;
    let mut max_step = 0.0_f32;
    for (blk, &mix_val) in [0.0_f32, 0.5, 1.0, 0.0].iter().enumerate() {
        let mut s_buf = pool.get_audio_buffer(FRAMES, 1);
        for (i, slot) in s_buf.as_raw_mut()[..FRAMES].iter_mut().enumerate() {
            let t = ((blk * FRAMES + i) as f32) / 48_000.0;
            *slot = SWEEP_AMP * libm::sinf(core::f32::consts::TAU * SWEEP_HZ * t);
        }
        let s_batch = DataBatch::new(vec![
            DataValue::Audio(s_buf),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
            DataValue::Control(mix_val),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(8.0),
            DataValue::Control(1.0),
        ]);
        let mut s_out = node.process_buffer(s_batch, FRAMES, &mut pool, &ctx);
        if let Some(b) = s_out.take_audio(0, &mut pool) {
            for &s in b.as_raw() {
                if blk > 0 {
                    max_step = max_step.max((s - prev).abs());
                }
                prev = s;
            }
            pool.return_audio_buffer(b);
        }
    }
    assert!(
        max_step < MAX_SWEEP_STEP,
        "Live oversampled mix sweep 0->0.5->1->0 clicked: max_step={max_step:.4}"
    );
}
