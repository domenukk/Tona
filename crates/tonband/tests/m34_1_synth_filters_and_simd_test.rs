//! Synth filters and SIMD parity integration tests:
//! - `(A)` `DiodeLadderKernel` Stage-3 capacitive coupling, unity passband, `-24 dB/oct` slope, and `1 kHz` self-oscillation
//! - `(B)` `OscillatorVoice` `Diode`, `Korg35`, and `Korg35Hp` delegation without DC rail lockup or passband/resonance loss
//! - `(C)` `ZdfLadderKernel`, `ZdfLadderSimd8`, and `LadderFilterNode` headroom scaling, `DEFAULT_BASS_COMP`, `LowPass18`, and SIMD parity
//! - `(D)` `HighPassNode` / `LowPassNode` 2-stage `Q` non-squaring and `LiteSvf::set_svf` monotonic normalized resonance
//! - `(E)` `OscillatorVoice` continuous semitone `filter_env_amount` (`[-96, 96]`) and `1x` Hz scaling (`|x| > 96`)
//! - `(F)` `soft_clip_vec` division-free linear fast path and bit-accurate scalar parity

use core::f32::consts::TAU;

use tonband::{
    dsp::{
        filter::{FilterType, LiteSvf},
        filter_diode::{DiodeLadderCoeffs, DiodeLadderKernel},
        soft_clip,
        zdf_ladder::{DEFAULT_BASS_COMP, LadderMode, ZdfLadderCoeffs, ZdfLadderKernel},
    },
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        high_pass::{HighPassNode, LowPassNode},
        ladder_filter::LadderFilterNode,
        poly_synth::{
            PolySynthPatch,
            voice::Voice,
            voices::oscillator_voice::{OscillatorVoice, PolySynthFilterType},
        },
    },
};

const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const DB_SCALE: f32 = 20.0;
const CENTS_PER_OCTAVE: f32 = 1_200.0;
const MIN_ENERGY_FLOOR: f32 = 1.0e-12;
const DC_INPUT_LEVEL: f32 = 0.1;
const SMALL_SIGNAL_AMP: f32 = 0.05;
const PASSBAND_TOLERANCE_DB: f32 = 0.5;
const DIODE_SLOPE_TARGET_DB: f32 = -24.0;
const DIODE_SLOPE_TOLERANCE_DB: f32 = 1.5;
const MAX_SELF_OSC_CENTS_ERROR: f32 = 5.0;
const MIN_DIODE_ASYMMETRY_DIFF_DB: f64 = 8.0;
const SILENCE_DECAY_CEILING: f32 = 1.0e-4;
const KORG_PASSBAND_TOLERANCE_DB: f32 = 1.5;
const MIN_RESONANT_PROMINENCE_DB: f32 = 8.0;
const KORG_HP_STOPBAND_MIN_ATTEN_DB: f32 = 25.0;
const KORG_HP_MIN_BUMP_DB: f32 = 6.0;
const MINUS_3DBFS_AMP: f32 = 0.707_945_8;
const LADDER_PASSBAND_MAX_DROP_DB: f32 = 5.0;
const LP18_TARGET_SLOPE_DB: f32 = -18.0;
const LP18_SLOPE_TOLERANCE_DB: f32 = 2.0;
const SIMD_PARITY_MAX_ERR: f32 = 1.0e-4;
const CASCADED_Q4_MIN_GAIN_DB: f32 = 6.5;
const CASCADED_Q4_MAX_GAIN_DB: f32 = 12.5;
const BUTTERWORTH_CUTOFF_GAIN_DB: f32 = -3.010_3;
const BUTTERWORTH_CUTOFF_TOL_DB: f32 = 0.35;
const SVF_MAX_RES_MIN_GAIN_DB: f32 = 15.0;
const FILTER_ENV_SEMITONE_STEP_MAX_REL_JUMP: f32 = 0.005;
const HZ_ENV_TARGET_RATIO: f32 = 2.0;
const HZ_ENV_RATIO_TOL: f32 = 0.08;
const SOFT_CLIP_PARITY_TOL: f32 = 1.0e-5;

#[must_use]
fn linear_to_db(x: f32) -> f32 {
    DB_SCALE * x.max(MIN_ENERGY_FLOOR).log10()
}

