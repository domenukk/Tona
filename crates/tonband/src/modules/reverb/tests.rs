//! Unit and acoustic tests for `ReverbNode`, `FdnReverb`, `SpringReverb`, and `ShimmerReverb`.

use alloc::{vec, vec::Vec};

use super::{modes::NUM_SPRINGS, *};
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

#[test]
fn test_reverb_dsp_comprehensive() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = ReverbNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(2000, 2);
    in_buf.as_raw_mut()[0] = 1.0;
    in_buf.as_raw_mut()[1] = 1.0;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
    ]);

    let out = node.process_buffer(input_batch, 2000, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    assert!(raw[0].is_finite(), "First sample should be finite");
    assert!(
        raw[0] > 0.0 && raw[0] < 1.0,
        "First sample should be in (0,1) range, got {}",
        raw[0]
    );

    let mut has_reverb = false;
    for &sample in raw.iter().take(3000).skip(2234) {
        if sample.abs() > 0.0 {
            has_reverb = true;
            break;
        }
    }
    assert!(has_reverb);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_reverb_edge_cases() {
    let mut node = ReverbNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(64, 2);
    in_buf.as_raw_mut()[0] = 1.0;
    in_buf.as_raw_mut()[1] = 1.0;

    let input_batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
    ]);

    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };
    let raw = out_buf.as_raw();
    let last_l = raw[63 * 2];
    assert!(
        last_l.abs() < 0.01,
        "After convergence, mix~0 should be nearly dry, got {last_l}"
    );
}

#[test]
fn test_reverb_tail_samples_nonzero() {
    let node = ReverbNode::default();
    let tail = node.tail_samples_impl();
    assert!(
        tail > 0,
        "Reverb with default decay should report nonzero tail, got {tail}"
    );
}

#[test]
fn test_reverb_tail_samples_zero_feedback() {
    let mut node = ReverbNode::default();
    node.fdn.feedback = 0.0;
    let tail = node.tail_samples_impl();
    let pre_delay_samples =
        (node.pre_delay.clamp(0.0, 200.0) * 0.001 * node.sample_rate.max(1.0)) as u32;
    let diffuser_samples: u32 = node
        .fdn
        .diffusers_l
        .iter()
        .map(|d| d.active_len as u32)
        .sum();
    let max_delay = node.fdn.max_delay_len() as u32;
    assert_eq!(
        tail,
        pre_delay_samples + diffuser_samples + max_delay,
        "Zero-feedback tail should equal pre-delay + diffuser chain + longest delay line"
    );
}

#[test]
fn test_reverb_reset_clears_state() {
    let mut node = ReverbNode::default();
    for delay in &mut node.fdn.delays {
        delay.fill(0.42);
    }
    node.fdn.write_pos = [100; 8];
    node.fdn.lp_state = [0.9; 8];
    node.fdn.low_state = [0.5; 8];
    node.pre_delay_l.fill(0.5);
    node.pre_delay_r.fill(-0.5);
    node.pre_delay_write = 42;

    node.reset_impl();

    for (i, delay) in node.fdn.delays.iter().enumerate() {
        assert!(
            delay.iter().all(|&s| s == 0.0),
            "FDN delay line {i} should be zeroed after reset"
        );
    }
    assert_eq!(node.fdn.write_pos, [0; 8]);
    assert_eq!(node.fdn.lp_state, [0.0; 8]);
    assert_eq!(node.fdn.low_state, [0.0; 8]);
    assert!(node.pre_delay_l.iter().all(|&s| s == 0.0));
    assert!(node.pre_delay_r.iter().all(|&s| s == 0.0));
    assert_eq!(node.pre_delay_write, 0);
}

#[test]
fn test_reverb_reset_preserves_parameters() {
    let mut node = ReverbNode {
        mix: 0.8,
        decay: 0.9,
        damping: 0.3,
        pre_delay: 50.0,
        width: 0.7,
        mod_rate: 1.5,
        mod_depth: 12.0,
        low_rt60_mult: 1.8,
        high_damping_hz: 4500.0,
        ..ReverbNode::default()
    };

    node.reset_impl();

    assert_eq!(node.mix, 0.8);
    assert_eq!(node.decay, 0.9);
    assert_eq!(node.damping, 0.3);
    assert_eq!(node.pre_delay, 50.0);
    assert_eq!(node.width, 0.7);
    assert_eq!(node.mod_rate, 1.5);
    assert_eq!(node.mod_depth, 12.0);
    assert_eq!(node.low_rt60_mult, 1.8);
    assert_eq!(node.high_damping_hz, 4500.0);
}

