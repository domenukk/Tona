//! Empirical Stress Test Suite for `LadderFilterNode` Continuity & Modulation Math (Milestone M1)
//!
//! Objectives:
//! 1. Sweep `fc_mod` continuously across [-3.0, 3.0] and verify sample-to-sample difference
//!    is smooth without jumps, drops, pops, NaNs, or Infs.
//! 2. Test audio-rate frequency and resonance modulation across all filter modes (LP, HP, BP, Notch).
//! 3. Test oversampling ON vs OFF continuity.
//! 4. Test SIMD8 vs Scalar parity under modulation.
//! 5. Test extreme boundary conditions and recovery.

use core::f32::consts::PI;

use tonband::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::ladder_filter::LadderFilterNode,
};

const SAMPLE_RATE: f32 = 44100.0;

fn generate_sine(freq: f32, sample_rate: f32, num_samples: usize) -> Vec<f32> {
    (0..num_samples)
        .map(|i| (i as f32 * 2.0 * PI * freq / sample_rate).sin())
        .collect()
}

fn process_node_with_cutoff_mod(
    node: &mut LadderFilterNode,
    signal: &[f32],
    cutoff_mod: &[f32],
    channels: usize,
    sample_rate: f32,
    block_size: usize,
) -> Vec<f32> {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(sample_rate, channels, 0);
    let mut output = Vec::with_capacity(signal.len() * channels);

    let num_blocks = signal.len().div_ceil(block_size);
    for b in 0..num_blocks {
        let start = b * block_size;
        let end = (start + block_size).min(signal.len());
        let count = end - start;

        let mut inputs = DataBatch::with_capacity_and_pool(2, &mut pool);

        // Input 0: Audio in
        let mut audio_in = pool.get_audio_buffer(count, channels);
        let raw_in = audio_in.as_raw_mut();
        for (i, &s) in signal[start..end].iter().enumerate() {
            for ch in 0..channels {
                raw_in[i * channels + ch] = s;
            }
        }
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

        // Input 1: Cutoff audio-rate modulation
        let mut mod_in = pool.get_audio_buffer(count, 1);
        let raw_mod = mod_in.as_raw_mut();
        for (i, &m) in cutoff_mod[start..end].iter().enumerate() {
            raw_mod[i] = m;
        }
        inputs.push_with_pool(DataValue::Audio(mod_in), &mut pool);

        let outputs = node.process_buffer(inputs, count, &mut pool, &context);
        let Some(audio_out) = outputs[0].as_audio() else {
            panic!("Expected audio output");
        };

        let raw_out = audio_out.as_raw();
        for i in 0..count {
            output.push(raw_out[i * channels]);
        }
    }

    output
}

fn process_node_with_cutoff_and_res_mod(
    node: &mut LadderFilterNode,
    signal: &[f32],
    cutoff_mod: &[f32],
    res_mod: &[f32],
    channels: usize,
    sample_rate: f32,
    block_size: usize,
) -> Vec<f32> {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(sample_rate, channels, 0);
    let mut output = Vec::with_capacity(signal.len() * channels);

    let num_blocks = signal.len().div_ceil(block_size);
    for b in 0..num_blocks {
        let start = b * block_size;
        let end = (start + block_size).min(signal.len());
        let count = end - start;

        let mut inputs = DataBatch::with_capacity_and_pool(3, &mut pool);

        // Input 0: Audio in
        let mut audio_in = pool.get_audio_buffer(count, channels);
        let raw_in = audio_in.as_raw_mut();
        for (i, &s) in signal[start..end].iter().enumerate() {
            for ch in 0..channels {
                raw_in[i * channels + ch] = s;
            }
        }
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

        // Input 1: Cutoff audio-rate modulation
        let mut mod_in = pool.get_audio_buffer(count, 1);
        let raw_mod = mod_in.as_raw_mut();
        for (i, &m) in cutoff_mod[start..end].iter().enumerate() {
            raw_mod[i] = m;
        }
        inputs.push_with_pool(DataValue::Audio(mod_in), &mut pool);

        // Input 2: Resonance audio-rate modulation
        let mut rmod_in = pool.get_audio_buffer(count, 1);
        let raw_rmod = rmod_in.as_raw_mut();
        for (i, &rm) in res_mod[start..end].iter().enumerate() {
            raw_rmod[i] = rm;
        }
        inputs.push_with_pool(DataValue::Audio(rmod_in), &mut pool);

        let outputs = node.process_buffer(inputs, count, &mut pool, &context);
        let Some(audio_out) = outputs[0].as_audio() else {
            panic!("Expected audio output");
        };

        let raw_out = audio_out.as_raw();
        for i in 0..count {
            output.push(raw_out[i * channels]);
        }
    }

    output
}