#[must_use]
fn steady_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn goertzel_mag(buf: &[f32], target_hz: f32, sr: f32) -> f64 {
    let n_len = buf.len() as f64;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in buf.iter().enumerate() {
        let w = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (n_len - 1.0)).cos());
        let angle = core::f64::consts::TAU * f64::from(target_hz) * (i as f64) / f64::from(sr);
        re += f64::from(s) * w * angle.cos();
        im -= f64::from(s) * w * angle.sin();
    }
    re.hypot(im) / (n_len * 0.25)
}

#[must_use]
fn measure_zero_crossing_hz(samples: &[f32], sr: f32) -> f32 {
    let mut crossings = Vec::new();
    for i in 1..samples.len() {
        let y0 = samples[i - 1];
        let y1 = samples[i];
        if y0 <= 0.0 && y1 > 0.0 {
            let frac = -y0 / (y1 - y0).max(MIN_ENERGY_FLOOR);
            crossings.push(((i - 1) as f64) + f64::from(frac));
        }
    }
    if crossings.len() < 3 {
        return 0.0;
    }
    let span = crossings[crossings.len() - 1] - crossings[0];
    let periods = (crossings.len() - 1) as f64;
    (f64::from(sr) * periods / span) as f32
}

#[test]
fn test_m34_1a_diode_ladder_passband_unity_slope_and_self_oscillation() {
    let fc = 1_000.0_f32;
    let coeffs_48k = DiodeLadderCoeffs::from_normalized_resonance(fc, 0.0, 1.0, 0.0, SR_48K);

    // 1. DC unity gain within ±0.5 dB
    let mut dc_kernel = DiodeLadderKernel::new();
    let mut dc_last = 0.0_f32;
    for _ in 0..4_096 {
        dc_last = dc_kernel.process_sample(DC_INPUT_LEVEL, &coeffs_48k);
    }
    let dc_gain_db = linear_to_db(dc_last.abs() / DC_INPUT_LEVEL);
    assert!(
        dc_gain_db.abs() <= PASSBAND_TOLERANCE_DB,
        "M34.1(A): DiodeLadder DC gain must be 0.0 ± 0.5 dB, got {dc_gain_db:+.2} dB"
    );

    // 2. 50 Hz passband sine gain within ±0.5 dB
    let mut pb_kernel = DiodeLadderKernel::new();
    let mut pb_steady = Vec::with_capacity(6_144);
    for n in 0..8_192 {
        let x = SMALL_SIGNAL_AMP * (TAU * 50.0 * (n as f32) / SR_48K).sin();
        let y = pb_kernel.process_sample(x, &coeffs_48k);
        if n >= 2_048 {
            pb_steady.push(y);
        }
    }
    let expected_rms = SMALL_SIGNAL_AMP * core::f32::consts::FRAC_1_SQRT_2;
    let pb_gain_db = linear_to_db(steady_rms(&pb_steady) / expected_rms);
    assert!(
        pb_gain_db.abs() <= PASSBAND_TOLERANCE_DB,
        "M34.1(A): DiodeLadder 50 Hz passband gain must be 0.0 ± 0.5 dB, got {pb_gain_db:+.2} dB"
    );

    // 3. -24 dB/oct AC stopband slope between 4 kHz and 8 kHz at 96 kHz
    let coeffs_96k = DiodeLadderCoeffs::from_normalized_resonance(fc, 0.0, 1.0, 0.0, SR_96K);
    let measure_sine_ac_mag = |probe_hz: f32| -> f32 {
        let mut k = DiodeLadderKernel::new();
        let mut steady = Vec::with_capacity(6_144);
        for n in 0..8_192 {
            let x = SMALL_SIGNAL_AMP * (TAU * probe_hz * (n as f32) / SR_96K).sin();
            let y = k.process_sample(x, &coeffs_96k);
            if n >= 2_048 {
                steady.push(y);
            }
        }
        goertzel_mag(&steady, probe_hz, SR_96K) as f32
    };
    let slope_db = linear_to_db(measure_sine_ac_mag(8_000.0) / measure_sine_ac_mag(4_000.0));
    assert!(
        (slope_db - DIODE_SLOPE_TARGET_DB).abs() <= DIODE_SLOPE_TOLERANCE_DB,
        "M34.1(A): DiodeLadder stopband slope must be -24.0 ± 1.5 dB/oct, got {slope_db:+.2} dB/oct"
    );

    // 4. Self-oscillation at 1 kHz within ±5 cents + 2f0/3f0 diode asymmetry
    let osc_coeffs = DiodeLadderCoeffs::from_normalized_resonance(fc, 1.0, 1.0, 0.0, SR_96K);
    let mut osc_kernel = DiodeLadderKernel::new();
    osc_kernel.s1 = 0.2;
    let mut osc_steady = Vec::with_capacity(12_288);
    for n in 0..16_384 {
        let y = osc_kernel.process_sample(0.0, &osc_coeffs);
        if n >= 4_096 {
            osc_steady.push(y);
        }
    }
    let osc_hz = measure_zero_crossing_hz(&osc_steady, SR_96K);
    let cents_err = CENTS_PER_OCTAVE * (osc_hz / fc).max(MIN_ENERGY_FLOOR).log2().abs();
    assert!(
        osc_hz > 0.0 && cents_err <= MAX_SELF_OSC_CENTS_ERROR,
        "M34.1(A): DiodeLadder self-oscillation at 1 kHz must be within ±5 cents, got {osc_hz:.2} Hz ({cents_err:.2} cents)"
    );

    let mut d_asym = DiodeLadderKernel::new();
    let mut m_asym = ZdfLadderKernel::new();
    let d_c = DiodeLadderCoeffs::from_normalized_resonance(600.0, 0.85, 2.5, 0.0, SR_96K);
    let m_c = ZdfLadderCoeffs::from_normalized_resonance(600.0, 0.85, 2.5, 0.0, SR_96K);
    let mut d_buf = Vec::with_capacity(8_192);
    let mut m_buf = Vec::with_capacity(8_192);
    for n in 0..12_288 {
        let ph = (n as f32 * 110.0 / SR_96K).fract();
        let sym = f32::midpoint((TAU * ph).sin(), 0.33 * (TAU * 3.0 * ph).sin());
        let dy = d_asym.process_sample(sym, &d_c);
        let my = m_asym.process_sample(sym, &m_c, LadderMode::LowPass24);
        if n >= 4_096 {
            d_buf.push(dy);
            m_buf.push(my);
        }
    }
    let d_ratio_db = 20.0
        * (goertzel_mag(&d_buf, 220.0, SR_96K) / goertzel_mag(&d_buf, 330.0, SR_96K).max(1e-9))
            .log10();
    let m_ratio_db = 20.0
        * (goertzel_mag(&m_buf, 220.0, SR_96K).max(1e-9)
            / goertzel_mag(&m_buf, 330.0, SR_96K).max(1e-9))
        .log10();
    assert!(
        d_ratio_db - m_ratio_db >= MIN_DIODE_ASYMMETRY_DIFF_DB,
        "M34.1(A): Diode 2f0/3f0 asymmetry ({d_ratio_db:.2} dB) must exceed Moog ({m_ratio_db:.2} dB) by >= 8 dB"
    );
}