#[test]
fn test_spring_mode_tail_samples_nonzero() {
    let node = ReverbNode {
        mode: 1.0,
        ..ReverbNode::default()
    };
    let tail = node.tail_samples_impl();
    assert!(tail > 0, "Spring mode should report a non-zero tail");
}

#[test]
fn test_spring_mode_reset_clears_state() {
    let mut node = ReverbNode {
        mode: 1.0,
        ..ReverbNode::default()
    };
    node.spring.buffers[0][0] = 1.0;
    node.spring.buffers[1][10] = 0.5;
    node.spring.write_cursors[0] = 42;
    node.spring.lp_state[1] = 0.3;

    node.reset_impl();

    for buf in &node.spring.buffers {
        for &s in buf {
            assert_eq!(s, 0.0, "Buffer should be zeroed after reset");
        }
    }
    assert_eq!(node.spring.write_cursors, [0; NUM_SPRINGS]);
    assert_eq!(node.spring.lp_state, [0.0; NUM_SPRINGS]);
}

#[test]
fn test_spring_mode_reset_preserves_parameters() {
    let mut node = ReverbNode {
        mode: 1.0,
        tension: 0.8,
        damping: 0.3,
        mix: 0.6,
        ..ReverbNode::default()
    };

    node.reset_impl();

    assert_eq!(node.tension, 0.8);
    assert_eq!(node.damping, 0.3);
    assert_eq!(node.mix, 0.6);
}

#[test]
fn test_shimmer_mode_default_values() {
    let node = ReverbNode::default();
    assert!((node.decay - 0.5).abs() < f32::EPSILON);
    assert!((node.shimmer - 0.5).abs() < f32::EPSILON);
    assert!((node.mix - 0.3).abs() < f32::EPSILON);
    assert_eq!(node.shimmer_dsp.buffer.len(), SHIMMER_BUFFER_SIZE);
    assert_eq!(node.shimmer_dsp.write_cursor, 0);
    assert!(node.shimmer_dsp.phase.abs() < f32::EPSILON);
    assert_eq!(node.shimmer_dsp.diffusion, [0.0; 4]);
}

#[test]
fn test_shimmer_mode_tail_samples_normal() {
    let node = ReverbNode {
        mode: 2.0,
        decay: 0.7,
        sample_rate: 44100.0,
        ..ReverbNode::default()
    };

    let tail = node.tail_samples_impl();
    let tap_len = (0.7 * 0.63 * 44100.0) as u32;
    assert!(
        tail > tap_len,
        "Tail ({tail}) should be longer than a single tap ({tap_len})"
    );
}

#[test]
fn test_shimmer_mode_tail_samples_minimum_size() {
    let node = ReverbNode {
        mode: 2.0,
        decay: 0.1,
        sample_rate: 44100.0,
        ..ReverbNode::default()
    };

    let tail = node.tail_samples_impl();
    assert!(tail > 0, "Tail should be positive even with small size");
}

#[test]
fn test_shimmer_mode_tail_samples_zero_size() {
    let node = ReverbNode {
        mode: 2.0,
        decay: 0.0,
        sample_rate: 44100.0,
        ..ReverbNode::default()
    };

    let tail = node.tail_samples_impl();
    assert_eq!(
        tail, SHIMMER_BUFFER_SIZE as u32,
        "Zero size should return buffer size as tail"
    );
}

/// Computes frequency response variance (in dB) of an impulse response across [200 Hz, 8000 Hz].
fn compute_ir_spectral_variance_db(ir: &[f32], sample_rate: f32) -> f32 {
    let num_probes = 96usize;
    let min_hz = 200.0f32;
    let max_hz = 8000.0f32;
    let mut mags_db = Vec::with_capacity(num_probes);
    let n = ir.len();

    for p in 0..num_probes {
        let ratio = (p as f32) / ((num_probes - 1) as f32);
        let freq = min_hz * libm::powf(max_hz / min_hz, ratio);
        let omega = core::f64::consts::TAU * f64::from(freq) / f64::from(sample_rate);
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, &s) in ir.iter().enumerate() {
            let angle = omega * (i as f64);
            let sv = f64::from(s);
            re += sv * libm::cos(angle);
            im -= sv * libm::sin(angle);
        }
        let mag = (libm::hypot(re, im) / (n as f64)).max(1e-7) as f32;
        mags_db.push(20.0 * libm::log10f(mag));
    }

    let mean_db: f32 = mags_db.iter().sum::<f32>() / (mags_db.len() as f32);
    let variance_db2: f32 = mags_db
        .iter()
        .map(|&d| {
            let diff = d - mean_db;
            diff * diff
        })
        .sum::<f32>()
        / (mags_db.len() as f32);
    variance_db2
}

