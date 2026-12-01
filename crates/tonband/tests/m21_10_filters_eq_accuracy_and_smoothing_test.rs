//! Integration and regression tests for Filters & EQ Accuracy and Smoothing
//! (`F2.2`, `F2.3`, `F2.6`, `F2.8`, `F2.9`, `F2.10`).

use std::f32::consts::TAU;

use tonband::{
    dsp::microfft_wrapper::{Complex, Fft4096, FftImpl},
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext,
        RenderSubsystemMask,
        context::{EMPTY_PARAM_SLICES, ProcessingPrecision, VisualizerConfig},
    },
    modules::{
        distortion::DistortionNode,
        dynamic_eq::DynamicEqNode,
        exciter::ExciterNode,
        high_pass::{HighPassNode, LowPassNode},
        linear_phase_eq::LinearPhaseEqNode,
        zdf_filter::{PARAM_CUTOFF, PARAM_DRIVE, PARAM_RESONANCE, ZdfFilterNode, ZdfFilterType},
    },
};

mod harness;
use harness::TestHarness;

/// Compute the Hann-windowed Goertzel DFT magnitude (linear) at `freq_hz`.
fn goertzel_mag_linear(samples: &[f32], freq_hz: f32, sample_rate: f32) -> f32 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let omega = f64::from(TAU) * f64::from(freq_hz) / f64::from(sample_rate);
    let denom = (n.saturating_sub(1)).max(1) as f64;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    let mut w_sum = 0.0_f64;
    for (i, &s) in samples.iter().enumerate() {
        let w = 0.5 * (1.0 - (f64::from(TAU) * (i as f64) / denom).cos());
        let phase = omega * (i as f64);
        re += f64::from(s) * w * phase.cos();
        im -= f64::from(s) * w * phase.sin();
        w_sum += w;
    }
    (re.hypot(im) * 2.0 / w_sum.max(1e-12)) as f32
}

fn linear_to_db(x: f32) -> f32 {
    20.0 * x.max(1e-12).log10()
}

fn run_lpeq_sine_gain_db(sample_rate: f32, test_freq_hz: f32, params: [f32; 10]) -> f32 {
    let mut h = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    let mut node = LinearPhaseEqNode::default();
    let centre = LinearPhaseEqNode::FIR_CENTRE;
    let measure_len = 4096;
    let frames = centre * 2 + measure_len;
    let amp = 0.25_f32;
    let input: Vec<f32> = (0..frames)
        .map(|i| {
            if test_freq_hz <= 0.0 {
                amp
            } else {
                amp * (TAU * test_freq_hz * (i as f32) / sample_rate).sin()
            }
        })
        .collect();

    let mut batch_inputs = vec![h.create_audio(&input, 1)];
    for &p in &params {
        batch_inputs.push(DataValue::Control(p));
    }
    let out = h.process(&mut node, batch_inputs, frames);
    let out_data = TestHarness::get_audio_data(&out[0]);
    let steady = &out_data[centre * 2..];
    if test_freq_hz <= 0.0 {
        let mean = (steady.iter().copied().sum::<f32>() / (steady.len() as f32)).abs();
        linear_to_db(mean / amp)
    } else {
        let in_rms = amp * core::f32::consts::FRAC_1_SQRT_2;
        let out_rms = (steady.iter().map(|s| s * s).sum::<f32>() / (steady.len() as f32)).sqrt();
        linear_to_db(out_rms / in_rms)
    }
}

