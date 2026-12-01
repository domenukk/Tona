use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

#[test]
fn test_ladder_filter_basic_silence() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);
    let frames = 128;

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let audio_in = pool.get_audio_buffer_zeroed(frames, 2);
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        return;
    };

    for &sample in audio_out.as_raw() {
        assert_eq!(sample, 0.0);
    }
}

#[test]
fn test_ladder_filter_lowpass_effect() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 512;

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    let raw_in = audio_in.as_raw_mut();
    for (i, sample) in raw_in.iter_mut().enumerate().take(frames) {
        *sample = if i % 2 == 0 { 1.0 } else { -1.0 };
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    node.set_parameter("cutoff", DataValue::Control(100.0));

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        return;
    };

    let mut max_amp = 0.0f32;
    for &sample in audio_out.as_raw() {
        if sample.abs() > max_amp {
            max_amp = sample.abs();
        }
    }
    assert!(
        max_amp < 0.1,
        "High frequency signal should be attenuated. Max amp: {max_amp}"
    );
}

#[test]
fn test_ladder_filter_resonance_ringing() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 512;

    node.set_parameter("cutoff", DataValue::Control(1000.0));
    node.set_parameter("res", DataValue::Control(3.9));

    // Warm up: run silence blocks so the smoothers converge to target values
    for _ in 0..10 {
        let mut warmup = DataBatch::with_capacity_and_pool(1, &mut pool);
        let warmup_audio = pool.get_audio_buffer_zeroed(frames, 1);
        warmup.push_with_pool(DataValue::Audio(warmup_audio), &mut pool);
        node.process_buffer(warmup, frames, &mut pool, &context);
    }

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer_zeroed(frames, 1);
    audio_in.as_raw_mut()[0] = 1.0;
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        return;
    };

    let raw_out = audio_out.as_raw();
    let mut energy_first_half = 0.0;
    let mut energy_second_half = 0.0;
    for i in 0..256 {
        energy_first_half += raw_out[i].powi(2);
        energy_second_half += raw_out[i + 256].powi(2);
    }

    assert!(
        energy_second_half > 0.01 * energy_first_half,
        "Filter should ring with high resonance. First half energy: {energy_first_half}, Second half energy: {energy_second_half}"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_oversampling_stability() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    node.set_parameter("oversample", DataValue::Control(1.0));
    node.set_parameter("cutoff", DataValue::Control(2000.0));
    node.set_parameter("resonance", DataValue::Control(2.0));

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    let mut rng = 123_456_789_u32;
    let raw_in = audio_in.as_raw_mut();
    for sample in raw_in.iter_mut() {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *sample = (rng as f32 / u32::MAX as f32) * 2.0 - 1.0;
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        return;
    };

    for &sample in audio_out.as_raw() {
        assert!(sample.is_finite(), "Output should be finite, got {sample}");
    }
}

#[test]
fn test_ladder_filter_audio_rate_cutoff() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    let mut inputs = DataBatch::with_capacity_and_pool(2, &mut pool);

    let mut audio_in = pool.get_audio_buffer_zeroed(frames, 1);
    audio_in.as_raw_mut()[0] = 1.0;
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let mut cutoff_mod = pool.get_audio_buffer(frames, 1);
    let raw_cutoff = cutoff_mod.as_raw_mut();
    for (i, sample) in raw_cutoff.iter_mut().enumerate().take(frames) {
        *sample = 1000.0 + 500.0 * (i as f32 / frames as f32).sin();
    }
    inputs.push_with_pool(DataValue::Audio(cutoff_mod), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        return;
    };

    assert_eq!(audio_out.frames(), frames);
    let mut non_zero = false;
    for &sample in audio_out.as_raw() {
        if sample.abs() > 0.0 {
            non_zero = true;
            break;
        }
    }
    assert!(non_zero, "Output should not be silence");
}

#[test]
fn test_ladder_filter_audio_rate_resonance() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    let mut inputs = DataBatch::with_capacity_and_pool(3, &mut pool);

    let mut audio_in = pool.get_audio_buffer_zeroed(frames, 1);
    audio_in.as_raw_mut()[0] = 1.0;
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    inputs.push_with_pool(DataValue::Control(1000.0), &mut pool);

    let mut res_mod = pool.get_audio_buffer(frames, 1);
    let raw_res = res_mod.as_raw_mut();
    for (i, sample) in raw_res.iter_mut().enumerate().take(frames) {
        *sample = 2.0 + 1.9 * (i as f32 / frames as f32).cos();
    }
    inputs.push_with_pool(DataValue::Audio(res_mod), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        return;
    };

    assert_eq!(audio_out.frames(), frames);
    let mut non_zero = false;
    for &sample in audio_out.as_raw() {
        if sample.abs() > 0.0 {
            non_zero = true;
            break;
        }
    }
    assert!(non_zero, "Output should not be silence");
}

