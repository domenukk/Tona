use core::f32::consts::PI;

use super::*;
use crate::{
    buffer_pool::AudioBufferPool,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    resample::OversampleMode,
};

/// Computes the DFT magnitude in dB at `target_freq_hz` over `signal` using a Hann window.
fn goertzel_mag_db(signal: &[f32], target_freq_hz: f32, sample_rate: f32) -> f32 {
    let n = signal.len();
    if n == 0 {
        return -160.0;
    }
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    let omega = 2.0 * core::f64::consts::PI * (target_freq_hz as f64) / (sample_rate as f64);
    for (i, &x) in signal.iter().enumerate() {
        let w = 0.5
            * (1.0 - libm::cos(2.0 * core::f64::consts::PI * (i as f64) / ((n - 1).max(1) as f64)));
        let phi = omega * (i as f64);
        re += (x as f64) * w * libm::cos(phi);
        im -= (x as f64) * w * libm::sin(phi);
    }
    let mag = libm::sqrt(re * re + im * im) * (4.0 / (n as f64));
    20.0 * libm::log10(mag.max(1e-12)) as f32
}

#[test]
fn test_zdf_filter_stability_high_resonance() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);

    for f_type in [
        ZdfFilterType::SvfLowpass,
        ZdfFilterType::SvfHighpass,
        ZdfFilterType::SvfBandpass,
        ZdfFilterType::SvfNotch,
        ZdfFilterType::SvfMorph,
        ZdfFilterType::Ladder12dB,
        ZdfFilterType::Ladder24dB,
        ZdfFilterType::DiodeLadder,
        ZdfFilterType::Korg35,
        ZdfFilterType::Korg35Hp,
    ] {
        let mut node = ZdfFilterNode::new(f_type);
        node.set_parameter(PARAM_CUTOFF, DataValue::Control(18_000.0));
        node.set_parameter(PARAM_RESONANCE, DataValue::Control(1.0));
        node.set_parameter(PARAM_DRIVE, DataValue::Control(24.0));
        node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(2.0));

        let mut buf = pool.get_audio_buffer(512, 2);
        for (i, s) in buf.as_raw_mut().iter_mut().enumerate() {
            *s = if i % 2 == 0 { 1.0 } else { -1.0 };
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(buf));
        let mut out = node.process_buffer(inputs, 512, &mut pool, &ctx);
        let out_buf = out.take_audio(0, &mut pool).expect("expected audio output");
        for &s in out_buf.as_raw() {
            assert!(
                s.is_finite() && s.abs() <= 10.0,
                "Unstable sample {s} for topology {f_type:?}"
            );
        }
        pool.return_audio_buffer(out_buf);
    }
}

#[test]
fn test_zdf_filter_oversampling_factors() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);

    for factor in [1usize, 2, 4, 8] {
        let mut node = ZdfFilterNode::new(ZdfFilterType::Ladder4P);
        node.set_parameter(PARAM_CUTOFF, DataValue::Control(2500.0));
        node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.85));
        node.set_parameter(PARAM_DRIVE, DataValue::Control(12.0));
        node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(factor as f32));

        let mut buf = pool.get_audio_buffer(256, 2);
        for f in 0..256 {
            let v = libm::sinf(2.0 * PI * 440.0 * (f as f32) / 48_000.0);
            assert!(buf.set(f, 0, v).is_ok());
            assert!(buf.set(f, 1, v).is_ok());
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(buf));
        let mut out = node.process_buffer(inputs, 256, &mut pool, &ctx);
        let out_buf = out.take_audio(0, &mut pool).expect("expected audio output");
        let energy: f32 = out_buf.as_raw().iter().map(|x| x * x).sum();
        assert!(
            energy > 0.01 && energy.is_finite(),
            "Invalid energy {energy} for oversample factor {factor}x"
        );
        pool.return_audio_buffer(out_buf);
    }
}