#[test]
fn test_f2_2_linear_phase_eq_low_mid_and_narrow_q_accuracy() {
    let node = LinearPhaseEqNode::default();
    assert_eq!(node.latency_samples(), 1023);
    assert_eq!(LinearPhaseEqNode::FIR_TAPS, 2047);
    assert_eq!(LinearPhaseEqNode::FIR_CENTRE, 1023);

    for &sr in &[44_100.0_f32, 48_000.0_f32] {
        // 1. +12 dB peaking boost at 100 Hz, Q = 2
        let params_100 = [100.0, 0.0, 100.0, 12.0, 2.0, 2000.0, 0.0, 1.0, 5000.0, 0.0];
        let gain_100 = run_lpeq_sine_gain_db(sr, 100.0, params_100);
        let gain_100_at_800 = run_lpeq_sine_gain_db(sr, 800.0, params_100);
        let gain_100_dc = run_lpeq_sine_gain_db(sr, 0.0, params_100);
        assert!(
            (gain_100 - 12.0).abs() <= 0.5,
            "F2.2: 100 Hz Q=2 +12 dB peak must be within ±0.5 dB at sr={sr}, got {gain_100:.3} dB"
        );
        assert!(
            gain_100_at_800.abs() <= 0.3,
            "F2.2: 100 Hz Q=2 out-of-band (800 Hz) must stay within ±0.3 dB at sr={sr}, got {gain_100_at_800:.3} dB"
        );
        assert!(
            gain_100_dc.abs() <= 0.3,
            "F2.2: 100 Hz Q=2 DC gain (with 0 dB low shelf) must stay within ±0.3 dB at sr={sr}, got {gain_100_dc:.3} dB"
        );

        // 2. +12 dB peaking boost at 200 Hz, Q = 2
        let params_200 = [100.0, 0.0, 200.0, 12.0, 2.0, 2000.0, 0.0, 1.0, 5000.0, 0.0];
        let gain_200 = run_lpeq_sine_gain_db(sr, 200.0, params_200);
        let gain_200_at_800 = run_lpeq_sine_gain_db(sr, 800.0, params_200);
        let gain_200_dc = run_lpeq_sine_gain_db(sr, 0.0, params_200);
        assert!(
            (gain_200 - 12.0).abs() <= 0.5,
            "F2.2: 200 Hz Q=2 +12 dB peak must be within ±0.5 dB at sr={sr}, got {gain_200:.3} dB"
        );
        assert!(
            gain_200_at_800.abs() <= 0.3,
            "F2.2: 200 Hz Q=2 out-of-band (800 Hz) must stay within ±0.3 dB at sr={sr}, got {gain_200_at_800:.3} dB"
        );
        assert!(
            gain_200_dc.abs() <= 0.3,
            "F2.2: 200 Hz Q=2 DC gain must stay within ±0.3 dB at sr={sr}, got {gain_200_dc:.3} dB"
        );

        // 3. +12 dB peaking boost at 500 Hz, Q = 4
        let params_500 = [100.0, 0.0, 500.0, 12.0, 4.0, 2000.0, 0.0, 1.0, 5000.0, 0.0];
        let gain_500 = run_lpeq_sine_gain_db(sr, 500.0, params_500);
        let gain_500_dc = run_lpeq_sine_gain_db(sr, 0.0, params_500);
        assert!(
            (gain_500 - 12.0).abs() <= 0.5,
            "F2.2: 500 Hz Q=4 +12 dB peak must be within ±0.5 dB at sr={sr}, got {gain_500:.3} dB"
        );
        assert!(
            gain_500_dc.abs() <= 0.3,
            "F2.2: 500 Hz Q=4 DC gain must stay within ±0.3 dB at sr={sr}, got {gain_500_dc:.3} dB"
        );
    }

    // 4. Impulse response FFT verification at 44.1 kHz for (200 Hz, Q=1) and (500 Hz, Q=10)
    let sr = 44_100.0_f32;
    let fft_len = 4096;
    for &(fc, q, max_800_db) in &[
        (200.0_f32, 1.0_f32, 3.0_f32),
        (500.0_f32, 10.0_f32, 0.3_f32),
    ] {
        let mut h = TestHarness::new().with_sample_rate(sr).with_channels(1);
        let mut lpeq = LinearPhaseEqNode::default();
        let mut impulse = vec![0.0_f32; fft_len];
        impulse[0] = 1.0;
        let params = [100.0, 0.0, fc, 12.0, q, 2000.0, 0.0, 1.0, 5000.0, 0.0];
        let mut batch_inputs = vec![h.create_audio(&impulse, 1)];
        for &p in &params {
            batch_inputs.push(DataValue::Control(p));
        }
        let out = h.process(&mut lpeq, batch_inputs, fft_len);
        let ir = TestHarness::get_audio_data(&out[0]);
        let mut fft_buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_len];
        for (i, &s) in ir.iter().enumerate() {
            fft_buf[i] = Complex::new(s, 0.0);
        }
        Fft4096::forward(&mut fft_buf);
        let bin_fc = ((fc * (fft_len as f32) / sr).round() as usize).min(fft_len / 2);
        let bin_800 = ((800.0 * (fft_len as f32) / sr).round() as usize).min(fft_len / 2);
        let mag_fc_db = linear_to_db(fft_buf[bin_fc].norm());
        let mag_800_db = linear_to_db(fft_buf[bin_800].norm());
        assert!(
            (mag_fc_db - 12.0).abs() <= 1.0,
            "F2.2 FFT: fc={fc} Q={q} expected +12±1 dB, got {mag_fc_db:.2} dB"
        );
        assert!(
            mag_800_db <= max_800_db,
            "F2.2 FFT: fc={fc} Q={q} expected |H(800 Hz)| <= {max_800_db} dB, got {mag_800_db:.2} dB"
        );
    }
}