#[test]
fn test_ladder_filter_max_resonance_no_nan() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 256;

    node.set_parameter("cutoff", DataValue::Control(1000.0));
    node.set_parameter("res", DataValue::Control(4.0)); // Maximum resonance

    // Warm up smoothers
    for _ in 0..10 {
        let mut warmup = DataBatch::with_capacity_and_pool(1, &mut pool);
        let warmup_audio = pool.get_audio_buffer_zeroed(frames, 1);
        warmup.push_with_pool(DataValue::Audio(warmup_audio), &mut pool);
        node.process_buffer(warmup, frames, &mut pool, &context);
    }

    // Send an impulse at max resonance
    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer_zeroed(frames, 1);
    audio_in.as_raw_mut()[0] = 1.0;
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        panic!("Expected audio output");
    };

    for (i, &sample) in audio_out.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Sample {i} should be finite at max resonance, got {sample}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_max_drive_no_nan() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    node.set_parameter("drive", DataValue::Control(10.0)); // Maximum drive

    // Warm up drive smoother
    for _ in 0..10 {
        let mut warmup = DataBatch::with_capacity_and_pool(1, &mut pool);
        let warmup_audio = pool.get_audio_buffer_zeroed(frames, 1);
        warmup.push_with_pool(DataValue::Audio(warmup_audio), &mut pool);
        node.process_buffer(warmup, frames, &mut pool, &context);
    }

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    for sample in audio_in.as_raw_mut().iter_mut() {
        *sample = 0.5;
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        panic!("Expected audio output");
    };

    for (i, &sample) in audio_out.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Sample {i} should be finite at max drive, got {sample}"
        );
    }
}

#[test]
fn test_ladder_filter_min_cutoff_stability() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    node.set_parameter("cutoff", DataValue::Control(10.0)); // Minimum cutoff

    // Warm up
    for _ in 0..10 {
        let mut warmup = DataBatch::with_capacity_and_pool(1, &mut pool);
        let warmup_audio = pool.get_audio_buffer_zeroed(frames, 1);
        warmup.push_with_pool(DataValue::Audio(warmup_audio), &mut pool);
        node.process_buffer(warmup, frames, &mut pool, &context);
    }

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
        *sample = if i % 2 == 0 { 1.0 } else { -1.0 };
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        panic!("Expected audio output");
    };

    for (i, &sample) in audio_out.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Sample {i} should be finite at min cutoff, got {sample}"
        );
    }
}

#[test]
fn test_ladder_filter_zero_length_buffer() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let audio_in = pool.get_audio_buffer_zeroed(0, 1);
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    // Should not panic
    let _outputs = node.process_buffer(inputs, 0, &mut pool, &context);
}