#[test]
fn test_m34_1b_oscillator_voice_diode_and_korg35_topologies() {
    let ctx = ProcessContext::new(SR_48K, 1, 0);

    // 1. Diode in OscillatorVoice must NOT lock up to +0.7077 DC rail on silence for fc < 4.5 kHz
    for &fc in &[200.0_f32, 800.0, 2_000.0, 4_000.0] {
        let mut voice = OscillatorVoice::new(PolySynthPatch::Sine, 220.0, 1.0, SR_48K);
        voice.filter_type = PolySynthFilterType::Diode;
        voice.cutoff = fc / 1.06;
        voice.resonance = 0.85;
        voice.filter_keytrack = 0.0;
        voice.vel_mod.cutoff_offset_st = 0.0;
        voice.attack = 0.0002;
        voice.sustain = 1.0;
        voice.envelope.set_params(0.0002, 0.1, 1.0, 0.1, SR_48K);
        voice.envelope.trigger();

        let mut excite = [0.0_f32; 64];
        voice.process(&mut excite, 0, &ctx, 0);

        // Freeze Sine oscillator at phase=0.0 -> exact 0.0 input into voice filter while amp stays 1.0
        voice.phase = 0.0;
        voice.cont_phase = 0;
        voice.phase_inc = 0.0;
        voice.base_phase_inc = 0.0;
        voice.target_phase_inc = 0.0;
        let mut silent_tail = vec![0.0_f32; 24_576];
        voice.process(&mut silent_tail, 64, &ctx, 0);
        let tail_peak = silent_tail[22_528..]
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            tail_peak < SILENCE_DECAY_CEILING,
            "M34.1(B): OscillatorVoice Diode at fc={fc} Hz locked up on silence: tail_peak={tail_peak}"
        );
    }

    // 2. Korg35 LP unity passband + strong harmonic resonant peak on Saw via Voice::process
    let render_voice = |patch: PolySynthPatch,
                        topo: PolySynthFilterType,
                        fc: f32,
                        res: f32,
                        f0: f32|
     -> Vec<f32> {
        let mut v = OscillatorVoice::new(patch, f0, 1.0, SR_48K);
        v.filter_type = topo;
        v.cutoff = fc / 1.06;
        v.resonance = res;
        v.filter_keytrack = 0.0;
        v.vel_mod.cutoff_offset_st = 0.0;
        v.vel_mod.amp_gain = 1.0;
        v.attack = 0.0002;
        v.sustain = 1.0;
        v.envelope.set_params(0.0002, 0.1, 1.0, 0.1, SR_48K);
        v.envelope.trigger();
        let mut out = vec![0.0_f32; 8_192];
        v.process(&mut out, 0, &ctx, 0);
        out[2_048..].to_vec()
    };
    let svf_ref_rms = steady_rms(&render_voice(
        PolySynthPatch::Sine,
        PolySynthFilterType::SvfLp,
        12_000.0,
        0.0,
        100.0,
    ));
    let korg_pb_rms = steady_rms(&render_voice(
        PolySynthPatch::Sine,
        PolySynthFilterType::Korg35,
        1_200.0,
        0.0,
        100.0,
    ));
    let korg_pb_db = linear_to_db(korg_pb_rms / svf_ref_rms);
    assert!(
        korg_pb_db.abs() <= KORG_PASSBAND_TOLERANCE_DB,
        "M34.1(B): Voice Korg35 passband gain must be 0.0 ± 1.5 dB vs SvfLp reference, got {korg_pb_db:+.2} dB"
    );
    let saw_korg_flat = render_voice(
        PolySynthPatch::Saw,
        PolySynthFilterType::Korg35,
        1_200.0,
        0.0,
        100.0,
    );
    let saw_korg_res = render_voice(
        PolySynthPatch::Saw,
        PolySynthFilterType::Korg35,
        1_200.0,
        0.88,
        100.0,
    );
    let korg_fc_boost_db = linear_to_db(
        (goertzel_mag(&saw_korg_res, 1_200.0, SR_48K)
            / goertzel_mag(&saw_korg_flat, 1_200.0, SR_48K)) as f32,
    );
    assert!(
        korg_fc_boost_db >= MIN_RESONANT_PROMINENCE_DB,
        "M34.1(B): Voice Korg35 at res=0.88 must boost fc harmonic by >= +8 dB over res=0, got {korg_fc_boost_db:+.2} dB"
    );

    // 3. Korg35Hp stopband attenuation, cutoff resonant bump, geo_drive & clean reset
    let hp_stop = steady_rms(&render_voice(
        PolySynthPatch::Sine,
        PolySynthFilterType::Korg35Hp,
        1_000.0,
        0.85,
        100.0,
    ));
    assert!(
        linear_to_db(svf_ref_rms / hp_stop) >= KORG_HP_STOPBAND_MIN_ATTEN_DB,
        "M34.1(B): Voice Korg35Hp must attenuate 100 Hz by >= 25 dB"
    );
    let saw_hp_flat = render_voice(
        PolySynthPatch::Saw,
        PolySynthFilterType::Korg35Hp,
        1_000.0,
        0.0,
        250.0,
    );
    let saw_hp_res = render_voice(
        PolySynthPatch::Saw,
        PolySynthFilterType::Korg35Hp,
        1_000.0,
        0.85,
        250.0,
    );
    let hp_bump_db = linear_to_db(
        (goertzel_mag(&saw_hp_res, 1_000.0, SR_48K) / goertzel_mag(&saw_hp_flat, 1_000.0, SR_48K))
            as f32,
    );
    assert!(
        hp_bump_db >= KORG_HP_MIN_BUMP_DB,
        "M34.1(B): Voice Korg35Hp must exhibit >= +6 dB resonant bump at fc, got {hp_bump_db:+.2} dB"
    );
    let mut driven = OscillatorVoice::new(PolySynthPatch::Saw, 110.0, 1.0, SR_48K);
    driven.filter_type = PolySynthFilterType::Diode;
    driven.timbre = 1.0;
    driven.timbre_smoother.reset(1.0);
    let mut drv_buf = [0.0_f32; 256];
    driven.process(&mut drv_buf, 0, &ctx, 0);
    assert!(drv_buf.iter().all(|s| s.is_finite()) && steady_rms(&drv_buf) > 0.01);
    driven.svf_state.reset();
}