#[test]
fn test_f2_3_high_pass_and_low_pass_per_sample_cutoff_and_resonance_smoothing() {
    let sr = 48_000.0_f32;
    let block_frames = 256;
    let num_blocks = 32;
    let amp = 0.25_f32;

    // 1. Block-stepped cutoff sweep 200 Hz -> 8 kHz on a 440 Hz sine
    let mut h = TestHarness::new().with_sample_rate(sr).with_channels(1);
    let mut hpf = HighPassNode::default();
    let mut lpf = LowPassNode::default();
    let mut hpf_out = Vec::with_capacity(block_frames * num_blocks);
    let mut lpf_out = Vec::with_capacity(block_frames * num_blocks);

    for b in 0..num_blocks {
        let t_norm = (b as f32) / ((num_blocks - 1) as f32);
        let cutoff = 200.0 * (40.0_f32).powf(t_norm); // 200 Hz -> 8000 Hz
        let block_in: Vec<f32> = (0..block_frames)
            .map(|i| {
                let sample_idx = b * block_frames + i;
                amp * (TAU * 440.0 * (sample_idx as f32) / sr).sin()
            })
            .collect();

        let out_hp = h.process(
            &mut hpf,
            vec![
                h.create_audio(&block_in, 1),
                DataValue::Control(cutoff),
                DataValue::Control(0.707),
                DataValue::Control(24.0),
                DataValue::Control(0.0),
            ],
            block_frames,
        );
        hpf_out.extend_from_slice(&TestHarness::get_audio_data(&out_hp[0]));

        let out_lp = h.process(
            &mut lpf,
            vec![
                h.create_audio(&block_in, 1),
                DataValue::Control(cutoff),
                DataValue::Control(0.707),
                DataValue::Control(24.0),
                DataValue::Control(0.0),
            ],
            block_frames,
        );
        lpf_out.extend_from_slice(&TestHarness::get_audio_data(&out_lp[0]));
    }

    let max_d2_hp = hpf_out[block_frames..]
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    let max_d2_lp = lpf_out[block_frames..]
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);

    assert!(
        max_d2_hp < 0.0056,
        "F2.3: HighPassNode cutoff sweep 200 Hz -> 8 kHz max |Δ²y| must be < -45 dBFS (0.0056), got {max_d2_hp:.6}"
    );
    assert!(
        max_d2_lp < 0.0056,
        "F2.3: LowPassNode cutoff sweep 200 Hz -> 8 kHz max |Δ²y| must be < -45 dBFS (0.0056), got {max_d2_lp:.6}"
    );

    // 2. Per-sample modulation cable (DataValue::Audio) on cutoff matches 1-frame reference
    let mut hpf_block = HighPassNode::default();
    let mut hpf_ref = HighPassNode::default();
    let ramp_frames = 256;
    let signal: Vec<f32> = (0..ramp_frames)
        .map(|i| 0.4 * (TAU * 500.0 * (i as f32) / sr).sin())
        .collect();
    let cutoff_ramp: Vec<f32> = (0..ramp_frames)
        .map(|i| 100.0 + 3900.0 * ((i as f32) / ((ramp_frames - 1) as f32)))
        .collect();

    let out_block = h.process(
        &mut hpf_block,
        vec![
            h.create_audio(&signal, 1),
            h.create_audio(&cutoff_ramp, 1),
            DataValue::Control(4.0),
            DataValue::Control(24.0),
            DataValue::Control(0.0),
        ],
        ramp_frames,
    );
    let block_samples = TestHarness::get_audio_data(&out_block[0]);

    let mut ref_samples = Vec::with_capacity(ramp_frames);
    for i in 0..ramp_frames {
        let out_1 = h.process(
            &mut hpf_ref,
            vec![
                h.create_audio(&[signal[i]], 1),
                h.create_audio(&[cutoff_ramp[i]], 1),
                DataValue::Control(4.0),
                DataValue::Control(24.0),
                DataValue::Control(0.0),
            ],
            1,
        );
        ref_samples.push(TestHarness::get_audio_data(&out_1[0])[0]);
    }

    let max_err = block_samples
        .iter()
        .zip(ref_samples.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_err < 1e-5,
        "F2.3: HighPassNode audio-rate cutoff ramp must match per-sample reference within -60 dB, got {max_err:.8}"
    );
}