#[test]
fn test_zdf_topologies_have_distinct_harmonic_spectra() {
    let sample_rate = 48_000.0f32;
    let frames = 4096usize;
    let f0 = 220.0f32;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sample_rate, 1, 0);

    let topologies = [
        ZdfFilterType::Ladder4P,
        ZdfFilterType::Korg35,
        ZdfFilterType::DiodeLadder,
    ];
    let mut spectra = [[0.0f32; 16]; 3];

    for (t_idx, &topo) in topologies.iter().enumerate() {
        let mut node = ZdfFilterNode::new(topo);
        node.set_parameter(PARAM_CUTOFF, DataValue::Control(1200.0));
        node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.82));
        node.set_parameter(PARAM_DRIVE, DataValue::Control(6.0));
        node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(4.0));

        let mut buf = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let phase = ((i as f32) * f0 / sample_rate).fract();
            let saw = (2.0 * phase - 1.0) * 0.5; // -6 dBFS sawtooth
            assert!(buf.set(i, 0, saw).is_ok());
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(buf));
        let mut out = node.process_buffer(inputs, frames, &mut pool, &ctx);
        let out_buf = out.take_audio(0, &mut pool).expect("expected audio output");
        let steady = &out_buf.as_raw()[1024..];

        for (h, slot) in spectra[t_idx].iter_mut().enumerate() {
            let harm_hz = f0 * ((h + 1) as f32);
            *slot = goertzel_mag_db(steady, harm_hz, sample_rate);
        }
        pool.return_audio_buffer(out_buf);
    }

    // Verify all 3 pairwise L2 spectral distances across the first 16 harmonics exceed 6.0 dB
    for (i, j, label) in [
        (0, 1, "Ladder4P vs Korg35"),
        (0, 2, "Ladder4P vs DiodeLadder"),
        (1, 2, "Korg35 vs DiodeLadder"),
    ] {
        let l2_dist_db: f32 = libm::sqrtf(
            spectra[i]
                .iter()
                .zip(spectra[j].iter())
                .map(|(a, b)| {
                    let d = a - b;
                    d * d
                })
                .sum::<f32>(),
        );
        assert!(
            l2_dist_db > 6.0,
            "Pairwise L2 spectral distance for {label} was {l2_dist_db:.2} dB (expected > 6.0 dB)"
        );
    }
}

#[test]
fn test_oversampled_filter_parallel_phase_null_with_pdc() {
    let sample_rate = 48_000.0f32;
    let frames = 2048usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sample_rate, 1, 0);

    let mut node = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(20_000.0));
    node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.0));
    node.set_parameter(PARAM_DRIVE, DataValue::Control(0.0));
    node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(4.0));
    node.set_oversample_mode(OversampleMode::LinearPhaseFir);

    let pdc_latency = node.get_latency() as usize;
    assert_eq!(
        pdc_latency, 12,
        "4x LinearPhaseFir must report 12-sample PDC latency"
    );
    assert_eq!(node.latency_samples(), 12);

    let mut dry_signal = vec![0.0f32; frames];
    let mut buf = pool.get_audio_buffer(frames, 1);
    for (i, dry_slot) in dry_signal.iter_mut().enumerate() {
        let s = libm::sinf(2.0 * PI * 100.0 * (i as f32) / sample_rate);
        *dry_slot = s;
        assert!(buf.set(i, 0, s).is_ok());
    }

    let mut inputs = DataBatch::default();
    inputs.push(DataValue::Audio(buf));
    let mut out = node.process_buffer(inputs, frames, &mut pool, &ctx);
    let out_buf = out.take_audio(0, &mut pool).expect("expected audio output");
    let wet = out_buf.as_raw();

    // Compare steady-state wet[i] with dry_signal[i - pdc_latency]
    let warmup = 256usize;
    let mut sum_sq_err = 0.0f64;
    let count = frames - warmup;
    for i in warmup..frames {
        let diff = (wet[i] - dry_signal[i - pdc_latency]) as f64;
        sum_sq_err += diff * diff;
    }
    let rms_null_db = 10.0 * libm::log10((sum_sq_err / (count as f64)).max(1e-20));
    assert!(
        rms_null_db < -80.0,
        "Parallel phase null with PDC was {rms_null_db:.2} dBFS (expected < -80.0 dBFS)"
    );
    pool.return_audio_buffer(out_buf);
}