#[test]
fn test_ladder_filter_high_sample_count_stability() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 4096;

    node.set_parameter("cutoff", DataValue::Control(2000.0));
    node.set_parameter("res", DataValue::Control(3.5));
    node.set_parameter("drive", DataValue::Control(5.0));

    // Process many blocks to test long-term stability
    for block in 0..20 {
        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut audio_in = pool.get_audio_buffer(frames, 1);
        let raw = audio_in.as_raw_mut();
        for (i, sample) in raw.iter_mut().enumerate() {
            let t = (block * frames + i) as f32 / 44100.0;
            *sample = (core::f32::consts::TAU * 440.0 * t).sin() * 0.5;
        }
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let out_value = &outputs[0];
        let Some(audio_out) = out_value.as_audio() else {
            panic!("Expected audio output at block {block}");
        };

        for (i, &sample) in audio_out.as_raw().iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Sample {i} in block {block} should be finite, got {sample}"
            );
        }
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_max_resonance_with_max_drive() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 512;

    // Worst-case combo: max resonance + max drive
    node.set_parameter("cutoff", DataValue::Control(1000.0));
    node.set_parameter("res", DataValue::Control(4.0));
    node.set_parameter("drive", DataValue::Control(10.0));

    // Warm up smoothers
    for _ in 0..20 {
        let mut warmup = DataBatch::with_capacity_and_pool(1, &mut pool);
        let warmup_audio = pool.get_audio_buffer_zeroed(frames, 1);
        warmup.push_with_pool(DataValue::Audio(warmup_audio), &mut pool);
        node.process_buffer(warmup, frames, &mut pool, &context);
    }

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
        let t = i as f32 / 44100.0;
        *sample = (core::f32::consts::TAU * 440.0 * t).sin();
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        panic!("Expected audio output");
    };

    for (i, &sample) in audio_out.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Sample {i} should be finite with max res+drive, got {sample}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_activate_preallocates_state() {
    const ACTIVATE_SAMPLE_RATE_HZ: f64 = 44_100.0;
    const ACTIVATE_MAX_FRAMES: usize = 512;
    const EXPECTED_MIN_CHANNELS: usize = if EMBEDDED_BUILD { 2 } else { 8 };
    const EXPECTED_SCRATCH_LEN: usize = ACTIVATE_MAX_FRAMES * OVERSAMPLE_FACTOR;

    assert_eq!(DEFAULT_MAX_CHANNELS, EXPECTED_MIN_CHANNELS);

    let mut node = LadderFilterNode::default();
    let initial_states = node.states.len();
    let initial_scratch = node.scratch_1.len();

    // activate_impl should pre-allocate for DEFAULT_MAX_CHANNELS (2 on embedded-dsp, 8 on host)
    // and 2x max_frames when oversampling scratch is active.
    node.activate_impl(ACTIVATE_SAMPLE_RATE_HZ, ACTIVATE_MAX_FRAMES);

    assert!(
        node.states.len() >= EXPECTED_MIN_CHANNELS,
        "activate_impl should pre-allocate at least {EXPECTED_MIN_CHANNELS} channel states, got {}",
        node.states.len()
    );
    assert!(
        node.input_upsamplers.len() >= EXPECTED_MIN_CHANNELS,
        "activate_impl should pre-allocate at least {EXPECTED_MIN_CHANNELS} upsamplers, got {}",
        node.input_upsamplers.len()
    );
    assert!(
        node.output_downsamplers.len() >= EXPECTED_MIN_CHANNELS,
        "activate_impl should pre-allocate at least {EXPECTED_MIN_CHANNELS} downsamplers, got {}",
        node.output_downsamplers.len()
    );
    assert_eq!(
        node.scratch_1.len(),
        node.scratch_2.len(),
        "Both scratch buffers should have equal size"
    );

    // Verify it's at least as large as what we started with
    assert!(node.states.len() >= initial_states);
    assert!(node.scratch_1.len() >= initial_scratch);

    if EMBEDDED_BUILD {
        // Embedded defaults to oversample=0 to save SRAM until oversampling is explicitly enabled.
        assert_eq!(
            node.scratch_1.len(),
            DEFAULT_SCRATCH_CAPACITY,
            "embedded activate_impl with oversample=0 should keep scratch unallocated"
        );
        node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(1.0));
        node.activate_impl(ACTIVATE_SAMPLE_RATE_HZ, ACTIVATE_MAX_FRAMES);
    }

    assert!(
        node.scratch_1.len() >= EXPECTED_SCRATCH_LEN,
        "activate_impl should pre-allocate scratch for 2x max_frames ({EXPECTED_SCRATCH_LEN}), got {}",
        node.scratch_1.len()
    );
    assert_eq!(
        node.scratch_1.len(),
        node.scratch_2.len(),
        "Both scratch buffers should have equal size after oversampling activation"
    );
}

#[test]
fn test_ladder_filter_process_after_activate() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);
    let frames = 128;

    // Call activate_impl before process (the correct usage)
    node.activate_impl(44100.0, frames);

    let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
        *sample = if i % 2 == 0 { 0.5 } else { -0.5 };
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        panic!("Expected audio output");
    };

    assert_eq!(audio_out.frames(), frames);
    assert_eq!(audio_out.channels(), 2);
    for &sample in audio_out.as_raw() {
        assert!(sample.is_finite(), "Output should be finite, got {sample}");
    }
}

#[test]
fn test_ladder_filter_nan_recovery() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    node.set_parameter("cutoff", DataValue::Control(1000.0));
    node.set_parameter("res", DataValue::Control(2.0));

    // 1. Process clean impulse to establish a non-zero state
    {
        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut audio_in = pool.get_audio_buffer_zeroed(frames, 1);
        audio_in.as_raw_mut()[0] = 1.0;
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let audio_out = outputs[0].as_audio().unwrap();
        assert!(audio_out.as_raw().iter().any(|&s| s != 0.0));
    }

    // 2. Process a block containing NaN
    {
        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut audio_in = pool.get_audio_buffer(frames, 1);
        audio_in.as_raw_mut().fill(f32::NAN);
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let audio_out = outputs[0].as_audio().unwrap();

        // Output must be finite (not NaN)
        for &sample in audio_out.as_raw() {
            assert!(
                sample.is_finite(),
                "Output must be finite even when input is NaN, got {sample}"
            );
        }
    }

    // 3. Process another clean block, verify it has recovered and is not stuck in NaN
    {
        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut audio_in = pool.get_audio_buffer_zeroed(frames, 1);
        audio_in.as_raw_mut()[0] = 1.0; // New impulse
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let audio_out = outputs[0].as_audio().unwrap();

        for &sample in audio_out.as_raw() {
            assert!(
                sample.is_finite(),
                "Output must be finite during recovery, got {sample}"
            );
        }
        // Verify we actually get some signal (not just permanent silence)
        let has_signal = audio_out.as_raw().iter().any(|&s| s.abs() > 1e-5);
        assert!(
            has_signal,
            "Filter should recover and process new inputs, but got silence"
        );
    }
}