#[test]
fn test_ladder_filter_math_continuity_sweep_neg3_to_pos3() {
    let cutoff_bases = [50.0, 200.0, 1000.0, 4000.0, 10000.0];
    let num_steps = 60_000; // 10,000 steps per octave across 6 octaves [-3.0, 3.0]

    for &base_cutoff in &cutoff_bases {
        let mut prev_fc = 0.0f32;
        let mut max_delta = 0.0f32;

        for i in 0..num_steps {
            let fc_mod = -3.0 + (6.0 * i as f32 / num_steps as f32);
            let fc_scaled = base_cutoff * 2.0_f32.fast_powf(fc_mod);

            assert!(
                fc_scaled.is_finite(),
                "Cutoff math produced non-finite value at fc_mod={fc_mod}"
            );
            assert!(
                fc_scaled > 0.0,
                "Cutoff math must remain strictly positive at fc_mod={fc_mod}, got {fc_scaled}"
            );

            if i > 0 {
                let delta = (fc_scaled - prev_fc).abs();
                if delta > max_delta {
                    max_delta = delta;
                }
                // Check sample-to-sample difference is smooth without jumps
                // At base 10kHz, 2^3 = 8 -> 80kHz (max slope: 80000 * ln(2) * 6 / 60000 approx 5.5 Hz/step)
                let max_allowed_delta = (base_cutoff * 8.0 * 0.001).max(1.0);
                assert!(
                    delta < max_allowed_delta,
                    "Discontinuity detected in fc scaling! base={base_cutoff}, fc_mod={fc_mod}, delta={delta}, max_allowed={max_allowed_delta}"
                );
            }
            prev_fc = fc_scaled;
        }

        // Verify exact values at octave boundaries within 0.5% tolerance
        let octaves: &[(f32, f32)] = &[
            (-3.0, base_cutoff * 0.125),
            (-2.0, base_cutoff * 0.25),
            (-1.0, base_cutoff * 0.5),
            (0.0, base_cutoff * 1.0),
            (1.0, base_cutoff * 2.0),
            (2.0, base_cutoff * 4.0),
            (3.0, base_cutoff * 8.0),
        ];

        for &(mod_val, expected_fc) in octaves {
            let actual = base_cutoff * 2.0_f32.fast_powf(mod_val);
            let err = (actual - expected_fc).abs() / expected_fc;
            assert!(
                err < 0.005,
                "Octave mod={mod_val}: expected {expected_fc} Hz, got {actual} Hz (error={:.2}%)",
                err * 100.0
            );
        }
    }
}