#[test]
fn test_fdn_reverb_echo_density_and_modulation_suppresses_ringing() {
    let sr = 44100.0f32;
    let samples_40ms = (0.040 * sr) as usize; // 1764 samples

    // 1. Verify echo density within 40 ms exceeds 1000 non-zero reflections/sec
    let mut fdn = FdnReverb::with_sample_rate(sr);
    fdn.feedback = 0.88;
    fdn.damping = 0.25;
    fdn.mod_rate = 1.2;
    fdn.mod_depth = 8.0;

    let mut non_zero_reflections = 0usize;
    for n in 0..samples_40ms {
        let imp = if n == 0 { 1.0 } else { 0.0 };
        let (l, r) = fdn.process(imp, imp);
        if l.abs() > 1e-6 || r.abs() > 1e-6 {
            non_zero_reflections += 1;
        }
    }
    let reflections_per_sec = (non_zero_reflections as f32) / 0.040;
    assert!(
        reflections_per_sec > 1000.0,
        "Expected echo density > 1000 reflections/sec within 40 ms, got {reflections_per_sec:.1} ({non_zero_reflections} reflections)"
    );

    // 2. Compare frequency response variance across [200 Hz, 8 kHz] for unmodulated vs modulated FDN
    let ir_len = 32768usize;

    // Unmodulated FDN (stationary comb modes pile up coherently)
    let mut fdn_unmod = FdnReverb::with_sample_rate(sr);
    fdn_unmod.feedback = 0.96;
    fdn_unmod.damping = 0.01;
    fdn_unmod.high_damping_hz = 20000.0;
    fdn_unmod.mod_rate = 0.0;
    fdn_unmod.mod_depth = 0.0;
    for d in &mut fdn_unmod.diffusers_l {
        d.gain = 0.0;
    }
    for d in &mut fdn_unmod.diffusers_r {
        d.gain = 0.0;
    }

    let mut ir_unmod = vec![0.0f32; ir_len];
    for (n, slot) in ir_unmod.iter_mut().enumerate() {
        let imp = if n == 0 { 1.0 } else { 0.0 };
        let (l, _) = fdn_unmod.process(imp, imp);
        *slot = l;
    }

    // Diffused + quadrature LFO modulated FDN
    let mut fdn_mod = FdnReverb::with_sample_rate(sr);
    fdn_mod.feedback = 0.96;
    fdn_mod.damping = 0.01;
    fdn_mod.high_damping_hz = 20000.0;
    fdn_mod.mod_rate = 3.2;
    fdn_mod.mod_depth = 18.0;

    let mut ir_mod = vec![0.0f32; ir_len];
    for (n, slot) in ir_mod.iter_mut().enumerate() {
        let imp = if n == 0 { 1.0 } else { 0.0 };
        let (l, _) = fdn_mod.process(imp, imp);
        *slot = l;
    }

    let var_unmod = compute_ir_spectral_variance_db(&ir_unmod, sr);
    let var_mod = compute_ir_spectral_variance_db(&ir_mod, sr);
    let reduction_db = var_unmod - var_mod;

    assert!(
        reduction_db >= 4.0,
        "Expected modulation + diffusion to reduce frequency response variance by >= 4.0 dB, unmod={var_unmod:.2} dB^2, mod={var_mod:.2} dB^2 (reduction={reduction_db:.2})"
    );

    // 3. Verify multi-band crossover parameter roundtrip via set_parameter_impl / get_parameter_impl
    let mut node = ReverbNode::default();
    node.set_parameter_impl(PARAM_LOW_RT60_MULT, DataValue::Control(1.8));
    node.set_parameter_impl(PARAM_HIGH_DAMPING_HZ, DataValue::Control(4200.0));
    node.set_parameter_impl(PARAM_MOD_RATE, DataValue::Control(1.25));
    node.set_parameter_impl(PARAM_MOD_DEPTH, DataValue::Control(9.5));
    assert_eq!(
        node.get_parameter_impl(PARAM_LOW_RT60_MULT),
        Some(DataValue::Control(1.8))
    );
    assert_eq!(
        node.get_parameter_impl(PARAM_HIGH_DAMPING_HZ),
        Some(DataValue::Control(4200.0))
    );
    assert_eq!(
        node.get_parameter_impl(PARAM_MOD_RATE),
        Some(DataValue::Control(1.25))
    );
    assert_eq!(
        node.get_parameter_impl(PARAM_MOD_DEPTH),
        Some(DataValue::Control(9.5))
    );
}