#[test]
fn test_zdf_filter_zero_heap_allocations_all_oversample_factors() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);

    for &frames in &[64usize, 256, 512, 1024] {
        for factor in [1usize, 2, 4, 8] {
            crate::buffer_pool::set_allow_pool_expansion(true);
            let mut node = ZdfFilterNode::new(ZdfFilterType::DiodeLadder);
            node.set_parameter(PARAM_CUTOFF, DataValue::Control(1800.0));
            node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.75));
            node.set_parameter(PARAM_DRIVE, DataValue::Control(6.0));
            node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(factor as f32));

            // Pre-allocate batch and warm up 1 call
            let mut batch = DataBatch::with_capacity_and_pool(4, &mut pool);
            let warmup_buf = pool.get_audio_buffer(frames, 2);
            batch.push(DataValue::Audio(warmup_buf));
            batch = node.process_buffer(batch, frames, &mut pool, &ctx);
            let warm_out = batch.take_audio(0, &mut pool).expect("warmup out");
            pool.return_audio_buffer(warm_out);

            let states_ptr_before = node.states.as_ptr();
            let states_cap_before = node.states.capacity();
            let batch_cap_before = batch.0.capacity();

            crate::buffer_pool::set_allow_pool_expansion(false);
            for iter in 0..25 {
                let mut in_buf = pool.get_audio_buffer(frames, 2);
                let raw_ptr_before = in_buf.as_raw().as_ptr();
                for i in 0..frames {
                    let s = libm::sinf(2.0 * PI * 220.0 * ((iter * frames + i) as f32) / 48_000.0);
                    assert!(in_buf.set(i, 0, s).is_ok());
                    assert!(in_buf.set(i, 1, s).is_ok());
                }
                batch.truncate(0);
                batch.push(DataValue::Audio(in_buf));

                batch = node.process_buffer(batch, frames, &mut pool, &ctx);
                let out_buf = batch
                    .take_audio(0, &mut pool)
                    .expect("expected audio output");

                // Verify zero reallocation of AudioBuffer, node state vector, and DataBatch
                assert_eq!(out_buf.as_raw().as_ptr(), raw_ptr_before);
                assert_eq!(node.states.as_ptr(), states_ptr_before);
                assert_eq!(node.states.capacity(), states_cap_before);
                assert_eq!(batch.0.capacity(), batch_cap_before);

                pool.return_audio_buffer(out_buf);
            }
            crate::buffer_pool::set_allow_pool_expansion(true);
        }
    }
}

#[test]
fn test_zdf_filter_parameter_step_zipper_free() {
    let sample_rate = 48_000.0f32;
    let frames = 256usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sample_rate, 1, 0);

    let mut node = ZdfFilterNode::new(ZdfFilterType::Ladder4P);
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(200.0));
    node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.7));

    let mut all_samples = Vec::with_capacity(frames * 2);

    // Block 1 at 200 Hz
    let mut buf1 = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        let s = 0.5 * libm::sinf(2.0 * PI * 200.0 * (i as f32) / sample_rate);
        assert!(buf1.set(i, 0, s).is_ok());
    }
    let mut batch1 = DataBatch::default();
    batch1.push(DataValue::Audio(buf1));
    let mut out1 = node.process_buffer(batch1, frames, &mut pool, &ctx);
    let out_buf1 = out1.take_audio(0, &mut pool).expect("out1");
    all_samples.extend_from_slice(out_buf1.as_raw());
    pool.return_audio_buffer(out_buf1);

    // Abrupt parameter step from 200 Hz to 10,000 Hz at block boundary
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(10_000.0));

    let mut buf2 = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        let t = (frames + i) as f32;
        let s = 0.5 * libm::sinf(2.0 * PI * 200.0 * t / sample_rate);
        assert!(buf2.set(i, 0, s).is_ok());
    }
    let mut batch2 = DataBatch::default();
    batch2.push(DataValue::Audio(buf2));
    let mut out2 = node.process_buffer(batch2, frames, &mut pool, &ctx);
    let out_buf2 = out2.take_audio(0, &mut pool).expect("out2");
    all_samples.extend_from_slice(out_buf2.as_raw());
    pool.return_audio_buffer(out_buf2);

    // Check second derivative across the block boundary (around sample 256)
    let mut max_second_diff = 0.0f32;
    for i in 250..270 {
        let d2 = (all_samples[i + 1] - 2.0 * all_samples[i] + all_samples[i - 1]).abs();
        if d2 > max_second_diff {
            max_second_diff = d2;
        }
    }
    assert!(
        max_second_diff < 0.05,
        "Detected zipper click across cutoff step: max |d^2 y| = {max_second_diff}"
    );
}

#[test]
fn test_zdf_filter_audio_rate_fm_sidebands() {
    let sample_rate = 48_000.0f32;
    let frames = 4096usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sample_rate, 1, 0);

    let mut node = ZdfFilterNode::new(ZdfFilterType::Ladder4P);
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(800.0));
    node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.85));
    node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(2.0));

    let mut carrier_buf = pool.get_audio_buffer(frames, 1);
    let mut fm_mod_buf = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        let t = (i as f32) / sample_rate;
        // 440 Hz carrier sine wave
        assert!(
            carrier_buf
                .set(i, 0, 0.5 * libm::sinf(2.0 * PI * 440.0 * t))
                .is_ok()
        );
        // 110 Hz audio-rate FM modulator (+/- 1.5 octaves)
        assert!(
            fm_mod_buf
                .set(i, 0, 1.5 * libm::sinf(2.0 * PI * 110.0 * t))
                .is_ok()
        );
    }

    let mut inputs = DataBatch::default();
    inputs.push(DataValue::Audio(carrier_buf));
    inputs.push(DataValue::Audio(fm_mod_buf));

    let mut out = node.process_buffer(inputs, frames, &mut pool, &ctx);
    let out_buf = out.take_audio(0, &mut pool).expect("expected audio output");
    let steady = &out_buf.as_raw()[1024..];

    // Upper and lower first-order FM sidebands at 440 - 110 = 330 Hz and 440 + 110 = 550 Hz
    let sb_lower_db = goertzel_mag_db(steady, 330.0, sample_rate);
    let sb_upper_db = goertzel_mag_db(steady, 550.0, sample_rate);
    assert!(
        sb_lower_db > -45.0 && sb_upper_db > -45.0,
        "Expected strong audio-rate FM sidebands at 330 Hz ({sb_lower_db:.1} dB) and 550 Hz ({sb_upper_db:.1} dB)"
    );
    pool.return_audio_buffer(out_buf);
}

