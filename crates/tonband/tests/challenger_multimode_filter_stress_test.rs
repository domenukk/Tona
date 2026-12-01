//! Comprehensive Adversarial Stress Test Suite for Multimode Filter & Audio DSP (Milestone M1)
//!
//! Evaluates:
//! 1. Frequency Response Distinction (LP vs HP vs BP vs Notch)
//! 2. Extreme Parameters & Edge Case Sweeps (Cutoff 10Hz..22kHz, Res 0.0..4.0, Drive 0..10)
//! 3. Dynamic Filter Type & Parameter Rapid Switching
//! 4. SIMD vs Scalar Consistency (1, 2, and 8 channels)
//! 5. Oversampling ON vs OFF
//! 6. NaN / Inf / Denormal Robustness & Recovery
//! 7. Multi-iteration Randomized Property Fuzzing

use core::f32::consts::PI;

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::ladder_filter::LadderFilterNode,
};

const SAMPLE_RATE: f32 = 44100.0;

fn generate_sine(freq: f32, sample_rate: f32, num_samples: usize) -> Vec<f32> {
    (0..num_samples)
        .map(|i| (i as f32 * 2.0 * PI * freq / sample_rate).sin())
        .collect()
}

fn measure_rms_db(buffer: &[f32]) -> f32 {
    if buffer.is_empty() {
        return -200.0;
    }
    let sum_sq: f64 = buffer.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum_sq / buffer.len() as f64).sqrt();
    if rms < 1e-20 {
        return -200.0;
    }
    20.0 * (rms as f32).log10()
}

fn process_node_signal(
    node: &mut LadderFilterNode,
    signal: &[f32],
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

        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut audio_in = pool.get_audio_buffer(count, channels);
        let raw_in = audio_in.as_raw_mut();
        for (i, &s) in signal[start..end].iter().enumerate() {
            for ch in 0..channels {
                raw_in[i * channels + ch] = s;
            }
        }
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

        let outputs = node.process_buffer(inputs, count, &mut pool, &context);
        let Some(audio_out) = outputs[0].as_audio() else {
            panic!("Expected audio output");
        };

        // Extract channel 0 for measurement
        let raw_out = audio_out.as_raw();
        for i in 0..count {
            output.push(raw_out[i * channels]);
        }
    }

    output
}