#[test]
fn test_shimmer_reverb_high_decay_nyquist_stability() {
    let mut shimmer = ShimmerReverb::new();
    let sr = 44_100.0;
    for n in 0..88_200 {
        let nyquist_burst = if n < 512 {
            if n % 2 == 0 { 0.9 } else { -0.9 }
        } else {
            0.0
        };
        let (l, r) = shimmer.process(nyquist_burst, nyquist_burst, 0.95, 1.0, sr);
        assert!(l.is_finite() && r.is_finite());
        assert!(
            l.abs() < 4.0 && r.abs() < 4.0,
            "ShimmerReverb blew up at sample {n}: L={l}, R={r}"
        );
    }
}

#[test]
fn test_wet_highpass_cutoff_is_sample_rate_invariant() {
    fn wet_hp_ratio(sr: f32) -> f32 {
        let measure_freq = |freq_hz: f32| -> f32 {
            let mut node = ReverbNode::default();
            node.activate_impl(f64::from(sr), 512);
            node.mix = 1.0;
            node.pre_delay = 0.0;
            let frames = (0.15 * sr) as usize;
            let settle = (0.05 * sr) as usize;
            let mut energy = 0.0_f32;
            for n in 0..frames {
                let t = (n as f32) / sr;
                let s = libm::sinf(core::f32::consts::TAU * freq_hz * t);
                let cfg = ReverbFrameConfig::new(0, (1.0, 0.5), ReverbMode::Fdn, sr);
                let (_l, _r) = node.process_frame(s, s, cfg);
                if n >= settle {
                    energy += node.wet_hp_prev_out_l * node.wet_hp_prev_out_l;
                }
            }
            libm::sqrtf(energy / ((frames - settle) as f32))
        };
        measure_freq(100.0) / measure_freq(1000.0).max(1e-6)
    }

    let ratio_44k = wet_hp_ratio(44_100.0);
    let ratio_96k = wet_hp_ratio(96_000.0);
    assert!(
        (ratio_44k - ratio_96k).abs() < 0.06,
        "Wet high-pass 100Hz/1kHz gain ratio must be sample-rate invariant: 44.1kHz={ratio_44k:.3}, 96kHz={ratio_96k:.3}"
    );
}

#[test]
fn test_shimmer_reverb_dual_grain_eliminates_periodic_dropout() {
    let sr = 44_100.0;
    let mut shimmer = ShimmerReverb::new();
    let total_frames = (1.5 * sr) as usize;
    for n in 0..total_frames {
        let t = (n as f32) / sr;
        let s = 0.5 * libm::sinf(core::f32::consts::TAU * 440.0 * t);
        let (_l, _r) = shimmer.process(s, s, 0.5, 1.0, sr);
    }
    let window_len = (0.020 * sr) as usize;
    let mut min_rms = f32::MAX;
    let mut max_rms = 0.0_f32;
    for _ in 0..50 {
        let mut sum_sq = 0.0_f32;
        for step in 0..window_len {
            let t = (step as f32) / sr;
            let s = 0.5 * libm::sinf(core::f32::consts::TAU * 440.0 * t);
            let (l, r) = shimmer.process(s, s, 0.15, 1.0, sr);
            let wet = f32::midpoint(l, r);
            sum_sq += wet * wet;
        }
        let rms = libm::sqrtf(sum_sq / (window_len as f32));
        min_rms = min_rms.min(rms);
        max_rms = max_rms.max(rms);
    }
    assert!(
        min_rms > max_rms * 0.45,
        "Shimmer octave grains must stay continuous without dropping to zero at grain boundary: min_rms={min_rms:.5}, max_rms={max_rms:.5}"
    );
}

#[test]
fn test_reverb_bakes_input_audio_buffer_gain_and_resets_state() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);

    let run_with_gain = |gain: f32, pool: &mut AudioBufferPool| -> f32 {
        let mut node = ReverbNode::default();
        node.activate_impl(48_000.0, 64);
        let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
        in_buf.as_raw_mut().fill(0.8);
        in_buf.set_gain(gain);
        let mut inputs = DataBatch::with_capacity_and_pool(1, pool);
        inputs.set(0, DataValue::Audio(in_buf), pool);
        let out = node.process_buffer(inputs, 64, pool, &ctx);
        let energy: f32 = out[0]
            .as_audio()
            .map_or(0.0, |b| b.as_raw().iter().map(|s| s * s).sum());
        node.reset_impl();
        assert_eq!(node.pre_delay_write, 0);
        assert_eq!(node.silent_tail_remaining, 0);
        energy
    };

    let e_full = run_with_gain(1.0, &mut pool);
    let e_half = run_with_gain(0.5, &mut pool);
    assert!(e_full > 1e-4);
    assert!(
        ((e_half / e_full) - 0.25).abs() < 0.02,
        "Half linear gain on input AudioBuffer must yield 0.25x output energy: e_half={e_half}, e_full={e_full}"
    );
}