#[test]
fn test_m34_1c_zdf_ladder_drive_headroom_bass_comp_lp18_and_simd8_parity() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    // 1. -3 dBFS synth sawtooth with drive=2.5, res=0.85 preserves >= +8 dB resonant peak prominence
    let fc = 1_000.0_f32;
    let f0 = 100.0_f32;
    let coeffs =
        ZdfLadderCoeffs::from_normalized_resonance(fc, 0.85, 2.5, DEFAULT_BASS_COMP, SR_48K);
    let mut kernel = ZdfLadderKernel::new();
    let mut in_steady = Vec::with_capacity(12_288);
    let mut out_steady = Vec::with_capacity(12_288);
    for n in 0..16_384 {
        let phase = ((n as f32) * f0 / SR_48K).fract();
        let x = MINUS_3DBFS_AMP * (2.0 * phase - 1.0);
        let y = kernel.process_sample(x, &coeffs, LadderMode::LowPass24);
        if n >= 4_096 {
            in_steady.push(x);
            out_steady.push(y);
        }
    }
    let gain_f0_db = 20.0
        * (goertzel_mag(&out_steady, f0, SR_48K) / goertzel_mag(&in_steady, f0, SR_48K)).log10();
    let gain_fc_db = 20.0
        * (goertzel_mag(&out_steady, fc, SR_48K) / goertzel_mag(&in_steady, fc, SR_48K)).log10();
    let prom_db = (gain_fc_db - gain_f0_db) as f32;
    assert!(
        prom_db >= MIN_RESONANT_PROMINENCE_DB,
        "M34.1(C): Driven -3 dBFS sawtooth at res=0.85, drive=2.5 must preserve >= +8 dB resonant prominence, got {prom_db:+.2} dB"
    );

    // 2. LadderFilterNode defaults bass_comp to DEFAULT_BASS_COMP (0.5) and exposes parameter
    let mut node = LadderFilterNode::default();
    assert!(
        (node.bass_comp - DEFAULT_BASS_COMP).abs() < 1.0e-6,
        "M34.1(C): LadderFilterNode::default().bass_comp must equal DEFAULT_BASS_COMP ({DEFAULT_BASS_COMP}), got {}",
        node.bass_comp
    );
    node.set_parameter("bass_comp", DataValue::Control(0.75));
    assert_eq!(
        node.get_parameter("bass_comp"),
        Some(DataValue::Control(0.75))
    );
    node.set_parameter("bass_comp", DataValue::Control(DEFAULT_BASS_COMP));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, 1, 0);
    let frames = 4_096usize;
    let run_ladder_node =
        |ftype: f32, res: f32, probe_hz: f32, pool: &mut AudioBufferPool| -> f32 {
            let mut n = LadderFilterNode::default();
            n.activate_impl(f64::from(SR_48K), frames);
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            for i in 0..frames {
                in_buf.as_raw_mut()[i] =
                    SMALL_SIGNAL_AMP * (TAU * probe_hz * (i as f32) / SR_48K).sin();
            }
            let mut batch = pool.get_data_batch(7);
            batch.truncate(0);
            batch.push(DataValue::Audio(in_buf));
            batch.push(DataValue::None);
            batch.push(DataValue::Control(1_000.0));
            batch.push(DataValue::Control(res));
            batch.push(DataValue::Control(0.0));
            batch.push(DataValue::Control(1.0));
            batch.push(DataValue::Control(ftype));
            let out = n.process_buffer(batch, frames, pool, &ctx);
            let rms = steady_rms(&out[0].as_audio().expect("audio").as_raw()[1_024..]);
            out.return_to_pool(pool);
            rms
        };
    let in_rms = SMALL_SIGNAL_AMP * core::f32::consts::FRAC_1_SQRT_2;
    let pb_drop_db = linear_to_db(in_rms / run_ladder_node(0.0, 3.6, 80.0, &mut pool));
    assert!(
        pb_drop_db < LADDER_PASSBAND_MAX_DROP_DB,
        "M34.1(C): Default bass_comp=0.5 must keep high-resonance passband drop < 5 dB (was 13.25 dB), got {pb_drop_db:.2} dB"
    );

    // 3. filter_type = 5.0 (LowPass18) is reachable and yields -18 ± 2 dB/oct stopband slope
    let rms_4k = run_ladder_node(5.0, 0.0, 4_000.0, &mut pool);
    let rms_8k = run_ladder_node(5.0, 0.0, 8_000.0, &mut pool);
    let lp18_slope_db = linear_to_db(rms_8k / rms_4k);
    assert!(
        (lp18_slope_db - LP18_TARGET_SLOPE_DB).abs() <= LP18_SLOPE_TOLERANCE_DB,
        "M34.1(C): LadderFilterNode filter_type=5.0 (LowPass18) slope must be -18 ± 2 dB/oct, got {lp18_slope_db:+.2} dB/oct"
    );

    // 4. Scalar vs SIMD8 parity across all 6 modes (0..=5)
    #[cfg(feature = "simd")]
    {
        use tonband::dsp::zdf_ladder::ZdfLadderSimd8;
        use wide::f32x8;
        for mode_idx in 0..=5usize {
            let mode = LadderMode::from_index(mode_idx);
            let mut ks = ZdfLadderKernel::new();
            let mut k8 = ZdfLadderSimd8::new();
            let mut max_err = 0.0_f32;
            for i in 0..512 {
                let x = 0.6 * (TAU * 330.0 * (i as f32) / SR_48K).sin();
                let ys = ks.process_sample(x, &coeffs, mode);
                let y8: [f32; 8] = k8.process_sample(f32x8::splat(x), &coeffs, mode).into();
                max_err = max_err.max((ys - y8[0]).abs());
            }
            assert!(
                max_err < SIMD_PARITY_MAX_ERR,
                "M34.1(C): ZdfLadderSimd8 vs scalar max_err={max_err} exceeded {SIMD_PARITY_MAX_ERR} on {mode:?}"
            );
        }
    }
    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_m34_1d_cascaded_highpass_lowpass_q_and_lite_svf_monotonic_resonance() {
    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        sample_rate: f64::from(SR_48K),
        channels: 2,
        ..ProcessContext::default()
    };
    let frames = 4_096usize;
    let fc = 1_000.0_f32;
    let in_rms = SMALL_SIGNAL_AMP * core::f32::consts::FRAC_1_SQRT_2;

    let mut hp_in = pool.get_audio_buffer(frames, 2);
    let mut lp_in = pool.get_audio_buffer(frames, 2);
    for i in 0..frames {
        let s = SMALL_SIGNAL_AMP * (TAU * fc * (i as f32) / SR_48K).sin();
        hp_in.as_raw_mut()[i * 2] = s;
        hp_in.as_raw_mut()[i * 2 + 1] = s;
        lp_in.as_raw_mut()[i * 2] = s;
        lp_in.as_raw_mut()[i * 2 + 1] = s;
    }

    let mut hpf = HighPassNode::default();
    let hp_out = hpf.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(hp_in),
            DataValue::Control(fc),
            DataValue::Control(4.0),
            DataValue::Control(24.0),
            DataValue::Control(0.0),
        ]),
        frames,
        &mut pool,
        &ctx,
    );
    let hp_left: Vec<f32> = hp_out[0]
        .as_audio()
        .expect("hp audio")
        .as_raw()
        .as_chunks::<2>()
        .0
        .iter()
        .skip(1_024)
        .map(|c| c[0])
        .collect();
    hp_out.return_to_pool(&mut pool);
    let hp_fc_gain_db = linear_to_db(steady_rms(&hp_left) / in_rms);
    assert!(
        (CASCADED_Q4_MIN_GAIN_DB..=CASCADED_Q4_MAX_GAIN_DB).contains(&hp_fc_gain_db),
        "M34.1(D): 24 dB/oct HighPassNode Q=4 gain at fc must be in [6.5, 12.5] dB (not +24 dB Q^2 spike), got {hp_fc_gain_db:+.2} dB"
    );

    let mut lpf = LowPassNode::default();
    let lp_out = lpf.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(lp_in),
            DataValue::Control(fc),
            DataValue::Control(4.0),
            DataValue::Control(24.0),
            DataValue::Control(0.0),
        ]),
        frames,
        &mut pool,
        &ctx,
    );
    let lp_left: Vec<f32> = lp_out[0]
        .as_audio()
        .expect("lp audio")
        .as_raw()
        .as_chunks::<2>()
        .0
        .iter()
        .skip(1_024)
        .map(|c| c[0])
        .collect();
    lp_out.return_to_pool(&mut pool);
    let lp_fc_gain_db = linear_to_db(steady_rms(&lp_left) / in_rms);
    assert!(
        (CASCADED_Q4_MIN_GAIN_DB..=CASCADED_Q4_MAX_GAIN_DB).contains(&lp_fc_gain_db),
        "M34.1(D): 24 dB/oct LowPassNode Q=4 gain at fc must be in [6.5, 12.5] dB (not +24 dB Q^2 spike), got {lp_fc_gain_db:+.2} dB"
    );

    // LiteSvf::set_svf normalized resonance [0.0, 1.0] must map monotonically via resonance_to_svf_q
    let measure_svf_fc_db = |res: f32| -> f32 {
        let mut svf = LiteSvf::default();
        svf.set_svf(fc, res, FilterType::Lowpass, SR_48K);
        let mut steady = Vec::with_capacity(3_072);
        for i in 0..4_096 {
            let s = SMALL_SIGNAL_AMP * (TAU * fc * (i as f32) / SR_48K).sin();
            let y = svf.process(s);
            if i >= 1_024 {
                steady.push(y);
            }
        }
        linear_to_db(steady_rms(&steady) / in_rms)
    };
    let g0 = measure_svf_fc_db(0.0);
    assert!(
        (g0 - BUTTERWORTH_CUTOFF_GAIN_DB).abs() <= BUTTERWORTH_CUTOFF_TOL_DB,
        "M34.1(D): LiteSvf at res=0.0 must be Butterworth (-3.01 dB at fc), got {g0:+.2} dB"
    );
    let mut prev_db = g0;
    for &res in &[0.05_f32, 0.1, 0.25, 0.5, 0.75, 1.0] {
        let g_db = measure_svf_fc_db(res);
        assert!(
            g_db > prev_db,
            "M34.1(D): LiteSvf gain at fc must rise monotonically with normalized res: res={res} gave {g_db:+.2} dB <= {prev_db:+.2} dB"
        );
        prev_db = g_db;
    }
    assert!(
        prev_db >= SVF_MAX_RES_MIN_GAIN_DB,
        "M34.1(D): LiteSvf at res=1.0 must reach >= +15 dB resonant peak at fc, got {prev_db:+.2} dB"
    );

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_m34_1e_polysynth_continuous_filter_env_amount_and_hz_scaling() {
    let mut voice = OscillatorVoice::new(PolySynthPatch::Saw, 261.625_55, 1.0, SR_48K);
    voice.cutoff = 500.0;
    voice.filter_keytrack = 0.0;
    voice.vel_mod.cutoff_offset_st = 0.0;
    voice.vel_mod.filter_env_scale = 1.0 / 1.10; // makes vel_env_scale == 1.0 at velocity = 1.0
    voice.filter_envelope.current_level = 1.0;

    // 1. Strictly monotonic and continuous across 0..=96 semitones (specifically across 2.0!)
    let mut prev_fc = 0.0_f32;
    for &amt in &[
        0.0_f32, 0.5, 1.0, 1.5, 1.99, 2.00, 2.01, 2.5, 6.0, 12.0, 24.0, 48.0,
    ] {
        voice.filter_env_amount = amt;
        let fc = voice.current_effective_cutoff(0.1);
        assert!(
            fc > prev_fc,
            "M34.1(E): Effective cutoff must increase strictly monotonically across semitone filter_env_amount: amt={amt} gave {fc} <= {prev_fc}"
        );
        prev_fc = fc;
    }

    voice.filter_env_amount = 2.00;
    let fc_at_2_00 = voice.current_effective_cutoff(0.1);
    voice.filter_env_amount = 2.01;
    let fc_at_2_01 = voice.current_effective_cutoff(0.1);
    let rel_jump = (fc_at_2_01 - fc_at_2_00).abs() / fc_at_2_00;
    assert!(
        rel_jump < FILTER_ENV_SEMITONE_STEP_MAX_REL_JUMP,
        "M34.1(E): Discontinuity across filter_env_amount=2.0! fc(2.00)={fc_at_2_00:.2} Hz vs fc(2.01)={fc_at_2_01:.2} Hz (rel_jump={rel_jump:.4})"
    );

    // 2. Hz branch (|filter_env_amount| > 96.0) scales by 1x Delta_Hz, not 4x Delta_Hz
    voice.cutoff = 1_000.0;
    voice.filter_env_amount = 0.0;
    let fc_base = voice.current_effective_cutoff(0.1);
    voice.filter_env_amount = 1_000.0;
    let fc_plus_1k = voice.current_effective_cutoff(0.1);
    let hz_ratio = fc_plus_1k / fc_base;
    assert!(
        (hz_ratio - HZ_ENV_TARGET_RATIO).abs() <= HZ_ENV_RATIO_TOL,
        "M34.1(E): +1000 Hz filter_env_amount on 1000 Hz base cutoff (vel_env_scale=1.0) must give ~2.0x cutoff (not 5.0x), got ratio={hz_ratio:.3}"
    );
}