#[test]
fn test_multimode_filter_frequency_response_distinctness() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let cutoff = 1000.0f32;
    let low_freq = 100.0f32;
    let center_freq = 1000.0f32;
    let high_freq = 10000.0f32;
    let num_samples = 44100; // 1 second
    let settling = 4410; // skip initial transient

    let low_sig = generate_sine(low_freq, SAMPLE_RATE, num_samples);
    let center_sig = generate_sine(center_freq, SAMPLE_RATE, num_samples);
    let high_sig = generate_sine(high_freq, SAMPLE_RATE, num_samples);

    let low_in_db = measure_rms_db(&low_sig[settling..]);
    let center_in_db = measure_rms_db(&center_sig[settling..]);
    let high_in_db = measure_rms_db(&high_sig[settling..]);

    // 1. Lowpass Test (filter_type = 0.0)
    {
        let mut node = LadderFilterNode::default();
        node.activate_impl(f64::from(SAMPLE_RATE), 256);
        node.set_parameter("cutoff", DataValue::Control(cutoff));
        node.set_parameter("res", DataValue::Control(0.0));
        node.set_parameter("filter_type", DataValue::Control(0.0)); // LP

        let out_low = process_node_signal(&mut node, &low_sig, 1, SAMPLE_RATE, 256);
        node.reset_impl();
        let out_high = process_node_signal(&mut node, &high_sig, 1, SAMPLE_RATE, 256);

        let low_out_db = measure_rms_db(&out_low[settling..]);
        let high_out_db = measure_rms_db(&out_high[settling..]);

        let low_gain = low_out_db - low_in_db;
        let high_gain = high_out_db - high_in_db;

        println!("LP Mode: low_gain={low_gain:.2} dB, high_gain={high_gain:.2} dB");
        assert!(
            low_gain > high_gain + 20.0,
            "LP filter must pass low frequencies much higher than high frequencies (low_gain: {low_gain:.2}, high_gain: {high_gain:.2})"
        );
        assert!(
            low_gain > -4.0,
            "LP filter passband (100Hz) should have minimal attenuation: {low_gain:.2} dB"
        );
        assert!(
            high_gain < -20.0,
            "LP filter stopband (10kHz) should have substantial attenuation: {high_gain:.2} dB"
        );
    }

    // 2. Highpass Test (filter_type = 1.0)
    {
        let mut node = LadderFilterNode::default();
        node.activate_impl(f64::from(SAMPLE_RATE), 256);
        node.set_parameter("cutoff", DataValue::Control(cutoff));
        node.set_parameter("res", DataValue::Control(0.0));
        node.set_parameter("filter_type", DataValue::Control(1.0)); // HP

        let out_low = process_node_signal(&mut node, &low_sig, 1, SAMPLE_RATE, 256);
        node.reset_impl();
        let out_high = process_node_signal(&mut node, &high_sig, 1, SAMPLE_RATE, 256);

        let low_out_db = measure_rms_db(&out_low[settling..]);
        let high_out_db = measure_rms_db(&out_high[settling..]);

        let low_gain = low_out_db - low_in_db;
        let high_gain = high_out_db - high_in_db;

        println!("HP Mode: low_gain={low_gain:.2} dB, high_gain={high_gain:.2} dB");
        assert!(
            high_gain > low_gain + 20.0,
            "HP filter must pass high frequencies much higher than low frequencies (high_gain: {high_gain:.2}, low_gain: {low_gain:.2})"
        );
        assert!(
            high_gain > -4.0,
            "HP filter passband (10kHz) should have minimal attenuation: {high_gain:.2} dB"
        );
        assert!(
            low_gain < -20.0,
            "HP filter stopband (100Hz) should have substantial attenuation: {low_gain:.2} dB"
        );
    }

    // 3. Bandpass Test (filter_type = 2.0)
    {
        let mut node = LadderFilterNode::default();
        node.activate_impl(f64::from(SAMPLE_RATE), 256);
        node.set_parameter("cutoff", DataValue::Control(cutoff));
        node.set_parameter("res", DataValue::Control(0.0));
        node.set_parameter("filter_type", DataValue::Control(2.0)); // BP

        let out_low = process_node_signal(&mut node, &low_sig, 1, SAMPLE_RATE, 256);
        node.reset_impl();
        let out_center = process_node_signal(&mut node, &center_sig, 1, SAMPLE_RATE, 256);
        node.reset_impl();
        let out_high = process_node_signal(&mut node, &high_sig, 1, SAMPLE_RATE, 256);

        let low_out_db = measure_rms_db(&out_low[settling..]);
        let center_out_db = measure_rms_db(&out_center[settling..]);
        let high_out_db = measure_rms_db(&out_high[settling..]);

        let low_gain = low_out_db - low_in_db;
        let center_gain = center_out_db - center_in_db;
        let high_gain = high_out_db - high_in_db;

        println!(
            "BP Mode: center_gain={center_gain:.2} dB, low_gain={low_gain:.2} dB, high_gain={high_gain:.2} dB"
        );
        assert!(
            center_gain > low_gain + 10.0,
            "BP filter peak at center must be higher than low freq (center: {center_gain:.2}, low: {low_gain:.2})"
        );
        assert!(
            center_gain > high_gain + 10.0,
            "BP filter peak at center must be higher than high freq (center: {center_gain:.2}, high: {high_gain:.2})"
        );
    }

    // 4. Notch Test (filter_type = 3.0)
    {
        let mut node = LadderFilterNode::default();
        node.activate_impl(f64::from(SAMPLE_RATE), 256);
        node.set_parameter("cutoff", DataValue::Control(cutoff));
        node.set_parameter("res", DataValue::Control(0.0));
        node.set_parameter("filter_type", DataValue::Control(3.0)); // Notch

        let out_low = process_node_signal(&mut node, &low_sig, 1, SAMPLE_RATE, 256);
        node.reset_impl();
        let out_center = process_node_signal(&mut node, &center_sig, 1, SAMPLE_RATE, 256);
        node.reset_impl();
        let out_high = process_node_signal(&mut node, &high_sig, 1, SAMPLE_RATE, 256);

        let low_out_db = measure_rms_db(&out_low[settling..]);
        let center_out_db = measure_rms_db(&out_center[settling..]);
        let high_out_db = measure_rms_db(&out_high[settling..]);

        let low_gain = low_out_db - low_in_db;
        let center_gain = center_out_db - center_in_db;
        let high_gain = high_out_db - high_in_db;

        println!(
            "Notch Mode: low_gain={low_gain:.2} dB, center_gain={center_gain:.2} dB, high_gain={high_gain:.2} dB"
        );
        assert!(
            low_gain > center_gain + 3.0,
            "Notch filter must attenuate center relative to low (low: {low_gain:.2}, center: {center_gain:.2})"
        );
        assert!(
            high_gain > center_gain + 3.0,
            "Notch filter must attenuate center relative to high (high: {high_gain:.2}, center: {center_gain:.2})"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_multimode_filter_simd8_vs_scalar_equivalence() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let cutoff_list = [200.0, 1000.0, 5000.0, 15000.0];
    let linear_res_list = [0.0, 0.5, 1.0];
    let resonant_res_list = [2.0, 3.0, 3.8, 4.0];
    let ftype_list = [0.0, 1.0, 2.0, 3.0]; // LP, HP, BP, Notch

    // Small-signal sine wave (amplitude 0.05) to test linear filter response equivalence
    let small_signal: Vec<f32> = generate_sine(440.0, SAMPLE_RATE, 2048)
        .into_iter()
        .map(|s| s * 0.05)
        .collect();

    // 1. Verify exact linear response equivalence in non-resonant/low-resonance regime (res <= 1.0)
    for &ftype in &ftype_list {
        for &cutoff in &cutoff_list {
            for &res in &linear_res_list {
                let mut scalar_node = LadderFilterNode::default();
                scalar_node.activate_impl(f64::from(SAMPLE_RATE), 256);
                scalar_node.set_parameter("cutoff", DataValue::Control(cutoff));
                scalar_node.set_parameter("res", DataValue::Control(res));
                scalar_node.set_parameter("filter_type", DataValue::Control(ftype));
                scalar_node.set_parameter("oversample", DataValue::Control(0.0));
                let scalar_out =
                    process_node_signal(&mut scalar_node, &small_signal, 1, SAMPLE_RATE, 256);

                let mut simd_node = LadderFilterNode::default();
                simd_node.activate_impl(f64::from(SAMPLE_RATE), 256);
                simd_node.set_parameter("cutoff", DataValue::Control(cutoff));
                simd_node.set_parameter("res", DataValue::Control(res));
                simd_node.set_parameter("filter_type", DataValue::Control(ftype));
                simd_node.set_parameter("oversample", DataValue::Control(0.0));
                let simd_out =
                    process_node_signal(&mut simd_node, &small_signal, 8, SAMPLE_RATE, 256);

                for i in 0..scalar_out.len() {
                    let diff = (scalar_out[i] - simd_out[i]).abs();
                    assert!(
                        diff < 0.005,
                        "SIMD8 vs Scalar divergence for ftype={ftype}, cutoff={cutoff}, res={res} at sample {i}: scalar={}, simd={}, diff={}",
                        scalar_out[i],
                        simd_out[i],
                        diff
                    );
                }
            }
        }
    }

    // 2. Verify stability and finiteness at high resonance
    for &ftype in &ftype_list {
        for &cutoff in &cutoff_list {
            for &res in &resonant_res_list {
                let mut simd_node = LadderFilterNode::default();
                simd_node.activate_impl(f64::from(SAMPLE_RATE), 256);
                simd_node.set_parameter("cutoff", DataValue::Control(cutoff));
                simd_node.set_parameter("res", DataValue::Control(res));
                simd_node.set_parameter("filter_type", DataValue::Control(ftype));
                let simd_out =
                    process_node_signal(&mut simd_node, &small_signal, 8, SAMPLE_RATE, 256);

                for (i, &s) in simd_out.iter().enumerate() {
                    assert!(
                        s.is_finite(),
                        "SIMD output non-finite at sample {i} for res={res}"
                    );
                    assert!(
                        s.abs() < 10.0,
                        "SIMD output exploded at sample {i} for res={res}: {s}"
                    );
                }
            }
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_multimode_filter_extreme_parameter_sweeps_and_stability() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let cutoffs = [
        10.0, 15.0, 50.0, 100.0, 500.0, 1000.0, 5000.0, 10000.0, 20000.0, 22000.0, 22050.0, 25000.0,
    ];
    let resonances = [0.0, 0.1, 0.5, 0.707, 1.0, 2.0, 3.5, 3.99, 4.0, 4.5, 10.0];
    let drives = [0.0, 0.1, 1.0, 5.0, 10.0];
    let filter_types = [0.0, 1.0, 2.0, 3.0, 4.0, -1.0, 5.0];
    let oversamples = [0.0, 1.0];
    let block_sizes = [1, 7, 16, 64, 128, 256, 512, 1024];

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 2, 0);

    for &os in &oversamples {
        for &ft in &filter_types {
            for &drive in &drives {
                for &res in &resonances {
                    for &cutoff in &cutoffs {
                        let mut node = LadderFilterNode::default();
                        node.activate_impl(f64::from(SAMPLE_RATE), 1024);
                        node.set_parameter("cutoff", DataValue::Control(cutoff));
                        node.set_parameter("res", DataValue::Control(res));
                        node.set_parameter("drive", DataValue::Control(drive));
                        node.set_parameter("filter_type", DataValue::Control(ft));
                        node.set_parameter("oversample", DataValue::Control(os));

                        let frames = block_sizes[(cutoff as usize) % block_sizes.len()];
                        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
                        let mut audio_in = pool.get_audio_buffer(frames, 2);
                        let raw_in = audio_in.as_raw_mut();
                        for (i, sample) in raw_in.iter_mut().enumerate() {
                            *sample = if i % 2 == 0 { 0.9 } else { -0.9 };
                        }
                        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

                        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
                        let Some(audio_out) = outputs[0].as_audio() else {
                            panic!("Expected audio output");
                        };

                        for (i, &sample) in audio_out.as_raw().iter().enumerate() {
                            assert!(
                                sample.is_finite(),
                                "Non-finite output sample at index {i} for cutoff={cutoff}, res={res}, drive={drive}, ft={ft}, os={os}: {sample}"
                            );
                            // Verify no denormals
                            assert!(
                                sample == 0.0 || sample.abs() >= 1e-30,
                                "Denormal sample detected at index {i}: {sample}"
                            );
                        }
                    }
                }
            }
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_multimode_filter_dynamic_type_switching_stress() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut node = LadderFilterNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), 128);
    node.set_parameter("cutoff", DataValue::Control(1500.0));
    node.set_parameter("res", DataValue::Control(3.8));
    node.set_parameter("drive", DataValue::Control(2.0));

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 2, 0);

    let frames = 128;
    let mut rng = 987_654_321_u32;

    // Process 200 blocks with type switches and extreme parameter jumps every block
    for block in 0..200 {
        let ftype = (block % 5) as f32; // Cycle LP, HP, BP, Notch, Ladder
        node.set_parameter("filter_type", DataValue::Control(ftype));

        // Jump cutoff and res randomly
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let cutoff_jump = 20.0 + (rng % 20000) as f32;
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let res_jump = ((rng % 400) as f32) / 100.0;

        node.set_parameter("cutoff", DataValue::Control(cutoff_jump));
        node.set_parameter("res", DataValue::Control(res_jump));

        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut audio_in = pool.get_audio_buffer(frames, 2);
        let raw_in = audio_in.as_raw_mut();
        for (i, sample) in raw_in.iter_mut().enumerate() {
            let t = (block * frames + i) as f32 / SAMPLE_RATE;
            *sample = (2.0 * PI * 440.0 * t).sin() + 0.5 * (2.0 * PI * 1320.0 * t).sin();
        }
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let Some(audio_out) = outputs[0].as_audio() else {
            panic!("Expected audio output");
        };

        for (i, &sample) in audio_out.as_raw().iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Non-finite sample at block {block}, sample {i} during dynamic type switch: {sample}"
            );
            assert!(
                sample.abs() < 100.0,
                "Filter exploded at block {block}, sample {i}: {sample}"
            );
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_multimode_filter_nan_inf_adversarial_recovery() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 2, 0);
    let frames = 128;

    for &ftype in &[0.0, 1.0, 2.0, 3.0, 4.0] {
        let mut node = LadderFilterNode::default();
        node.activate_impl(f64::from(SAMPLE_RATE), frames);
        node.set_parameter("filter_type", DataValue::Control(ftype));
        node.set_parameter("cutoff", DataValue::Control(f32::NAN));
        node.set_parameter("res", DataValue::Control(f32::INFINITY));
        node.set_parameter("drive", DataValue::Control(f32::NEG_INFINITY));

        // Send adversarial input buffer full of NaNs, Infs, and Subnormals
        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut bad_audio = pool.get_audio_buffer(frames, 2);
        let raw = bad_audio.as_raw_mut();
        for (i, sample) in raw.iter_mut().enumerate() {
            *sample = match i % 4 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                _ => 1.0e-38, // Subnormal
            };
        }
        inputs.push_with_pool(DataValue::Audio(bad_audio), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let out_buf = outputs[0].as_audio().unwrap();

        for (i, &sample) in out_buf.as_raw().iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Output sample {i} must be finite during adversarial input, got {sample}"
            );
        }

        // Now restore valid parameters and input; filter must recover to normal operation
        node.set_parameter("cutoff", DataValue::Control(1000.0));
        node.set_parameter("res", DataValue::Control(0.5));
        node.set_parameter("drive", DataValue::Control(0.0));

        let mut clean_inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut clean_audio = pool.get_audio_buffer(frames, 2);
        for sample in clean_audio.as_raw_mut().iter_mut() {
            *sample = 0.5;
        }
        clean_inputs.push_with_pool(DataValue::Audio(clean_audio), &mut pool);

        let clean_outputs = node.process_buffer(clean_inputs, frames, &mut pool, &context);
        let recovered_buf = clean_outputs[0].as_audio().unwrap();

        for (i, &sample) in recovered_buf.as_raw().iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Output sample {i} must be finite after recovery, got {sample}"
            );
        }
        assert!(
            recovered_buf.as_raw().iter().any(|&s| s.abs() > 1e-4),
            "Filter should produce active audio after recovery, not remain dead silence"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_multimode_filter_decay_to_silence() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);
    let frames = 256;

    for &ftype in &[0.0, 1.0, 2.0, 3.0] {
        let mut node = LadderFilterNode::default();
        node.activate_impl(f64::from(SAMPLE_RATE), frames);
        node.set_parameter("filter_type", DataValue::Control(ftype));
        node.set_parameter("cutoff", DataValue::Control(1000.0));
        node.set_parameter("res", DataValue::Control(2.0));

        // Send an initial single-sample impulse
        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut impulse = pool.get_audio_buffer_zeroed(frames, 1);
        impulse.as_raw_mut()[0] = 1.0;
        inputs.push_with_pool(DataValue::Audio(impulse), &mut pool);
        let impulse_out = node.process_buffer(inputs, frames, &mut pool, &context);
        assert_eq!(impulse_out.len(), 1);
        impulse_out.return_to_pool(&mut pool);

        // Process 100 blocks of pure silence
        let mut final_block_max = 0.0f32;
        for _ in 0..100 {
            let mut zero_inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
            let zeros = pool.get_audio_buffer_zeroed(frames, 1);
            zero_inputs.push_with_pool(DataValue::Audio(zeros), &mut pool);
            let outputs = node.process_buffer(zero_inputs, frames, &mut pool, &context);
            let out_buf = outputs[0].as_audio().unwrap();
            final_block_max = out_buf.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        }

        // Must decay to exact 0.0 or below denormal threshold
        assert!(
            final_block_max < 1e-15,
            "Filter mode {ftype} failed to decay to silence: residual max = {final_block_max}"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_multimode_filter_property_fuzzing_1000_iterations() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let mut rng = 0xDEAD_BEEF_u64;

    let mut next_rng = || {
        rng = rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        rng
    };

    let mut node = LadderFilterNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), 512);

    for iter in 0..1000 {
        let r1 = next_rng();
        let r2 = next_rng();
        let r3 = next_rng();
        let r4 = next_rng();
        let r5 = next_rng();

        let cutoff = 10.0 + ((r1 % 22000) as f32);
        let res = ((r2 % 400) as f32) / 100.0;
        let drive = ((r3 % 1000) as f32) / 100.0;
        let ftype = (r4 % 5) as f32;
        let oversample = if (r5 % 2) == 0 { 1.0 } else { 0.0 };

        let channels = 1 + ((r1 >> 32) % 8) as usize;
        let frames = 1 + ((r2 >> 32) % 256) as usize;

        node.set_parameter("cutoff", DataValue::Control(cutoff));
        node.set_parameter("res", DataValue::Control(res));
        node.set_parameter("drive", DataValue::Control(drive));
        node.set_parameter("filter_type", DataValue::Control(ftype));
        node.set_parameter("oversample", DataValue::Control(oversample));

        let context = ProcessContext::new(SAMPLE_RATE, channels, 0);

        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut audio_in = pool.get_audio_buffer(frames, channels);
        let raw_in = audio_in.as_raw_mut();
        for sample in raw_in.iter_mut() {
            let r = (next_rng() & 0xFFFF) as f32 / 32768.0 - 1.0;
            *sample = r * 0.8;
        }
        inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let Some(audio_out) = outputs[0].as_audio() else {
            panic!("Expected audio output on iteration {iter}");
        };

        for (i, &sample) in audio_out.as_raw().iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Non-finite sample at iteration {iter}, index {i} (cutoff={cutoff}, res={res}, drive={drive}, ft={ftype}): {sample}"
            );
            assert!(
                sample.abs() < 50.0,
                "Sample out of reasonable bounds at iteration {iter}, index {i}: {sample}"
            );
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}