#[test]
fn test_spring_dispersive_chirp_and_shimmer_write_cursor_safety() {
    let sr = 44_100.0;

    // Part A: SpringReverb first reflection must disperse an impulse across an allpass chirp
    // packet rather than emitting a single non-dispersive comb delta spike.
    let mut spring = SpringReverb::new();
    let mut first_echo_nonzero = 0usize;
    for n in 0..1200 {
        let imp = if n == 0 { 1.0 } else { 0.0 };
        let (l, _) = spring.process(imp, imp, 0.5, 0.0, 0.05, sr);
        if (1095..1185).contains(&n) && l.abs() > 1e-4 {
            first_echo_nonzero += 1;
        }
    }
    assert!(
        first_echo_nonzero >= 10,
        "SpringReverb first echo should be an allpass-dispersed chirp (>=10 samples), got {first_echo_nonzero}"
    );

    // Part B: ShimmerReverb octave-up grain must never overtake write_cursor and replay
    // un-overwritten ring-buffer contents from nearly a full buffer rotation ago.
    let mut shimmer = ShimmerReverb::new();
    let buf_len = shimmer.buffer.len();
    for n in 0..(buf_len - 64) {
        let sig = if n < 512 { 0.9 } else { 0.0 };
        let (l, r) = shimmer.process(sig, sig, 0.05, 1.0, sr);
        if n >= buf_len - 256 {
            assert!(
                l.abs() < 1e-4 && r.abs() < 1e-4,
                "ShimmerReverb grain overtook write_cursor at sample {n} (buf_len={buf_len}): L={l}, R={r}"
            );
        }
    }
}

#[test]
fn test_reverb_rt60_size_early_reflections_plate_and_gated_modes() {
    let g_44k = compute_rt60_line_gain(1117.0, 44_100.0, 1.5);
    let g_96k = compute_rt60_line_gain(1117.0 * (96_000.0 / 44_100.0), 96_000.0, 1.5);
    assert!(
        (g_44k - g_96k).abs() < 1e-5,
        "Per-line RT60 loop gain must match across SRs: 44.1k={g_44k}, 96k={g_96k}"
    );
    assert!(compute_rt60_line_gain(4.0, 192_000.0, 30.0) <= MAX_DECAY);

    let mut node = ReverbNode::default();
    node.activate_impl(48_000.0, 256);
    assert!(node.set_parameter_impl(PARAM_SIZE, DataValue::Control(0.5)));
    let small_max = node.fdn.max_delay_len();
    assert!(node.set_parameter_impl(PARAM_SIZE, DataValue::Control(1.8)));
    let large_max = node.fdn.max_delay_len();
    assert!(
        large_max > small_max * 3,
        "size scaling must scale FDN delay lines: small={small_max}, large={large_max}"
    );

    // Early reflections emit discrete stereo energy inside 7..48 ms before late FDN settles.
    let mut er_node = ReverbNode::default();
    er_node.activate_impl(48_000.0, 256);
    er_node.set_parameter_impl(PARAM_MIX, DataValue::Control(1.0));
    er_node.set_parameter_impl(PARAM_PRE_DELAY, DataValue::Control(0.0));
    er_node.set_parameter_impl(PARAM_ER_LEVEL, DataValue::Control(1.0));
    let mut early_energy = 0.0_f32;
    let cfg =
        ReverbFrameConfig::with_spatial(0, (1.0, 0.5), (0.0, 1.0, 1.0), ReverbMode::Fdn, 48_000.0);
    for n in 0..960 {
        let imp = if n == 0 { 1.0 } else { 0.0 };
        let (l, r) = er_node.process_frame(imp, imp, cfg);
        if n >= 300 {
            early_energy += l * l + r * r;
        }
    }
    assert!(
        early_energy > 0.2,
        "Expected strong discrete ER cluster, got {early_energy}"
    );

    // Plate mode applies 0.72x tighter modal spacing and 0.75 diffuser gain.
    let mut plate = ReverbNode::default();
    plate.activate_impl(48_000.0, 256);
    plate.set_parameter_impl(PARAM_MODE, DataValue::Control(3.0));
    assert!((plate.fdn.diffusers_l[0].gain - PLATE_ALLPASS_GAIN).abs() < 1e-6);

    // Gated mode blooms during hold window and closes to exact 0.0 after hold + 35 ms.
    let sr = 48_000.0_f32;
    let mut gated = ReverbNode::default();
    gated.activate_impl(f64::from(sr), 256);
    gated.set_parameter_impl(PARAM_MODE, DataValue::Control(4.0));
    gated.set_parameter_impl(PARAM_PRE_DELAY, DataValue::Control(0.0));
    gated.set_parameter_impl(PARAM_RT60, DataValue::Control(0.15));
    let g_cfg =
        ReverbFrameConfig::with_spatial(0, (1.0, 0.5), (0.15, 1.0, 0.5), ReverbMode::Gated, sr);
    let mut bloom_sq = 0.0_f32;
    let mut post_gate_peak = 0.0_f32;
    for n in 0..(0.35 * sr) as usize {
        let hit = if n < 48 { 0.8 } else { 0.0 };
        let (l, r) = gated.process_frame(hit, hit, g_cfg);
        if n >= (0.02 * sr) as usize && n < (0.14 * sr) as usize {
            bloom_sq += l * l + r * r;
        } else if n >= (0.21 * sr) as usize {
            post_gate_peak = post_gate_peak.max(l.abs()).max(r.abs());
        }
    }
    assert!(
        bloom_sq > 0.05,
        "Gated reverb must bloom during hold: {bloom_sq}"
    );
    assert_eq!(
        post_gate_peak, 0.0,
        "Gated reverb must cut dead silent after release"
    );
}