#[test]
fn test_ladder_filter_empirical_continuity_sweep_all_modes() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_samples = 60_000;
    // DC signal to test filter DC transmission and baseline derivative continuity
    let dc_signal = vec![0.5f32; num_samples];
    // Sine signal at 440 Hz
    let sine_signal = generate_sine(440.0, SAMPLE_RATE, num_samples);

    // Continuous fc_mod ramp from -3.0 to +3.0
    let fc_mod: Vec<f32> = (0..num_samples)
        .map(|i| -3.0 + (6.0 * i as f32 / num_samples as f32))
        .collect();

    let filter_modes = [
        (0.0, "Lowpass"),
        (1.0, "Highpass"),
        (2.0, "Bandpass"),
        (3.0, "Notch"),
    ];

    let oversample_modes = [0.0, 1.0];

    for &os in &oversample_modes {
        for &(ftype, name) in &filter_modes {
            // Test with DC input
            {
                let mut node = LadderFilterNode::default();
                node.activate_impl(f64::from(SAMPLE_RATE), 256);
                node.set_parameter("cutoff", DataValue::Control(1000.0));
                node.set_parameter("res", DataValue::Control(0.5));
                node.set_parameter("filter_type", DataValue::Control(ftype));
                node.set_parameter("oversample", DataValue::Control(os));

                let out = process_node_with_cutoff_mod(
                    &mut node,
                    &dc_signal,
                    &fc_mod,
                    1,
                    SAMPLE_RATE,
                    256,
                );

                // Verify output is clean, finite, without NaN or Inf
                for (i, &s) in out.iter().enumerate() {
                    assert!(
                        s.is_finite(),
                        "[{name} OS={os}] Non-finite sample at {i}: {s}"
                    );
                }

                // Check sample-to-sample difference: smooth trajectory without pops
                let skip = 256; // Skip initial warmup transient
                let mut max_diff = 0.0f32;
                for i in (skip + 1)..out.len() {
                    let diff = (out[i] - out[i - 1]).abs();
                    if diff > max_diff {
                        max_diff = diff;
                    }
                    // For a smooth sweep over 60k samples, sample-to-sample diff should be tiny (< 0.05)
                    assert!(
                        diff < 0.05,
                        "[{name} OS={os}] Discontinuous pop detected at sample {i} (fc_mod={:.4}): diff={diff}, out[i]={}",
                        fc_mod[i],
                        out[i]
                    );
                }
            }

            // Test with Sine input
            {
                let mut node = LadderFilterNode::default();
                node.activate_impl(f64::from(SAMPLE_RATE), 256);
                node.set_parameter("cutoff", DataValue::Control(1000.0));
                node.set_parameter("res", DataValue::Control(2.0));
                node.set_parameter("filter_type", DataValue::Control(ftype));
                node.set_parameter("oversample", DataValue::Control(os));

                let out = process_node_with_cutoff_mod(
                    &mut node,
                    &sine_signal,
                    &fc_mod,
                    1,
                    SAMPLE_RATE,
                    256,
                );

                for (i, &s) in out.iter().enumerate() {
                    assert!(
                        s.is_finite(),
                        "[{name} OS={os} Sine] Non-finite sample at {i}: {s}"
                    );
                    assert!(
                        s.abs() < 20.0,
                        "[{name} OS={os} Sine] Amplitude explosion at sample {i}: {s}"
                    );
                }
            }
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_audio_rate_fm_modulation_sweeps() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_samples = 44100;
    let input_signal = generate_sine(440.0, SAMPLE_RATE, num_samples);

    // Audio-rate modulation frequencies: 5 Hz (LFO), 50 Hz, 220 Hz, 1000 Hz, 5000 Hz
    let mod_rates = [5.0, 50.0, 220.0, 1000.0, 5000.0];

    for &mod_rate in &mod_rates {
        // Full +-3.0 octave swing at audio rate
        let fc_mod: Vec<f32> = (0..num_samples)
            .map(|i| 3.0 * (2.0 * PI * mod_rate * i as f32 / SAMPLE_RATE).sin())
            .collect();

        for &ftype in &[0.0, 1.0, 2.0, 3.0] {
            let mut node = LadderFilterNode::default();
            node.activate_impl(f64::from(SAMPLE_RATE), 128);
            node.set_parameter("cutoff", DataValue::Control(1000.0));
            node.set_parameter("res", DataValue::Control(3.0));
            node.set_parameter("filter_type", DataValue::Control(ftype));
            node.set_parameter("oversample", DataValue::Control(1.0));

            let out = process_node_with_cutoff_mod(
                &mut node,
                &input_signal,
                &fc_mod,
                1,
                SAMPLE_RATE,
                128,
            );

            for (i, &s) in out.iter().enumerate() {
                assert!(
                    s.is_finite(),
                    "FM mod rate={mod_rate} Hz, ftype={ftype}: non-finite sample at {i}: {s}"
                );
                assert!(
                    s.abs() < 25.0,
                    "FM mod rate={mod_rate} Hz, ftype={ftype}: output exploded at sample {i}: {s}"
                );
            }
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_simd8_vs_scalar_continuous_modulation() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_samples = 4096;

    // 1. Small-signal test (linear regime where LUT tanh and rational saturator match closely)
    let small_signal: Vec<f32> = generate_sine(330.0, SAMPLE_RATE, num_samples)
        .into_iter()
        .map(|s| s * 0.05)
        .collect();

    let fc_mod: Vec<f32> = (0..num_samples)
        .map(|i| -3.0 + (6.0 * i as f32 / num_samples as f32))
        .collect();

    for &ftype in &[0.0, 1.0, 2.0, 3.0] {
        for &res in &[0.0, 0.5, 1.0] {
            let mut scalar_node = LadderFilterNode::default();
            scalar_node.activate_impl(f64::from(SAMPLE_RATE), 256);
            scalar_node.set_parameter("cutoff", DataValue::Control(1200.0));
            scalar_node.set_parameter("res", DataValue::Control(res));
            scalar_node.set_parameter("filter_type", DataValue::Control(ftype));
            scalar_node.set_parameter("oversample", DataValue::Control(0.0));

            let scalar_out = process_node_with_cutoff_mod(
                &mut scalar_node,
                &small_signal,
                &fc_mod,
                1,
                SAMPLE_RATE,
                256,
            );

            let mut simd_node = LadderFilterNode::default();
            simd_node.activate_impl(f64::from(SAMPLE_RATE), 256);
            simd_node.set_parameter("cutoff", DataValue::Control(1200.0));
            simd_node.set_parameter("res", DataValue::Control(res));
            simd_node.set_parameter("filter_type", DataValue::Control(ftype));
            simd_node.set_parameter("oversample", DataValue::Control(0.0));

            let simd_out = process_node_with_cutoff_mod(
                &mut simd_node,
                &small_signal,
                &fc_mod,
                8,
                SAMPLE_RATE,
                256,
            );

            for i in 0..scalar_out.len() {
                assert!(
                    scalar_out[i].is_finite(),
                    "Scalar non-finite at {i} (res={res}, ftype={ftype})"
                );
                assert!(
                    simd_out[i].is_finite(),
                    "SIMD non-finite at {i} (res={res}, ftype={ftype})"
                );

                let diff = (scalar_out[i] - simd_out[i]).abs();
                assert!(
                    diff < 0.005,
                    "Small-signal SIMD8 vs Scalar mismatch under modulation at sample {i} (res={res}, ftype={ftype}): scalar={}, simd={}, diff={diff}",
                    scalar_out[i],
                    simd_out[i]
                );
            }
        }
    }

    // 2. Large-signal test: verify SIMD8 output remains finite, smooth, and bounded under sweep
    let large_signal: Vec<f32> = generate_sine(330.0, SAMPLE_RATE, num_samples)
        .into_iter()
        .map(|s| s * 0.8)
        .collect();

    for &ftype in &[0.0, 1.0, 2.0, 3.0] {
        for &res in &[0.0, 2.0, 3.8] {
            let mut simd_node = LadderFilterNode::default();
            simd_node.activate_impl(f64::from(SAMPLE_RATE), 256);
            simd_node.set_parameter("cutoff", DataValue::Control(1200.0));
            simd_node.set_parameter("res", DataValue::Control(res));
            simd_node.set_parameter("filter_type", DataValue::Control(ftype));
            simd_node.set_parameter("oversample", DataValue::Control(0.0));

            let simd_out = process_node_with_cutoff_mod(
                &mut simd_node,
                &large_signal,
                &fc_mod,
                8,
                SAMPLE_RATE,
                256,
            );

            for (i, &s) in simd_out.iter().enumerate() {
                assert!(
                    s.is_finite(),
                    "SIMD large-signal non-finite at sample {i} (res={res}, ftype={ftype}): {s}"
                );
                assert!(
                    s.abs() < 20.0,
                    "SIMD large-signal exploded at sample {i} (res={res}, ftype={ftype}): {s}"
                );
            }
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_extreme_modulation_clamping() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_samples = 4096;
    let input_signal = generate_sine(440.0, SAMPLE_RATE, num_samples);

    // Extreme fc_mod values well beyond [-3.0, 3.0]
    let extreme_mods = [
        -100.0,
        -20.0,
        -5.0,
        5.0,
        20.0,
        100.0,
        f32::NAN,
        f32::INFINITY,
    ];

    for &mod_val in &extreme_mods {
        let fc_mod = vec![mod_val; num_samples];

        let mut node = LadderFilterNode::default();
        node.activate_impl(f64::from(SAMPLE_RATE), 256);
        node.set_parameter("cutoff", DataValue::Control(1000.0));
        node.set_parameter("res", DataValue::Control(2.0));

        let out =
            process_node_with_cutoff_mod(&mut node, &input_signal, &fc_mod, 1, SAMPLE_RATE, 256);

        for (i, &s) in out.iter().enumerate() {
            assert!(
                s.is_finite(),
                "Extreme mod_val={mod_val}: non-finite sample at {i}: {s}"
            );
            assert!(
                s.abs() < 10.0,
                "Extreme mod_val={mod_val}: exploded sample at {i}: {s}"
            );
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_ladder_filter_simultaneous_cutoff_and_resonance_modulation() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let num_samples = 20_000;
    let input_signal = generate_sine(500.0, SAMPLE_RATE, num_samples);

    // Simultaneous opposing sweeps
    let fc_mod: Vec<f32> = (0..num_samples)
        .map(|i| -3.0 + (6.0 * i as f32 / num_samples as f32))
        .collect();
    let res_mod: Vec<f32> = (0..num_samples)
        .map(|i| 3.0 - (6.0 * i as f32 / num_samples as f32))
        .collect();

    let mut node = LadderFilterNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), 256);
    node.set_parameter("cutoff", DataValue::Control(1000.0));
    node.set_parameter("res", DataValue::Control(2.0));
    node.set_parameter("drive", DataValue::Control(3.0));

    let out = process_node_with_cutoff_and_res_mod(
        &mut node,
        &input_signal,
        &fc_mod,
        &res_mod,
        1,
        SAMPLE_RATE,
        256,
    );

    for (i, &s) in out.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Simultaneous dual-mod non-finite sample at {i}: {s}"
        );
        assert!(
            s.abs() < 30.0,
            "Simultaneous dual-mod output exploded at sample {i}: {s}"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}