#[test]
fn test_f2_6_exciter_oversampled_shaper_aliasing_and_small_signal_unity() {
    let mut exciter = ExciterNode::default();
    assert_eq!(exciter.latency_samples(), 2);
    assert_eq!(exciter.latency_samples_impl(), 2);

    // 1. 7 kHz sine at 48 kHz (drive = 0.8, freq = 4000, mix = 1.0) -> aliased bins < -60 dB
    let sr_48 = 48_000.0_f32;
    let total_frames = 8192;
    let mut h48 = TestHarness::new().with_sample_rate(sr_48).with_channels(1);
    let sine_7k: Vec<f32> = (0..total_frames)
        .map(|i| 0.5 * (TAU * 7000.0 * (i as f32) / sr_48).sin())
        .collect();
    let out_7k = h48.process(
        &mut exciter,
        vec![
            h48.create_audio(&sine_7k, 1),
            DataValue::Control(4000.0),
            DataValue::Control(0.8),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
        ],
        total_frames,
    );
    let steady_7k = &TestHarness::get_audio_data(&out_7k[0])[4096..];
    for &alias_hz in &[1000.0_f32, 6000.0, 13000.0, 20000.0] {
        let alias_db = linear_to_db(goertzel_mag_linear(steady_7k, alias_hz, sr_48));
        assert!(
            alias_db < -60.0,
            "F2.6: 7 kHz @ 48 kHz aliased bin at {alias_hz} Hz must be < -60 dBFS, got {alias_db:.2} dBFS"
        );
    }

    // 2. 9 kHz sine at 44.1 kHz (drive = 1.0, freq = 3200, mix = 1.0) -> aliased bins (4.5 kHz, 8.1 kHz) < -60 dBFS
    let sr_44 = 44_100.0_f32;
    let mut h44 = TestHarness::new().with_sample_rate(sr_44).with_channels(1);
    let mut exciter_44 = ExciterNode::default();
    let sine_9k: Vec<f32> = (0..total_frames)
        .map(|i| 0.5 * (TAU * 9000.0 * (i as f32) / sr_44).sin())
        .collect();
    let out_9k = h44.process(
        &mut exciter_44,
        vec![
            h44.create_audio(&sine_9k, 1),
            DataValue::Control(3200.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
        ],
        total_frames,
    );
    let steady_9k = &TestHarness::get_audio_data(&out_9k[0])[4096..];
    for &alias_hz in &[4500.0_f32, 8100.0] {
        let alias_db = linear_to_db(goertzel_mag_linear(steady_9k, alias_hz, sr_44));
        assert!(
            alias_db < -60.0,
            "F2.6: 9 kHz @ 44.1 kHz aliased bin at {alias_hz} Hz must be < -60 dBFS, got {alias_db:.2} dBFS"
        );
    }

    // 3. Small-signal (amplitude 0.01, 8 kHz sine, mix = 1.0): RMS(drive=1)/RMS(drive=0) within ±1 dB
    let small_frames = 2048;
    let sine_8k_small: Vec<f32> = (0..small_frames)
        .map(|i| 0.01 * (TAU * 8000.0 * (i as f32) / sr_48).sin())
        .collect();
    let mut rms_by_drive = [0.0_f32; 2];
    for (idx, &drv) in [0.0_f32, 1.0_f32].iter().enumerate() {
        let mut node_s = ExciterNode::default();
        let out_s = h48.process(
            &mut node_s,
            vec![
                h48.create_audio(&sine_8k_small, 1),
                DataValue::Control(3200.0),
                DataValue::Control(drv),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
            ],
            small_frames,
        );
        let data_s = TestHarness::get_audio_data(&out_s[0]);
        let tail = &data_s[512..];
        rms_by_drive[idx] = (tail.iter().map(|s| s * s).sum::<f32>() / (tail.len() as f32)).sqrt();
    }
    let small_signal_ratio_db = linear_to_db(rms_by_drive[1] / rms_by_drive[0].max(1e-12));
    assert!(
        small_signal_ratio_db.abs() <= 1.0,
        "F2.6: Small-signal 8 kHz sine RMS(drive=1)/RMS(drive=0) must be within ±1 dB, got {small_signal_ratio_db:.2} dB"
    );
}

#[test]
fn test_f2_8_dynamic_eq_attack_release_propagation_smoothing_and_reset() {
    let sr = 48_000.0_f32;
    let mut h = TestHarness::new().with_sample_rate(sr).with_channels(1);
    let mut node = DynamicEqNode::default();

    // (a) Attack / release propagation when returning to default 0.01 / 0.1 or changing a second time
    node.set_parameter("attack", DataValue::Control(0.05));
    for b in &node.bands {
        assert!((b.attack - 0.05).abs() < 1e-6);
    }
    node.set_parameter("attack", DataValue::Control(0.01));
    for b in &node.bands {
        assert!(
            (b.attack - 0.01).abs() < 1e-6,
            "F2.8: Setting attack back to 0.01 must update all bands, got {}",
            b.attack
        );
    }
    node.set_parameter("attack", DataValue::Control(0.02));
    for b in &node.bands {
        assert!((b.attack - 0.02).abs() < 1e-6);
    }

    node.set_parameter("release", DataValue::Control(0.25));
    node.set_parameter("release", DataValue::Control(0.1));
    for b in &node.bands {
        assert!(
            (b.release - 0.1).abs() < 1e-6,
            "F2.8: Setting release back to 0.1 must update all bands, got {}",
            b.release
        );
    }

    // Also verify via process() when node.attack is mutated directly:
    node.attack = 0.05;
    let silence = h.create_audio(&[0.0_f32; 64], 1);
    let out1 = h.process(&mut node, vec![silence], 64);
    assert_eq!(out1.len(), 1);
    assert!((node.bands[0].attack - 0.05).abs() < 1e-6);
    node.attack = 0.01;
    let silence2 = h.create_audio(&[0.0_f32; 64], 1);
    let out2 = h.process(&mut node, vec![silence2], 64);
    assert_eq!(out2.len(), 1);
    assert!(
        (node.bands[0].attack - 0.01).abs() < 1e-6,
        "F2.8: process() must propagate attack=0.01 to bands"
    );

    // (b) Step b1_thresh from -30 to -20 at a block boundary on a 100 Hz sine at -10 dBFS
    node.reset_impl();
    for b in &mut node.bands {
        b.enabled = false;
    }
    node.bands[0].enabled = true;
    node.b1_freq = 100.0;
    node.b1_gain = 0.0;
    node.b1_thresh = -30.0;
    node.b1_ratio = 4.0;
    node.b1_q = 1.0;

    let amp = 10.0_f32.powf(-10.0 / 20.0); // -10 dBFS (~0.3162)
    let warmup_frames = 4096;
    let step_frames = 512;
    let warmup_in: Vec<f32> = (0..warmup_frames)
        .map(|i| amp * (TAU * 100.0 * (i as f32) / sr).sin())
        .collect();
    let step_in: Vec<f32> = (0..step_frames)
        .map(|i| amp * (TAU * 100.0 * ((warmup_frames + i) as f32) / sr).sin())
        .collect();

    let out1 = h.process(
        &mut node,
        vec![h.create_audio(&warmup_in, 1)],
        warmup_frames,
    );
    let y1 = TestHarness::get_audio_data(&out1[0]);

    // Step threshold from -30 dB to -20 dB and frequency from 100 Hz to 180 Hz at block boundary
    node.b1_thresh = -20.0;
    node.b1_freq = 180.0;
    let out2 = h.process(&mut node, vec![h.create_audio(&step_in, 1)], step_frames);
    let y2 = TestHarness::get_audio_data(&out2[0]);

    let mut combined = Vec::with_capacity(warmup_frames + step_frames);
    combined.extend_from_slice(&y1);
    combined.extend_from_slice(&y2);

    let steady_max_dy = y1[warmup_frames - 512..]
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    let boundary_dy = (combined[warmup_frames] - combined[warmup_frames - 1]).abs();
    let boundary_max_d2y = combined[warmup_frames - 8..warmup_frames + 64]
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);

    assert!(
        boundary_dy < steady_max_dy * 1.5,
        "F2.8: DynamicEq threshold/freq step boundary |Δy| ({boundary_dy:.6}) must be < 1.5x steady |Δy| ({steady_max_dy:.6})"
    );
    assert!(
        boundary_max_d2y < 0.0056,
        "F2.8: DynamicEq threshold/freq step max |Δ²y| ({boundary_max_d2y:.6}) must be < -45 dBFS (0.0056)"
    );
}