#[test]
fn test_zdf_filter_mode_and_res_parameter_roundtrip() {
    let mut node = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    node.set_parameter("res", DataValue::Control(0.48));
    assert_eq!(node.get_parameter("res"), Some(DataValue::Control(0.48)));

    for (id, expected_type) in [
        (0.0, ZdfFilterType::SvfLowpass),
        (1.0, ZdfFilterType::SvfHighpass),
        (5.0, ZdfFilterType::Ladder24dB),
        (6.0, ZdfFilterType::Korg35),
        (8.0, ZdfFilterType::DiodeLadder),
    ] {
        node.set_parameter("mode", DataValue::Control(id));
        assert_eq!(node.filter_type, expected_type);
        assert_eq!(node.get_parameter("mode"), Some(DataValue::Control(id)));
    }
}

#[test]
fn test_zdf_filter_extended_aliases_and_morph_smoothing() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 1, 0);
    let frames = 256usize;

    let mut node = ZdfFilterNode::new(ZdfFilterType::SvfMorph);
    node.set_parameter("freq", DataValue::Control(1500.0));
    node.set_parameter("q", DataValue::Control(0.65));
    node.set_parameter("saturation", DataValue::Control(4.5));
    node.set_parameter("position", DataValue::Control(0.0));
    node.set_parameter("os", DataValue::Control(2.0));

    assert_eq!(node.get_parameter("freq"), Some(DataValue::Control(1500.0)));
    assert_eq!(node.get_parameter("q"), Some(DataValue::Control(0.65)));
    assert_eq!(
        node.get_parameter("saturation"),
        Some(DataValue::Control(4.5))
    );
    assert_eq!(
        node.get_parameter("position"),
        Some(DataValue::Control(0.0))
    );
    assert_eq!(node.get_parameter("os"), Some(DataValue::Control(2.0)));

    let mut all_samples = Vec::with_capacity(frames * 2);
    for block in 0..2 {
        if block == 1 {
            node.set_parameter("morph", DataValue::Control(1.0));
        }
        let mut buf = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let t = (block * frames + i) as f32 / 48_000.0;
            let s = 0.6 * libm::sinf(2.0 * PI * 330.0 * t);
            assert!(buf.set(i, 0, s).is_ok());
        }
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(buf));
        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = out.take_audio(0, &mut pool).expect("expected audio");
        all_samples.extend_from_slice(out_buf.as_raw());
        pool.return_audio_buffer(out_buf);
    }

    let boundary_jump = (all_samples[frames] - all_samples[frames - 1]).abs();
    assert!(
        boundary_jump < 0.08,
        "Morph step 0.0 -> 1.0 must be smoothed across block boundary, got jump {boundary_jump}"
    );
}

#[test]
fn test_zdf_svf_high_resonance_wind_sweep_self_damped() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 1, 0);
    let frames = 1024usize;

    let mut node = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(400.0));
    node.set_parameter(PARAM_RESONANCE, DataValue::Control(1.0));
    node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(4.0));

    let mut buf = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        let t = (i as f32) / 48_000.0;
        let s = 0.8 * libm::sinf(2.0 * PI * 400.0 * t);
        assert!(buf.set(i, 0, s).is_ok());
    }
    let mut batch = DataBatch::default();
    batch.push(DataValue::Audio(buf));
    let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let out_buf = out.take_audio(0, &mut pool).expect("expected audio");
    let peak = out_buf
        .as_raw()
        .iter()
        .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    pool.return_audio_buffer(out_buf);

    assert!(
        peak > 0.8 && peak <= 3.2,
        "High-resonance SVF should resonate without runaway +28 dB explosion, got peak {peak}"
    );
}