#[cfg(feature = "simd")]
#[test]
fn test_m34_1f_soft_clip_vec_linear_identity_and_scalar_parity() {
    use tonband::dsp::soft_clip_vec;
    use wide::f32x8;

    // 1. All lanes inside [-0.9, 0.9] (including tiny normal floats < 1e-30 and ±0.0) return bit-exact x
    let linear_lanes = [-0.9_f32, -0.5, -1.0e-32, -0.0, 0.0, 1.0e-32, 0.42, 0.9];
    let out_lin: [f32; 8] = soft_clip_vec(f32x8::from_array(linear_lanes)).into();
    for (lane, (&got, &exp)) in out_lin.iter().zip(linear_lanes.iter()).enumerate() {
        assert_eq!(
            got.to_bits(),
            exp.to_bits(),
            "M34.1(F): Linear fast path lane {lane} must be bit-identical: got {got:e} ({:#010x}) vs expected {exp:e} ({:#010x})",
            got.to_bits(),
            exp.to_bits()
        );
    }

    // 2. Mixed linear + peak saturating blocks match scalar soft_clip within 1e-5 (and analytic within 1e-6)
    let mixed_blocks = [
        [-50.0_f32, -5.0, -1.25, -0.91, -1.0e-32, 0.85, 0.95, 12.0],
        [-200.0_f32, -0.9, -0.001, 0.0, 0.9, 1.0, 2.5, 100.0],
    ];
    for blk in &mixed_blocks {
        let vec_out: [f32; 8] = soft_clip_vec(f32x8::from_array(*blk)).into();
        for (lane, (&x, &y_vec)) in blk.iter().zip(vec_out.iter()).enumerate() {
            let y_scalar = soft_clip(x);
            let diff_scalar = (y_vec - y_scalar).abs();
            assert!(
                diff_scalar <= SOFT_CLIP_PARITY_TOL,
                "M34.1(F): soft_clip_vec({x}) lane {lane} = {y_vec} diverged from scalar {y_scalar} by {diff_scalar:e}"
            );
            let analytic = if x.abs() <= 0.9 {
                x
            } else {
                let over = x.abs() - 0.9;
                let mag = 0.9 + 0.1 * over / (0.1 + over);
                if x < 0.0 { -mag } else { mag }
            };
            assert!(
                (y_vec - analytic).abs() <= 1.0e-6,
                "M34.1(F): soft_clip_vec({x}) lane {lane} = {y_vec} diverged from analytic {analytic}"
            );
        }
    }
}