#[test]
fn test_f2_9_zdf_filter_click_free_transition_from_wide_open_cutoff() {
    let sr = 48_000.0_f32;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);

    // 1. 1 kHz sine sweeping cutoff across 20000 Hz -> 18000 Hz
    let mut node = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(20_000.0));
    node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.0));
    node.set_parameter(PARAM_DRIVE, DataValue::Control(0.0));

    let block_len = 512;
    let mut buf1 = pool.get_audio_buffer(block_len, 1);
    for i in 0..block_len {
        let s = 0.25 * (TAU * 1000.0 * (i as f32) / sr).sin();
        assert!(buf1.set(i, 0, s).is_ok());
    }
    let mut batch1 = DataBatch::default();
    batch1.push(DataValue::Audio(buf1));
    let mut out1 = node.process_buffer(batch1, block_len, &mut pool, &ctx);
    let out_buf1 = out1.take_audio(0, &mut pool).expect("audio out 1");
    let mut sine_samples = out_buf1.as_raw().to_vec();
    pool.return_audio_buffer(out_buf1);

    // Verify SVF integrators were kept warm even while cutoff == 20_000 Hz!
    let (s1, s2) = node.integrator_states(0);
    assert!(
        s1.abs() > 1e-4 || s2.abs() > 1e-4,
        "F2.9: SVF integrator states must be kept warm at cutoff=20000 Hz, got ({s1}, {s2})"
    );

    // Sweep cutoff down to 18_000 Hz
    node.set_parameter(PARAM_CUTOFF, DataValue::Control(18_000.0));
    let mut buf2 = pool.get_audio_buffer(block_len, 1);
    for i in 0..block_len {
        let s = 0.25 * (TAU * 1000.0 * ((block_len + i) as f32) / sr).sin();
        assert!(buf2.set(i, 0, s).is_ok());
    }
    let mut batch2 = DataBatch::default();
    batch2.push(DataValue::Audio(buf2));
    let mut out2 = node.process_buffer(batch2, block_len, &mut pool, &ctx);
    let out_buf2 = out2.take_audio(0, &mut pool).expect("audio out 2");
    sine_samples.extend_from_slice(out_buf2.as_raw());
    pool.return_audio_buffer(out_buf2);

    let max_d2_sine = sine_samples[block_len - 16..block_len + 128]
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_d2_sine < 0.0056,
        "F2.9: 1 kHz sine transition 20 kHz -> 18 kHz max |Δ²y| must be < -45 dBFS (0.0056), got {max_d2_sine:.6}"
    );

    // 2. Design doc test: 0.8-amplitude 80 Hz sawtooth at cutoff=20000 for 4096 frames, then cutoff=5000
    let mut saw_node = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    saw_node.set_parameter(PARAM_CUTOFF, DataValue::Control(20_000.0));
    saw_node.set_parameter(PARAM_RESONANCE, DataValue::Control(0.0));
    saw_node.set_parameter(PARAM_DRIVE, DataValue::Control(0.0));

    let warm_frames = 4096;
    let post_frames = 256;
    let mut saw_buf1 = pool.get_audio_buffer(warm_frames, 1);
    for i in 0..warm_frames {
        // Phase offset 0.5 so frame 4096 is away from the sawtooth reset edge
        let phase = (((i as f32) * 80.0 / sr) + 0.5).fract();
        let s = (2.0 * phase - 1.0) * 0.8;
        assert!(saw_buf1.set(i, 0, s).is_ok());
    }
    let mut saw_batch1 = DataBatch::default();
    saw_batch1.push(DataValue::Audio(saw_buf1));
    let mut saw_out1 = saw_node.process_buffer(saw_batch1, warm_frames, &mut pool, &ctx);
    let saw_out_buf1 = saw_out1.take_audio(0, &mut pool).expect("saw out 1");
    let mut saw_samples = saw_out_buf1.as_raw().to_vec();
    pool.return_audio_buffer(saw_out_buf1);

    saw_node.set_parameter(PARAM_CUTOFF, DataValue::Control(5_000.0));
    let mut saw_buf2 = pool.get_audio_buffer(post_frames, 1);
    for i in 0..post_frames {
        let idx = warm_frames + i;
        let phase = (((idx as f32) * 80.0 / sr) + 0.5).fract();
        let s = (2.0 * phase - 1.0) * 0.8;
        assert!(saw_buf2.set(i, 0, s).is_ok());
    }
    let mut saw_batch2 = DataBatch::default();
    saw_batch2.push(DataValue::Audio(saw_buf2));
    let mut saw_out2 = saw_node.process_buffer(saw_batch2, post_frames, &mut pool, &ctx);
    let saw_out_buf2 = saw_out2.take_audio(0, &mut pool).expect("saw out 2");
    saw_samples.extend_from_slice(saw_out_buf2.as_raw());
    pool.return_audio_buffer(saw_out_buf2);

    let max_d2_saw_transition = saw_samples[warm_frames - 2..warm_frames + 64]
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_d2_saw_transition < 0.005,
        "F2.9: 80 Hz saw transition 20 kHz -> 5 kHz max |Δ²y| over 64 samples must be click-free (< 0.005), got {max_d2_saw_transition:.6}"
    );
}