#[test]
fn test_ladder_filter_pitch_exponential_exact_octaves() {
    let filter = LadderFilterNode {
        cutoff: 1000.0,
        ..LadderFilterNode::default()
    };
    let cutoff = filter.cutoff;

    // Test exact octave modulation points: 2^m scaling
    let octaves = [
        (-2.0f32, 250.0f32),
        (-1.0f32, 500.0f32),
        (0.0f32, 1000.0f32),
        (1.0f32, 2000.0f32),
        (2.0f32, 4000.0f32),
    ];

    for (mod_val, expected_fc) in octaves {
        let actual_scaled = cutoff * mod_val.fast_exp2();
        let error_pct = (actual_scaled - expected_fc).abs() / expected_fc * 100.0;
        assert!(
            error_pct < 0.5,
            "Mod {mod_val}: Expected {expected_fc} Hz, got {actual_scaled} Hz (error {error_pct:.2}%)"
        );
    }
}

#[test]
fn test_ladder_filter_no_discontinuity_crossing_boundaries() {
    let filter = LadderFilterNode {
        cutoff: 1000.0,
        ..LadderFilterNode::default()
    };
    let cutoff = filter.cutoff;

    // Sweep modulation continuously across [-1.5, 1.5]
    let steps = 3000;
    let mut prev_sample = 0.0f32;
    let mut max_delta = 0.0f32;

    for i in 0..steps {
        let fc_mod = -1.5 + (3.0 * i as f32 / steps as f32);
        let fc_scaled = cutoff * fc_mod.fast_exp2();
        let delta = (fc_scaled - prev_sample).abs();
        if i > 0 && delta > max_delta {
            max_delta = delta;
        }
        prev_sample = fc_scaled;
    }

    // Max frequency change per step should be small and continuous (< 10 Hz per step), never 1000 Hz!
    assert!(
        max_delta < 10.0,
        "Discontinuity detected! Max delta = {max_delta} Hz (must be < 10 Hz)"
    );
}

#[test]
fn test_ladder_filter_scalar_vs_simd_bit_parity() {
    let mut pool = AudioBufferPool::new();
    let frames = 256usize;
    let sr = 48_000.0;

    for filter_type_val in [0.0f32, 1.0, 2.0, 3.0] {
        let mut node_scalar = LadderFilterNode::default();
        let mut node_simd = LadderFilterNode::default();
        node_scalar.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(1.0));
        node_simd.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(1.0));
        node_scalar.activate_impl(sr, frames);
        node_simd.activate_impl(sr, frames);

        let mut in_2ch = pool.get_audio_buffer(frames, 2);
        let mut in_8ch = pool.get_audio_buffer(frames, 8);
        for f in 0..frames {
            let t = f as f32 / sr as f32;
            let sig = 0.7 * (core::f32::consts::TAU * 220.0 * t).sin()
                + 0.35 * (core::f32::consts::TAU * 1320.0 * t).cos();
            for ch in 0..2 {
                assert!(in_2ch.set(f, ch, sig).is_ok());
            }
            for ch in 0..8 {
                assert!(in_8ch.set(f, ch, sig).is_ok());
            }
        }

        let make_batch = |audio: crate::graph::AudioBuffer, pool: &mut AudioBufferPool| {
            let mut b = pool.get_data_batch(7);
            b.truncate(0);
            b.push(DataValue::Audio(audio)); // 0: in
            b.push(DataValue::None); // 1: sidechain
            b.push(DataValue::Control(1400.0)); // 2: cutoff
            b.push(DataValue::Control(2.8)); // 3: res
            b.push(DataValue::Control(3.5)); // 4: drive
            b.push(DataValue::Control(1.0)); // 5: oversample
            b.push(DataValue::Control(filter_type_val)); // 6: filter_type
            b
        };

        let mut ctx_2 = ProcessContext::new(sr as f32, 0, 0);
        ctx_2.channels = 2;
        let mut ctx_8 = ProcessContext::new(sr as f32, 0, 0);
        ctx_8.channels = 8;

        let out_2_batch =
            node_scalar.process_buffer(make_batch(in_2ch, &mut pool), frames, &mut pool, &ctx_2);
        let out_8_batch =
            node_simd.process_buffer(make_batch(in_8ch, &mut pool), frames, &mut pool, &ctx_8);

        let out_2 = out_2_batch.get(0).unwrap().as_audio().unwrap();
        let out_8 = out_8_batch.get(0).unwrap().as_audio().unwrap();

        let mut max_err = 0.0f32;
        for f in 0..frames {
            let y_scalar = out_2.get(f, 0).unwrap();
            let y_simd = out_8.get(f, 0).unwrap();
            max_err = max_err.max((y_scalar - y_simd).abs());
        }
        assert!(
            max_err < 1e-4,
            "Scalar (2ch) vs SIMD (8ch) max error for filter_type={filter_type_val} is {max_err}, expected < 1e-4"
        );
    }
}