#[test]
fn test_reverb_plate_er_tail_and_192khz_predelay_no_wrap() {
    // 1. Plate mode with er_level=0.0 still engages built-in discrete ER taps; tail_samples_impl
    // must strictly cover the final discrete reflection even at minimum size=0.25 and decay=0.0.
    let mut plate = ReverbNode::default();
    plate.activate_impl(48_000.0, 256);
    plate.set_parameter_impl(PARAM_MODE, DataValue::Control(3.0));
    plate.set_parameter_impl(PARAM_MIX, DataValue::Control(1.0));
    plate.set_parameter_impl(PARAM_DECAY, DataValue::Control(0.0));
    plate.set_parameter_impl(PARAM_RT60, DataValue::Control(0.0));
    plate.set_parameter_impl(PARAM_SIZE, DataValue::Control(0.25));
    plate.set_parameter_impl(PARAM_ER_LEVEL, DataValue::Control(0.0));
    plate.set_parameter_impl(PARAM_PRE_DELAY, DataValue::Control(200.0));
    let reported_tail = plate.tail_samples_impl() as usize;

    let mut fdn_no_er = ReverbNode::default();
    fdn_no_er.activate_impl(48_000.0, 256);
    fdn_no_er.set_parameter_impl(PARAM_DECAY, DataValue::Control(0.0));
    fdn_no_er.set_parameter_impl(PARAM_SIZE, DataValue::Control(0.25));
    fdn_no_er.set_parameter_impl(PARAM_ER_LEVEL, DataValue::Control(0.0));
    fdn_no_er.set_parameter_impl(PARAM_PRE_DELAY, DataValue::Control(200.0));
    assert!(
        reported_tail > fdn_no_er.tail_samples_impl() as usize,
        "Plate tail ({reported_tail}) must include built-in ER tail margin even at er_level=0"
    );

    let pd_48k = (200.0 * MS_TO_SECONDS * 48_000.0) as usize;
    let p_cfg = ReverbFrameConfig::with_spatial(
        pd_48k,
        (1.0, 0.0),
        (0.0, 0.25, 0.0),
        ReverbMode::Plate,
        48_000.0,
    );
    let mut last_er_frame = 0usize;
    for n in 0..(reported_tail + 2_048) {
        let imp = if n == 0 { 1.0 } else { 0.0 };
        let (l, r) = plate.process_frame(imp, imp, p_cfg);
        if l.abs().max(r.abs()) > 1.0e-3 {
            last_er_frame = n;
        }
    }
    assert!(
        last_er_frame > pd_48k + 1_500 && last_er_frame < reported_tail,
        "Plate discrete ER outlived tail_samples_impl: last_er={last_er_frame}, tail={reported_tail}"
    );

    // 2. At 192 kHz, pre_delay=200 ms (38,400 frames) + size=2.0 ER (~12,416 frames = 50,816 < 65,536)
    // must be 100% exact without modulo wrapping or ER tap collapse.
    #[cfg(not(target_os = "none"))]
    {
        assert_eq!(PRE_DELAY_SIZE, 65_536);
        let sr_192 = 192_000.0_f32;
        let pd_192 = (200.0 * MS_TO_SECONDS * sr_192) as usize;
        assert_eq!(pd_192, 38_400);
        let mut rev = ReverbNode::default();
        rev.activate_impl(f64::from(sr_192), 256);
        rev.set_parameter_impl(PARAM_MODE, DataValue::Control(0.0));
        rev.set_parameter_impl(PARAM_MIX, DataValue::Control(1.0));
        rev.set_parameter_impl(PARAM_DECAY, DataValue::Control(0.0));
        rev.set_parameter_impl(PARAM_SIZE, DataValue::Control(2.0));
        rev.set_parameter_impl(PARAM_ER_LEVEL, DataValue::Control(1.0));
        rev.set_parameter_impl(PARAM_PRE_DELAY, DataValue::Control(200.0));

        let mut pool = crate::graph::AudioBufferPool::new();
        let ctx = crate::graph::ProcessContext::new(sr_192, 2, 0);
        let total_frames = 52_224usize;
        let blk_len = 256usize;
        let mut pre_peak = 0.0_f32;
        let mut er_peaks = 0usize;
        let mut last_er_192 = 0usize;
        for blk in 0..(total_frames / blk_len) {
            let mut in_buf = pool.get_audio_buffer_zeroed(blk_len, 2);
            if blk == 0 {
                in_buf.as_raw_mut()[0] = 1.0;
                in_buf.as_raw_mut()[1] = 1.0;
            }
            let batch = crate::graph::DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
            let mut out =
                crate::graph::GraphNode::process_buffer(&mut rev, batch, blk_len, &mut pool, &ctx);
            if let Some(ob) = out.take_audio(0, &mut pool) {
                for (i, pair) in ob.as_raw().as_chunks::<2>().0.iter().enumerate() {
                    let f = blk * blk_len + i;
                    let pk = pair[0].abs().max(pair[1].abs());
                    if f < pd_192 {
                        pre_peak = pre_peak.max(pk);
                    } else if pk > 0.05 {
                        er_peaks += 1;
                        last_er_192 = f;
                    }
                }
                pool.return_audio_buffer(ob);
            }
        }
        assert_eq!(
            pre_peak, 0.0,
            "192 kHz 200 ms pre-delay wrapped early before frame {pd_192}: pre_peak={pre_peak}"
        );
        assert!(
            er_peaks >= 12 && (50_750..=50_900).contains(&last_er_192),
            "192 kHz 200 ms + size=2.0 ER taps must land un-collapsed near 50,816: count={er_peaks}, last={last_er_192}"
        );

        // 3. Even at 384 kHz (200 ms = 76,800 > 65,535), pre-delay clamps to 65,535 without wrapping.
        let mut rev_384 = ReverbNode::default();
        rev_384.activate_impl(384_000.0, 256);
        rev_384.set_parameter_impl(PARAM_MIX, DataValue::Control(1.0));
        rev_384.set_parameter_impl(PARAM_PRE_DELAY, DataValue::Control(200.0));
        let ctx_384 = crate::graph::ProcessContext::new(384_000.0, 2, 0);
        let mut early_wrap_peak = 0.0_f32;
        for blk in 0..80 {
            let mut in_buf = pool.get_audio_buffer_zeroed(blk_len, 2);
            if blk == 0 {
                in_buf.as_raw_mut()[0] = 1.0;
                in_buf.as_raw_mut()[1] = 1.0;
            }
            let batch = crate::graph::DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
            let mut out = crate::graph::GraphNode::process_buffer(
                &mut rev_384,
                batch,
                blk_len,
                &mut pool,
                &ctx_384,
            );
            if let Some(ob) = out.take_audio(0, &mut pool) {
                for &s in ob.as_raw() {
                    early_wrap_peak = early_wrap_peak.max(s.abs());
                }
                pool.return_audio_buffer(ob);
            }
        }
        assert_eq!(
            early_wrap_peak, 0.0,
            "384 kHz 200 ms pre-delay modulo-wrapped into first 20,480 frames: {early_wrap_peak}"
        );
    }
}