#[test]
fn test_f2_10_distortion_wet_only_dc_blocker_and_wavefolder_symmetry_compensation() {
    let sr = 48_000.0_f32;
    let frames = 1024;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        sample_rate: f64::from(sr),
        channels: 1,
        active_take: None,
        budget_start_time: None,
        precision: ProcessingPrecision::F32,
        transport: &tonband::graph::Transport::default(),
        delta_time: frames as f32 / sr,
        node_id: NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: RenderSubsystemMask::LIVE_ALL,
    };

    // (a) Modes that DC-block (2=Wavefolder, 6=Asymmetric, 8=Tube) with mix=0.0 must preserve 0.4 DC + 30 Hz sine within 1e-6
    let dry_input: Vec<f32> = (0..frames)
        .map(|i| 0.4 + 0.3 * (TAU * 30.0 * (i as f32) / sr).sin())
        .collect();

    for &mode in &[2.0_f32, 6.0, 8.0] {
        for &oversample in &[0.0_f32, 1.0_f32] {
            let mut node = DistortionNode {
                mode,
                drive: 2.0,
                mix: 0.0,
                gain: 1.0,
                oversample,
                symmetry: 0.5,
                ..DistortionNode::default()
            };
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            in_buf.as_raw_mut()[..frames].copy_from_slice(&dry_input);
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(mode),
                DataValue::Control(2.0),
                DataValue::Control(0.0), // mix = 0.0
                DataValue::Control(1.0),
                DataValue::Control(oversample),
                DataValue::Control(0.5),
                DataValue::Control(0.5),
                DataValue::Control(8.0),
                DataValue::Control(1.0),
            ]);
            let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
            let out_buf = out.take_audio(0, &mut pool).expect("audio out");
            let raw = out_buf.as_raw();
            if oversample < 0.5 {
                let max_diff = raw
                    .iter()
                    .zip(dry_input.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0_f32, f32::max);
                pool.return_audio_buffer(out_buf);
                assert!(
                    max_diff < 1e-6,
                    "F2.10: Mode {mode} (oversample={oversample}) with mix=0.0 must pass 0.4 DC + 30 Hz sine untouched within 1e-6, got {max_diff:.8}"
                );
            } else {
                // With 2x polyphase IIR oversampling, the phase-matched dry_oversampler introduces
                // initial settling and ~2-sample group delay while preserving DC + 30 Hz sine
                // completely free of wet-path DC blocking.
                let latency = node.latency_samples_impl() as usize;
                let settle = 64.max(latency);
                let tail = &raw[settle..frames];
                let expected_tail = &dry_input[(settle - latency)..(frames - latency)];
                let max_diff = tail
                    .iter()
                    .zip(expected_tail.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0_f32, f32::max);
                let tail_mean = tail.iter().copied().sum::<f32>() / (tail.len() as f32);
                let expected_mean =
                    expected_tail.iter().copied().sum::<f32>() / (expected_tail.len() as f32);
                pool.return_audio_buffer(out_buf);
                assert!(
                    (tail_mean - expected_mean).abs() < 1e-3 && max_diff < 0.01,
                    "F2.10: Mode {mode} (oversample={oversample}) with mix=0.0 must preserve 0.4 DC + 30 Hz sine without DC blocking (mean {tail_mean:.6} vs {expected_mean:.6}, max_diff={max_diff:.6})"
                );
            }
        }
    }

    // (b) Wavefolder mode (mode=2.0), symmetry=0.5, drive=2.0, mix=1.0:
    // Zero input produces zero output (peak < 1e-6) and no LF thump (< 20 Hz energy < -60 dBFS)
    for &oversample in &[0.0_f32, 1.0_f32] {
        let mut wf_node = DistortionNode {
            mode: 2.0,
            drive: 2.0,
            mix: 1.0,
            gain: 1.0,
            oversample,
            symmetry: 0.5,
            ..DistortionNode::default()
        };
        let mut burst_in = vec![0.0_f32; frames];
        for (i, slot) in burst_in.iter_mut().enumerate().skip(frames / 2) {
            let env = (((i - frames / 2) as f32) / 64.0).min(1.0);
            let phase = (i - frames / 2) as f32;
            *slot = env * 0.25 * (TAU * 1000.0 * phase / sr).sin();
        }
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        in_buf.as_raw_mut()[..frames].copy_from_slice(&burst_in);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0),
            DataValue::Control(2.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(oversample),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(8.0),
            DataValue::Control(1.0),
        ]);
        let mut out = wf_node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = out.take_audio(0, &mut pool).expect("wf out");
        let out_raw = out_buf.as_raw();
        let silence_peak = out_raw[..frames / 2]
            .iter()
            .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
        assert!(
            silence_peak < 1e-6,
            "F2.10: Wavefolder (oversample={oversample}) with symmetry=0.5 on silence must have peak < 1e-6, got {silence_peak:.8}"
        );
        let lf_10hz_db = linear_to_db(goertzel_mag_linear(out_raw, 10.0, sr));
        pool.return_audio_buffer(out_buf);
        assert!(
            lf_10hz_db < -60.0,
            "F2.10: Wavefolder burst onset must have < 20 Hz energy below -60 dBFS, got {lf_10hz_db:.2} dBFS"
        );
    }
}