#[test]
fn test_ladder_open_lp24_zero_cost_passthrough_preserves_air() {
    let mut pool = AudioBufferPool::new();
    let mut node = LadderFilterNode::default();
    let frames = 128;
    let sr = 44_100.0;
    let ctx = crate::test_utils::make_context(2, sr);

    let mut input = pool.get_audio_buffer(frames, 2);
    for f in 0..frames {
        let s = libm::sinf(core::f32::consts::TAU * 16_000.0 * f as f32 / sr as f32) * 0.75;
        assert!(input.set(f, 0, s).is_ok());
        assert!(input.set(f, 1, -s).is_ok());
    }
    let expected = input.as_raw().to_vec();

    let mut batch = pool.get_data_batch(7);
    batch.truncate(0);
    batch.push(DataValue::Audio(input));
    batch.push(DataValue::None);
    batch.push(DataValue::Control(20_000.0));
    batch.push(DataValue::Control(0.0));
    batch.push(DataValue::Control(0.0));
    batch.push(DataValue::Control(0.0));
    batch.push(DataValue::Control(0.0));

    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };
    assert_eq!(
        out_buf.as_raw(),
        expected.as_slice(),
        "Open LP24 passthrough must be bit-exact unity"
    );
    out.return_to_pool(&mut pool);
}

#[test]
fn test_regression_ladder_filter_constants_and_parameter_aliases() {
    use crate::data_model::NodeState;
    let mut node = LadderFilterNode::default();
    assert!((node.sample_rate - DEFAULT_SAMPLE_RATE_HZ).abs() < 1e-4);

    for alias in [PARAM_CUTOFF, PARAM_FILTER_CUTOFF] {
        node.set_parameter_impl(alias, DataValue::Control(1650.0));
        assert!((node.cutoff - 1650.0).abs() < 1e-4);
        assert!((node.base_cutoff_hz - 1650.0).abs() < 1e-4);
        assert_eq!(
            node.get_parameter_impl(alias),
            Some(DataValue::Control(1650.0))
        );
    }
    for alias in [
        PARAM_RES,
        PARAM_RESONANCE,
        PARAM_FILTER_RES,
        PARAM_FILTER_RESONANCE,
    ] {
        node.set_parameter_impl(alias, DataValue::Control(2.4));
        assert!((node.res - 2.4).abs() < 1e-4);
        assert_eq!(
            node.get_parameter_impl(alias),
            Some(DataValue::Control(2.4))
        );
    }
    for alias in [PARAM_DRIVE, PARAM_DRV] {
        node.set_parameter_impl(alias, DataValue::Control(4.5));
        assert!((node.drive - 4.5).abs() < 1e-4);
        assert_eq!(
            node.get_parameter_impl(alias),
            Some(DataValue::Control(4.5))
        );
    }
    node.set_parameter_impl(PARAM_OVERSAMPLE, DataValue::Control(2.0));
    assert_eq!(
        node.get_parameter_impl(PARAM_OVERSAMPLE),
        Some(DataValue::Control(1.0))
    );
    node.set_parameter_impl(PARAM_OVERSAMPLE, DataValue::Control(-1.0));
    assert_eq!(
        node.get_parameter_impl(PARAM_OVERSAMPLE),
        Some(DataValue::Control(0.0))
    );
    for alias in [PARAM_FILTER_TYPE, PARAM_TYPE] {
        node.set_parameter_impl(alias, DataValue::Control(99.0));
        assert!((node.filter_type - MAX_FILTER_TYPE_INDEX).abs() < 1e-4);
        assert_eq!(
            node.get_parameter_impl(alias),
            Some(DataValue::Control(MAX_FILTER_TYPE_INDEX))
        );
    }

    let state = LadderFilterState::default();
    assert!((state.cutoff - DEFAULT_STATE_CUTOFF_HZ).abs() < 1e-4);
    assert_eq!(state.parameter_index(PARAM_CUTOFF), Some(PARAM_IDX_CUTOFF));
    assert_eq!(state.parameter_index(PARAM_RES), Some(PARAM_IDX_RESONANCE));
    assert_eq!(
        state.parameter_index(PARAM_RESONANCE),
        Some(PARAM_IDX_RESONANCE)
    );
    assert_eq!(state.parameter_index(PARAM_DRIVE), Some(PARAM_IDX_DRIVE));
    assert_eq!(
        state.parameter_index(PARAM_OVERSAMPLE),
        Some(PARAM_IDX_OVERSAMPLE)
    );
    assert_eq!(
        state.parameter_index(PARAM_FILTER_TYPE),
        Some(PARAM_IDX_FILTER_TYPE)
    );
    assert_eq!(
        state.parameter_index(PARAM_TYPE),
        Some(PARAM_IDX_FILTER_TYPE)
    );
}