#[test]
fn test_reverb_mix_to_zero_ramps_smoothly_and_smoothers_scale_with_sr() {
    const BLOCK: usize = 64;

    let mut node_44k = ReverbNode::default();
    node_44k.activate_impl(44_100.0, BLOCK);
    let mut node_192k = ReverbNode::default();
    node_192k.activate_impl(192_000.0, BLOCK);
    assert!(
        node_192k.mix_smoother.alpha < node_44k.mix_smoother.alpha * 0.30,
        "mix_smoother must retune for 192 kHz: 44k={}, 192k={}",
        node_44k.mix_smoother.alpha,
        node_192k.mix_smoother.alpha
    );
    assert!(node_192k.decay_smoother.alpha < node_44k.decay_smoother.alpha * 0.30);
    assert!(node_192k.damping_smoother.alpha < node_44k.damping_smoother.alpha * 0.30);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };
    let mut in0 = pool.get_audio_buffer_zeroed(BLOCK, 2);
    in0.as_raw_mut().fill(0.5);
    let out0 = node_44k.process_buffer(
        crate::graph::DataBatch::new(alloc::vec![DataValue::Audio(in0), DataValue::Control(1.0)]),
        BLOCK,
        &mut pool,
        &ctx,
    );
    out0.return_to_pool(&mut pool);
    assert!((node_44k.mix_smoother.current - 1.0).abs() < 1e-5);

    let mut in1 = pool.get_audio_buffer_zeroed(16, 2);
    in1.as_raw_mut().fill(0.5);
    let out1 = node_44k.process_buffer(
        crate::graph::DataBatch::new(alloc::vec![DataValue::Audio(in1), DataValue::Control(0.0)]),
        16,
        &mut pool,
        &ctx,
    );
    out1.return_to_pool(&mut pool);
    assert!(
        node_44k.mix_smoother.current > 0.5 && node_44k.mix_smoother.current < 1.0,
        "mix -> 0.0 must ramp smoothly without instant zero snap, got {}",
        node_44k.mix_smoother.current
    );
}