#[test]
fn test_ladder_filter_mono_mod_buffer_in_stereo_graph_and_sidechain_recycled() {
    let mut pool = AudioBufferPool::new();
    let mut node = LadderFilterNode {
        cutoff: 20_000.0,
        base_cutoff_hz: 20_000.0,
        oversample: 0.0,
        ..Default::default()
    };
    let frames = 64;
    let sr = 48_000.0;
    let ctx = crate::test_utils::make_context(2, sr);

    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for f in 0..frames {
        let s = libm::sinf(core::f32::consts::TAU * 8_000.0 * (f as f32) / (sr as f32));
        assert!(in_buf.set(f, 0, s).is_ok());
        assert!(in_buf.set(f, 1, s).is_ok());
    }
    let sc_buf = pool.get_audio_buffer_zeroed(frames, 2);
    let mut mod_cutoff = pool.get_audio_buffer(frames, 1);
    mod_cutoff.as_raw_mut().fill(200.0);

    let free_before =
        pool.audio_buckets.iter().map(Vec::len).sum::<usize>() + pool.emergency_scratch.len();
    let mut batch = pool.get_data_batch(7);
    batch.truncate(0);
    batch.push(DataValue::Audio(in_buf));
    batch.push(DataValue::Audio(sc_buf));
    batch.push(DataValue::Audio(mod_cutoff));
    batch.push(DataValue::Control(0.0));
    batch.push(DataValue::Control(0.0));
    batch.push(DataValue::Control(0.0));
    batch.push(DataValue::Control(0.0));

    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    let tail_peak = (frames / 2..frames)
        .map(|f| out_buf.get(f, 0).unwrap_or(0.0).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        tail_peak < 0.05,
        "Mono 200Hz cutoff mod buffer in stereo graph must attenuate 8kHz across the entire block, got tail_peak={tail_peak}"
    );
    out.return_to_pool(&mut pool);
    let free_after =
        pool.audio_buckets.iter().map(Vec::len).sum::<usize>() + pool.emergency_scratch.len();
    assert_eq!(free_after, free_before + 3);
}