#[test]
fn test_spring_reverb_decay_scales_monotonically_above_0_85() {
    let fb_85 = super::modes::spring_feedback_amounts(0.85);
    let fb_99 = super::modes::spring_feedback_amounts(0.99);
    for s in 0..NUM_SPRINGS {
        assert!(
            fb_99[s] > fb_85[s] + 0.05,
            "Spring {s} feedback saturated above 0.85: fb_85={}, fb_99={}",
            fb_85[s],
            fb_99[s]
        );
    }

    let measure_late_energy = |decay: f32| -> f32 {
        let mut spring = SpringReverb::new();
        let mut energy = 0.0_f32;
        for n in 0..22_050 {
            let imp = if n == 0 { 1.0 } else { 0.0 };
            let (l, r) = spring.process(imp, imp, 0.5, 0.1, decay, 44_100.0);
            if n >= 11_025 {
                energy += l * l + r * r;
            }
        }
        energy
    };
    let e85 = measure_late_energy(0.85);
    let e99 = measure_late_energy(0.99);
    assert!(
        e99 > e85 * 2.0,
        "SpringReverb decay=0.99 must sustain much longer than 0.85: e85={e85}, e99={e99}"
    );
}

#[test]
fn test_sq_fx_plate_reverb_early_stereo_correlation_not_antiphase_and_nondegenerate_modes() {
    const SR_HZ: f32 = 48_000.0;
    const PRE_DELAY_MS: f32 = 14.0;
    const EARLY_WINDOW_MS: f32 = 50.0;
    const MIN_EARLY_CORR: f64 = -0.15;

    for (i, &si) in FDN_BASE_SIZES.iter().enumerate() {
        for (j, &sj) in FDN_BASE_SIZES.iter().enumerate().skip(i + 1) {
            for (k, &sk) in FDN_BASE_SIZES.iter().enumerate().skip(j + 1) {
                assert_ne!(
                    sj - si,
                    sk - sj,
                    "FDN_BASE_SIZES[{i},{j},{k}] = [{si}, {sj}, {sk}] forms a degenerate arithmetic progression",
                );
            }
        }
    }

    let mut plate = ReverbNode::default();
    plate.activate_impl(f64::from(SR_HZ), 256);
    plate.set_parameter_impl(PARAM_MODE, DataValue::Control(3.0));
    plate.set_parameter_impl(PARAM_MIX, DataValue::Control(1.0));
    plate.set_parameter_impl(PARAM_PRE_DELAY, DataValue::Control(PRE_DELAY_MS));
    plate.set_parameter_impl(PARAM_RT60, DataValue::Control(1.5));
    plate.set_parameter_impl(PARAM_DAMPING, DataValue::Control(0.3));
    plate.set_parameter_impl(PARAM_WIDTH, DataValue::Control(1.0));

    let pd_samples = (PRE_DELAY_MS * MS_TO_SECONDS * SR_HZ) as usize;
    let end_samples = pd_samples + ((EARLY_WINDOW_MS * MS_TO_SECONDS * SR_HZ) as usize);
    let cfg = ReverbFrameConfig::with_spatial(
        pd_samples,
        (1.0, 0.5),
        (1.5, 1.0, 0.0),
        ReverbMode::Plate,
        SR_HZ,
    );
    let (mut dot, mut el, mut er) = (0.0_f64, 0.0_f64, 0.0_f64);
    for n in 0..end_samples {
        let hit = if n < 32 {
            0.5 * libm::sinf((n as f32) * 0.43)
        } else {
            0.0
        };
        let (l, r) = plate.process_frame(hit, hit, cfg);
        if n >= pd_samples {
            let (lf, rf) = (f64::from(l), f64::from(r));
            dot += lf * rf;
            el += lf * lf;
            er += rf * rf;
        }
    }
    let early_corr = dot / libm::sqrt(el * er).max(1.0e-12);
    assert!(
        early_corr >= MIN_EARLY_CORR,
        "Plate reverb early stereo field is strongly anti-phase: early_corr={early_corr:+.4}"
    );
}