#[test]
fn test_ladder_filter_log_octave_glide_from_wide_open_passthrough_to_180hz() {
    const SR: f64 = 44_100.0;
    const BLOCK_FRAMES: usize = 64;
    const GLIDE_BLOCKS: usize = 16;
    const NOTE_E6_HZ: f32 = 1_318.510_3;

    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SR);
    let mut node = LadderFilterNode::default();
    node.activate_impl(SR, BLOCK_FRAMES);
    node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(0.0));
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(20_000.0));
    node.set_parameter(PARAM_RES, DataValue::Control(0.0));
    node.set_parameter(PARAM_DRIVE, DataValue::Control(0.0));

    let phase_inc = core::f32::consts::TAU * NOTE_E6_HZ / (SR as f32);
    let mut phase = 0.0_f32;
    let mut prev_sample = 0.0_f32;
    let mut open_energy = 0.0_f32;
    let mut open_samples = 0usize;

    for _ in 0..4 {
        let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 2);
        for frame in in_buf.frames_iter_mut() {
            let s = 0.8 * libm::sinf(phase);
            frame[0] = s;
            frame[1] = -s;
            phase += phase_inc;
        }
        let mut batch = pool.get_data_batch(7);
        batch.truncate(0);
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::None);
        batch.push(DataValue::Control(20_000.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));

        let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected open passthrough audio output");
        };
        for frame in out_buf.frames_iter() {
            open_energy += frame[0] * frame[0];
            open_samples += 1;
            prev_sample = frame[0];
        }
        out.return_to_pool(&mut pool);
    }
    assert!(node.was_open_passthrough);
    assert!((node.cutoff_smoother.current - 20_000.0).abs() < 1.0e-3);
    let open_rms = libm::sqrtf(open_energy / (open_samples as f32));

    node.set_parameter(PARAM_CUTOFF, DataValue::Control(180.0));
    assert!((node.cutoff - 180.0).abs() < 1.0e-3);

    let mut max_step = 0.0_f32;
    let mut tail_energy = 0.0_f32;
    let mut tail_samples = 0usize;
    for blk in 0..GLIDE_BLOCKS {
        let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 2);
        for frame in in_buf.frames_iter_mut() {
            let s = 0.8 * libm::sinf(phase);
            frame[0] = s;
            frame[1] = -s;
            phase += phase_inc;
        }
        let mut batch = pool.get_data_batch(7);
        batch.truncate(0);
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::None);
        batch.push(DataValue::Control(180.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));

        let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected glide audio output");
        };
        for frame in out_buf.frames_iter() {
            let s = frame[0];
            max_step = max_step.max((s - prev_sample).abs());
            prev_sample = s;
            if blk >= GLIDE_BLOCKS - 4 {
                tail_energy += s * s;
                tail_samples += 1;
            }
        }
        out.return_to_pool(&mut pool);
    }
    assert!((node.cutoff_smoother.target - 180.0).abs() < 1.0e-3);

    let tail_rms = libm::sqrtf(tail_energy / (tail_samples as f32));
    assert!(
        tail_rms < open_rms * 0.25,
        "Log-octave cutoff glide 20 kHz -> 180 Hz must attenuate 1,318.5 Hz by > 12 dB within 1,024 frames (open_rms={open_rms:.4}, tail_rms={tail_rms:.4})"
    );
    assert!(
        max_step < 0.16,
        "1,318.5 Hz glide must remain click-free without step discontinuity (max_step={max_step:.4})"
    );

    // Also verify click-free max_step < 0.08 on a 220 Hz tone during 20 kHz -> 180 Hz glide
    let mut low_node = LadderFilterNode::default();
    low_node.activate_impl(SR, BLOCK_FRAMES);
    low_node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(0.0));
    low_node.set_parameter(PARAM_CUTOFF, DataValue::Control(20_000.0));
    let low_inc = core::f32::consts::TAU * 220.0 / (SR as f32);
    let mut low_phase = 0.0_f32;
    let mut low_prev = 0.0_f32;
    for _ in 0..2 {
        let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 2);
        for frame in in_buf.frames_iter_mut() {
            let s = 0.8 * libm::cosf(low_phase);
            frame[0] = s;
            frame[1] = -s;
            low_phase += low_inc;
        }
        let mut batch = pool.get_data_batch(7);
        batch.truncate(0);
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::None);
        batch.push(DataValue::Control(20_000.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        let out = low_node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected warm-up output");
        };
        low_prev = out_buf.as_raw()[(BLOCK_FRAMES - 1) * 2];
        out.return_to_pool(&mut pool);
    }
    low_node.set_parameter(PARAM_CUTOFF, DataValue::Control(180.0));
    let mut low_max_step = 0.0_f32;
    for _ in 0..48 {
        let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, 2);
        for frame in in_buf.frames_iter_mut() {
            let s = 0.8 * libm::cosf(low_phase);
            frame[0] = s;
            frame[1] = -s;
            low_phase += low_inc;
        }
        let mut batch = pool.get_data_batch(7);
        batch.truncate(0);
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::None);
        batch.push(DataValue::Control(180.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        batch.push(DataValue::Control(0.0));
        let out = low_node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected sweep output");
        };
        for frame in out_buf.frames_iter() {
            let s = frame[0];
            low_max_step = low_max_step.max((s - low_prev).abs());
            low_prev = s;
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        low_max_step < 0.08,
        "20 kHz -> 180 Hz sweep clicked! low_max_step={low_max_step:.4}"
    );
    assert!(low_node.cutoff_smoother.is_settled());
    assert!((low_node.cutoff_smoother.current - 180.0).abs() < 1.0e-4);
}

#[test]
fn test_oversampled_wide_open_filter_preserves_pdc_latency() {
    use crate::graph::{DataBatch, DataValue, GraphNode};

    const PDC_SR_HZ: f64 = 48_000.0;
    const PDC_FRAMES: usize = 64;
    const PDC_IMPULSE_FRAME: usize = 16;
    const PDC_OPEN_CUTOFF_HZ: f32 = 20_000.0;

    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(STEREO_CHANNELS, PDC_SR_HZ);
    let ctrl = DataValue::Control;
    for mode in [
        OversampleMode::MinimumPhaseIir,
        OversampleMode::LinearPhaseFir,
    ] {
        let mut node = LadderFilterNode::default();
        node.set_oversample_mode(mode);
        node.oversample = 1.0;
        node.activate_impl(PDC_SR_HZ, PDC_FRAMES);
        let latency = node.latency_samples_impl() as usize;
        assert!(latency > 0);
        let mut in_buf = pool.get_audio_buffer_zeroed(PDC_FRAMES, STEREO_CHANNELS);
        in_buf
            .set(PDC_IMPULSE_FRAME, 0, 1.0)
            .expect("impulse ch0 in bounds");
        in_buf
            .set(PDC_IMPULSE_FRAME, 1, 1.0)
            .expect("impulse ch1 in bounds");
        let mut batch = DataBatch::with_capacity_and_pool(7, &mut pool);
        let vals = [
            DataValue::Audio(in_buf),
            DataValue::None,
            ctrl(PDC_OPEN_CUTOFF_HZ),
            ctrl(0.0),
            ctrl(0.0),
            ctrl(1.0),
            ctrl(0.0),
        ];
        for val in vals {
            batch.push_with_pool(val, &mut pool);
        }
        let out = node.process_buffer(batch, PDC_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("expected audio output");
        };
        let raw = out_buf.as_raw();
        let y0 = raw[PDC_IMPULSE_FRAME * STEREO_CHANNELS].abs();
        assert!(y0 < 0.05, "{mode:?} returned 0-latency impulse ({y0})");
        let (peak_frame, peak_amp) = (0..PDC_FRAMES)
            .map(|f| (f, raw[f * STEREO_CHANNELS].abs()))
            .fold((0usize, 0.0_f32), |b, c| if c.1 > b.1 { c } else { b });
        assert!(peak_amp > 0.3 && peak_frame >= PDC_IMPULSE_FRAME + latency);
        out.return_to_pool(&mut pool);
    }
}

#[test]
fn test_sq_fx_ladder_filter_smooths_base_cutoff_step_under_audio_rate_lfo() {
    const SR_HZ: f64 = 48_000.0;
    const FRAMES: usize = 64;
    const HIGH_CUTOFF_HZ: f32 = 4_000.0;
    const LOW_CUTOFF_HZ: f32 = 250.0;

    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(1, SR_HZ);
    let mut node = LadderFilterNode::default();
    node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(0.0));
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(HIGH_CUTOFF_HZ));
    node.set_parameter(PARAM_RES, DataValue::Control(1.2));
    node.activate_impl(SR_HZ, FRAMES);

    let run_block = |n: &mut LadderFilterNode, blk: usize, p: &mut AudioBufferPool| -> Vec<f32> {
        let mut audio_in = p.get_audio_buffer_zeroed(FRAMES, 1);
        for (i, s) in audio_in.as_raw_mut().iter_mut().enumerate() {
            let t = ((blk * FRAMES + i) as f32) / (SR_HZ as f32);
            *s = 0.5 * libm::sinf(core::f32::consts::TAU * 1_500.0 * t);
        }
        let lfo_zero = p.get_audio_buffer_zeroed(FRAMES, 1);
        let mut batch = DataBatch::with_capacity_and_pool(3, p);
        batch.push_with_pool(DataValue::Audio(audio_in), p);
        batch.push_with_pool(DataValue::None, p);
        batch.push_with_pool(DataValue::Audio(lfo_zero), p);
        let out = n.process_buffer(batch, FRAMES, p, &ctx);
        let v = out[0].as_audio().expect("audio out").as_raw().to_vec();
        out.return_to_pool(p);
        v
    };

    for blk in 0..8 {
        assert_eq!(run_block(&mut node, blk, &mut pool).len(), FRAMES);
    }
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(LOW_CUTOFF_HZ));
    let step_blk = run_block(&mut node, 8, &mut pool);
    assert!(
        node.cutoff_smoother.current > LOW_CUTOFF_HZ * 1.5
            && node.cutoff_smoother.current < HIGH_CUTOFF_HZ * 0.95,
        "cutoff_smoother must advance smoothly during audio-rate LFO modulation, got current={}",
        node.cutoff_smoother.current
    );
    let early_peak = step_blk[..8].iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
    assert!(
        early_peak > 0.15,
        "Base cutoff jumped unsmoothed on sample 0 under LFO modulation: early_peak={early_peak}"
    );
}
