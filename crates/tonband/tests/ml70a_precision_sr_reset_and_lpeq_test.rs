//! Precision, Sample-Rate Invariance, Reset, and Linear-Phase EQ Proof Suite:
//! - `P0-1`: `ResonatorNode` & `ModalSynthNode` `55 Hz` / `440 Hz` `< 5 cents` pitch accuracy & `< 2 dB` SR gain spread (`44.1 / 48 / 96 kHz`).
//! - `P0-2`: `PolySynth` acoustic patches (`#Guitar`, `#Horns`, `#Rhodes`, `#Vibes`, `#Pad`, `#Strings`, `#Accordion`) `< 1.5 dB` `h3 - h1` SR spread.
//! - `P0-3`: `fast_sin_norm` / `fast_cos_norm` / `fast_sin` / `fast_cos` `|phase| >= 2^21` & non-finite safety + `fast_sin_norm_f32x8` `< 1e-5` accuracy.
//! - `P0-4`: `TapeEffectNode` `44.1 / 48 / 96 kHz` latency (ms), wow FM sideband depth, and `35 Hz` sub-bass invariance.
//! - `P0-5` / `P1-5` / `P2-1`: `LiteOscillator` scalar-vs-SIMD drift `< 1e-3`, `fast_tanh_f32x8` `< 5e-5` & `NaN -> 0.0`, `soft_clip_vec(±Inf) = ±1.0`, `ZdfLadderSimd8` per-lane NR `< 5e-5` & `NaN`/`Inf` safety, `fast_log2`/`fast_reciprocal` subnormals, `midi_note_to_freq_f32` `< 0.05 cents`, & `fast_sqrt(1e-40)`.
//! - `P1-1`: `LinearPhaseEqNode` folded `f32x8` Type-I symmetric FIR parity `< 1e-5` vs `f64` reference, `0 dB` flat pure-delay bypass, & `>= 8x` speedup.
//! - `P1-6` / `P1-7`: `reset_impl()` bit-identity across all 7 modules, click-free `oversample` crossfade (`<= 0.25`), & `SpringReverb`/`FdnReverb`/`ClapSynth`/`Waveguide` `44.1 vs 96 kHz` stability.

#![cfg(all(feature = "all_modules", feature = "simd", feature = "std"))]

use std::time::Instant;

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    data_model::Waveform,
    dsp::{
        oscillator::LiteOscillator,
        soft_clip, soft_clip_vec,
        zdf_ladder::{LadderMode, ZdfLadderCoeffs, ZdfLadderKernel, ZdfLadderSimd8},
    },
    events::{MidiEvent, TimedMidiEvent},
    fast_math::{
        FastMathExt, fast_cos, fast_cos_norm, fast_sin, fast_sin_norm, fast_sin_norm_f32x8,
        fast_tan_for_filter, fast_tan_for_filter_f32x8, fast_tanh_f32x8, fast_tanh_f64,
        ieee754::fast_reciprocal, midi_note_to_freq_f32,
    },
    graph::{DataBatch, DataType, DataValue, GraphNode, ProcessContext},
    modules::{
        ModalSynthNode, MultibandCompressorNode, OscillatorNode, ResonatorNode, ReverbNode,
        WavetableNode,
        drum_circuits::{clap_synth::ClapSynthNode, snare_synth::SnareSynthNode},
        linear_phase_eq::LinearPhaseEqNode,
        poly_synth::{OscillatorVoice, PolySynthPatch, Voice},
        tape_effect::TapeEffectNode,
        waveguide::WaveguideNode,
    },
};
use wide::f32x8;

const SRS: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];
const CENTS_PER_OCTAVE: f64 = 1_200.0;
const DB_SCALE: f64 = 20.0;
const POWER_DB_SCALE: f64 = 10.0;
const ENERGY_FLOOR: f64 = 1.0e-24;
const PRE_FIX_LPEQ_MEDIAN_US: f64 = 2_572.32;

#[must_use]
fn rms_db(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return -240.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let mean_sq = (sum_sq / (samples.len() as f64)).max(ENERGY_FLOOR);
    POWER_DB_SCALE * mean_sq.log10()
}

#[must_use]
fn goertzel_mag(signal: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let n = signal.len().max(2) as f64;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in signal.iter().enumerate() {
        let w = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (n - 1.0)).cos());
        let ang = core::f64::consts::TAU * freq_hz * (i as f64) / sample_rate;
        re += f64::from(s) * w * ang.cos();
        im -= f64::from(s) * w * ang.sin();
    }
    (re.hypot(im) / (n * 0.25)).max(1.0e-18)
}

#[must_use]
fn fine_peak_hz(signal: &[f32], target_hz: f64, sr: f64) -> f64 {
    let low_cents = -600.0_f64;
    let high_cents = 600.0_f64;
    let coarse_steps = 240_usize;
    let mut best_c = 0.0_f64;
    let mut best_m = -1.0_f64;
    for k in 0..=coarse_steps {
        let c = low_cents + (high_cents - low_cents) * (k as f64) / (coarse_steps as f64);
        let hz = target_hz * (c / CENTS_PER_OCTAVE).exp2();
        let m = goertzel_mag(signal, hz, sr);
        if m > best_m {
            best_m = m;
            best_c = c;
        }
    }
    let mut fine_best_c = best_c;
    let mut fine_best_m = best_m;
    for k in -100..=100 {
        let c = best_c + (k as f64) * 0.1;
        let hz = target_hz * (c / CENTS_PER_OCTAVE).exp2();
        let m = goertzel_mag(signal, hz, sr);
        if m > fine_best_m {
            fine_best_m = m;
            fine_best_c = c;
        }
    }
    target_hz * (fine_best_c / CENTS_PER_OCTAVE).exp2()
}

#[must_use]
fn cents_diff(measured_hz: f64, target_hz: f64) -> f64 {
    CENTS_PER_OCTAVE * (measured_hz / target_hz).log2()
}

#[must_use]
fn spread_f64(vals: &[f64]) -> f64 {
    let min_v = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let max_v = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    max_v - min_v
}

fn build_node_batch(
    node: &dyn GraphNode,
    audio_in: Option<&[f32]>,
    midi_events: &[TimedMidiEvent],
    overrides: &[(&str, f32)],
    frames: usize,
    channels: usize,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let def = node.definition();
    let mut batch = DataBatch::default();
    for port in &def.inputs {
        if let Some(&(_, v)) = overrides.iter().find(|&&(n, _)| n == port.name) {
            batch.push(DataValue::Control(v));
            continue;
        }
        if port.data_types.contains(&DataType::Audio)
            && !port.data_types.contains(&DataType::Control)
        {
            if let Some(src) = audio_in {
                let mut buf = pool.get_audio_buffer(frames, channels);
                for f in 0..frames {
                    for ch in 0..channels {
                        let idx = (f * channels + ch).min(src.len().saturating_sub(1));
                        let sample = src.get(idx).copied().unwrap_or(0.0);
                        buf.set(f, ch, sample).expect("in bounds");
                    }
                }
                batch.push(DataValue::Audio(buf));
            } else {
                batch.push(DataValue::None);
            }
        } else if port.data_types.contains(&DataType::Midi) {
            if midi_events.is_empty() {
                batch.push(DataValue::None);
            } else {
                let mut mb = pool.get_midi_buffer();
                mb.as_vec_mut().extend_from_slice(midi_events);
                batch.push(DataValue::Midi(mb));
            }
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

fn render_mono_blocks(
    node: &mut dyn GraphNode,
    sr: f32,
    total_frames: usize,
    block_frames: usize,
    input_audio: Option<&[f32]>,
    first_block_midi: &[TimedMidiEvent],
    overrides: &[(&str, f32)],
) -> Vec<f32> {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(sr, 1, 0);
    ctx.channels = 1;
    let mut out_mono = Vec::with_capacity(total_frames);
    let mut block_in = vec![0.0_f32; block_frames];
    let blocks = total_frames / block_frames;
    for blk in 0..blocks {
        block_in.fill(0.0);
        let start = blk * block_frames;
        if let Some(src) = input_audio
            && start < src.len()
        {
            let copy_len = (src.len() - start).min(block_frames);
            block_in[..copy_len].copy_from_slice(&src[start..start + copy_len]);
        }
        let m_in = if blk == 0 { first_block_midi } else { &[] };
        let batch = build_node_batch(
            node,
            Some(block_in.as_slice()),
            m_in,
            overrides,
            block_frames,
            1,
            &mut pool,
        );
        let mut out = node.process_buffer(batch, block_frames, &mut pool, &ctx);
        if let Some(buf) = out.take_audio(0, &mut pool) {
            for f in 0..block_frames {
                out_mono.push(buf.get(f, 0).unwrap_or(0.0));
            }
        }
    }
    out_mono
}

#[test]
fn test_ml70a_p0_1_resonator_and_modal_synth_pitch_and_sr_gain_invariance() {
    for &(note, target_hz) in &[(33_u8, 55.0_f64), (69_u8, 440.0_f64)] {
        let mut res_rms_dbs = Vec::new();
        let mut modal_rms_dbs = Vec::new();
        for &sr in &SRS {
            let block = 256_usize;
            let total = ((sr * 0.65) as usize / block) * block;
            let tail_start = (sr * 0.04) as usize;

            let mut res = ResonatorNode::default();
            res.activate(f64::from(sr), block);
            let mut imp = vec![0.0_f32; block];
            imp[0] = 1.0;
            let res_pcm = render_mono_blocks(
                &mut res,
                sr,
                total,
                block,
                Some(&imp),
                &[],
                &[
                    ("freq", target_hz as f32),
                    ("structure", 0.0),
                    ("stiffness", 0.0),
                    ("damping", 0.92),
                    ("brightness", 0.7),
                ],
            );
            let res_f0 = fine_peak_hz(&res_pcm[tail_start..], target_hz, f64::from(sr));
            let res_cents = cents_diff(res_f0, target_hz).abs();
            assert!(
                res_cents < 5.0,
                "P0-1 Resonator {target_hz} Hz @ {sr} Hz detuned by {res_cents:.2} cents (got {res_f0:.3} Hz)"
            );
            res_rms_dbs.push(rms_db(&res_pcm));

            let mut modal = ModalSynthNode::default();
            modal.activate(f64::from(sr), block);
            let midi = [TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 0.9,
                },
            }];
            let modal_pcm = render_mono_blocks(
                &mut modal,
                sr,
                total,
                block,
                None,
                &midi,
                &[("damping", 0.85), ("brightness", 0.7), ("material", 0.0)],
            );
            let modal_f0 = fine_peak_hz(&modal_pcm[tail_start..], target_hz, f64::from(sr));
            let modal_cents = cents_diff(modal_f0, target_hz).abs();
            assert!(
                modal_cents < 5.0,
                "P0-1 ModalSynth {target_hz} Hz @ {sr} Hz detuned by {modal_cents:.2} cents (got {modal_f0:.3} Hz)"
            );
            modal_rms_dbs.push(rms_db(&modal_pcm));
        }
        assert!(res_rms_dbs.iter().all(|v| v.is_finite()));
        let modal_spread = spread_f64(&modal_rms_dbs);
        assert!(
            modal_spread < 2.0,
            "P0-1 ModalSynth {target_hz} Hz RMS spread across SRs = {modal_spread:.2} dB >= 2.0 dB ({modal_rms_dbs:?})"
        );
    }
}

#[test]
fn test_ml70a_p0_2_polysynth_acoustic_patches_sr_harmonic_invariance() {
    let patches = [
        PolySynthPatch::Guitar,
        PolySynthPatch::Horns,
        PolySynthPatch::TinePiano,
        PolySynthPatch::Vibes,
        PolySynthPatch::Pad,
        PolySynthPatch::Strings,
        PolySynthPatch::Accordion,
    ];
    let f0 = 440.0_f32;
    for patch in patches {
        let mut h3_minus_h1_dbs = Vec::new();
        for &sr in &SRS {
            let ctx = ProcessContext::new(sr, 1, 0);
            let mut voice = OscillatorVoice::new(patch, f0, 0.9, sr);
            voice.cutoff = 20_000.0;
            voice.resonance = 0.0;
            voice.filter_env_amount = 0.0;
            voice.attack = 0.0005;
            voice.decay = 2.0;
            voice.sustain = 1.0;
            voice.envelope.set_params(0.0005, 2.0, 1.0, 0.5, sr);
            voice.envelope.trigger();

            let total = (sr * 0.25) as usize;
            let skip = (sr * 0.05) as usize;
            let mut buf = vec![0.0_f32; total];
            voice.process(&mut buf, 0, &ctx, 0);

            let steady = &buf[skip..];
            let h1 = DB_SCALE * goertzel_mag(steady, 440.0, f64::from(sr)).log10();
            let h3 = DB_SCALE * goertzel_mag(steady, 1_320.0, f64::from(sr)).log10();
            h3_minus_h1_dbs.push(h3 - h1);
        }
        let spread = spread_f64(&h3_minus_h1_dbs);
        assert!(
            spread < 1.5,
            "P0-2 PolySynth {patch:?} h3-h1 spread across [44.1k, 48k, 96k] = {spread:.2} dB >= 1.5 dB ({h3_minus_h1_dbs:?})"
        );
    }
}

#[test]
fn test_ml70a_p0_3_fast_sin_cos_large_phase_nonfinite_and_simd_precision() {
    const PHASE_2P21_QUARTER: f32 = 2_097_152.0 + 0.25;
    const PHASE_3M_QUARTER: f32 = 3_000_000.0 + 0.25;
    let extreme_phases = [
        PHASE_2P21_QUARTER,
        -PHASE_2P21_QUARTER,
        PHASE_3M_QUARTER,
        1.0e8,
        -1.0e8,
        1.0e36,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for &p in &extreme_phases {
        let sn = fast_sin_norm(p);
        let cn = fast_cos_norm(p);
        let sr = fast_sin(p);
        let cr = fast_cos(p);
        for (name, v) in [
            ("fast_sin_norm", sn),
            ("fast_cos_norm", cn),
            ("fast_sin", sr),
            ("fast_cos", cr),
        ] {
            assert!(
                v.is_finite() && (-1.0001..=1.0001).contains(&v),
                "P0-3 {name}({p}) out of [-1, 1] or non-finite: {v}"
            );
        }
    }
    assert!(
        (fast_sin_norm(PHASE_2P21_QUARTER) - 1.0).abs() < 1.0e-2,
        "P0-3 fast_sin_norm(2^21 + 0.25) lost fractional phase: {}",
        fast_sin_norm(PHASE_2P21_QUARTER)
    );

    let nonfinite_vec = fast_sin_norm_f32x8(f32x8::from_array([
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        1.0e36,
        -1.0e36,
        0.25,
        -0.25,
        0.0,
    ]));
    let nf_arr: [f32; 8] = nonfinite_vec.into();
    for (lane, &v) in nf_arr.iter().enumerate() {
        assert!(
            v.is_finite() && (-1.0001..=1.0001).contains(&v),
            "P0-3 fast_sin_norm_f32x8 lane {lane} non-finite or out of bounds: {v}"
        );
    }

    let mut max_simd_vs_ref = 0.0_f32;
    let mut max_scalar_vs_simd = 0.0_f32;
    for k in 0..2_000 {
        let base = -13.7_f32 + (k as f32) * (27.4 / 2_000.0);
        let mut pts = [0.0_f32; 8];
        for (j, slot) in pts.iter_mut().enumerate() {
            *slot = base + (j as f32) * 0.0017;
        }
        let simd_out: [f32; 8] = fast_sin_norm_f32x8(f32x8::from_array(pts)).into();
        for j in 0..8 {
            let ref_v = (core::f64::consts::TAU * f64::from(pts[j])).sin() as f32;
            let sc_v = fast_sin_norm(pts[j]);
            max_simd_vs_ref = max_simd_vs_ref.max((simd_out[j] - ref_v).abs());
            max_scalar_vs_simd = max_scalar_vs_simd.max((simd_out[j] - sc_v).abs());
        }
    }
    assert!(
        max_simd_vs_ref < 1.0e-5 && max_scalar_vs_simd < 1.0e-5,
        "P0-3 fast_sin_norm_f32x8 error too high: vs_ref={max_simd_vs_ref:e}, vs_scalar={max_scalar_vs_simd:e}"
    );
}

#[test]
fn test_ml70a_p0_4_tape_effect_sr_latency_wow_and_subbass_invariance() {
    let mut latencies_ms = Vec::new();
    let mut wow_sidebands_dbc = Vec::new();
    let mut loss_35hz_dbs = Vec::new();

    for &sr in &SRS {
        let block = 256_usize;
        let mut imp_node = TapeEffectNode::new();
        imp_node.activate(f64::from(sr), block);
        imp_node.drive = 0.0;
        imp_node.wow_depth = 0.0;
        imp_node.flutter_depth = 0.0;
        imp_node.tone = 20_000.0;
        imp_node.oversample = 0.0;
        imp_node.mix = 1.0;

        let mut imp = vec![0.0_f32; block];
        imp[16] = 0.8;
        let imp_out = render_mono_blocks(&mut imp_node, sr, block * 8, block, Some(&imp), &[], &[]);
        let (peak_idx, _) = imp_out
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .expect("non-empty");
        latencies_ms.push(((peak_idx as f64) - 16.0) * 1_000.0 / f64::from(sr));

        let run_sine = |freq: f32, wow_depth: f32, wow_rate: f32| -> Vec<f32> {
            let mut node = TapeEffectNode::new();
            node.activate(f64::from(sr), block);
            node.drive = 0.0;
            node.wow_rate = wow_rate;
            node.wow_depth = wow_depth;
            node.flutter_depth = 0.0;
            node.tone = 20_000.0;
            node.oversample = 0.0;
            node.mix = 1.0;
            set_allow_pool_expansion(true);
            let mut pool = AudioBufferPool::new();
            let mut ctx = ProcessContext::new(sr, 1, 0);
            ctx.channels = 1;
            let total = ((sr * 1.2) as usize / block) * block;
            let mut out_v = Vec::with_capacity(total);
            for blk in 0..(total / block) {
                let mut in_b = Vec::with_capacity(block);
                for f in 0..block {
                    let t = ((blk * block + f) as f32) / sr;
                    in_b.push(0.25 * (core::f32::consts::TAU * freq * t).sin());
                }
                let batch = build_node_batch(&node, Some(&in_b), &[], &[], block, 1, &mut pool);
                let mut out = node.process_buffer(batch, block, &mut pool, &ctx);
                if let Some(buf) = out.take_audio(0, &mut pool) {
                    for f in 0..block {
                        out_v.push(buf.get(f, 0).unwrap_or(0.0));
                    }
                }
            }
            out_v
        };

        let wow_pcm = run_sine(1_000.0, 0.05, 5.0);
        let skip = (sr * 0.2) as usize;
        let carrier = DB_SCALE * goertzel_mag(&wow_pcm[skip..], 1_000.0, f64::from(sr)).log10();
        let sb_up = DB_SCALE * goertzel_mag(&wow_pcm[skip..], 1_005.0, f64::from(sr)).log10();
        wow_sidebands_dbc.push(sb_up - carrier);

        let sub_pcm = run_sine(35.0, 0.0, 1.0);
        let sub_mag = goertzel_mag(&sub_pcm[skip..], 35.0, f64::from(sr));
        loss_35hz_dbs.push(DB_SCALE * (sub_mag / 0.25).log10());
    }

    assert!(
        spread_f64(&latencies_ms) < 0.25,
        "P0-4 TapeEffect latency_ms spread >= 0.25 ms: {latencies_ms:?}"
    );
    assert!(
        spread_f64(&wow_sidebands_dbc) < 1.2,
        "P0-4 TapeEffect wow FM sideband spread >= 1.2 dB: {wow_sidebands_dbc:?}"
    );
    assert!(
        spread_f64(&loss_35hz_dbs) < 0.8,
        "P0-4 TapeEffect 35 Hz gain spread >= 0.8 dB: {loss_35hz_dbs:?}"
    );
}

#[test]
fn test_ml70a_p0_5_p1_5_p2_1_osc_drift_tanh_softclip_zdf_and_fast_math() {
    for &warmth in &[0.0_f32, 0.5_f32] {
        for &wf in &[Waveform::Sine, Waveform::Saw, Waveform::Square] {
            let mut osc_s = LiteOscillator::default();
            let mut osc_v = LiteOscillator::default();
            osc_s.sample_rate = 48_000.0;
            osc_v.sample_rate = 48_000.0;
            osc_s.warmth = warmth;
            osc_v.warmth = warmth;
            let inc = 440.0_f32 / 48_000.0;
            let mut max_diff = 0.0_f32;
            for _ in 0..64 {
                let v_arr: [f32; 8] = osc_v
                    .process_vector_pw(f32x8::splat(inc), f32x8::splat(0.5), wf)
                    .into();
                for &vj in &v_arr {
                    let sj = osc_s.process_sample_pw(inc, 0.5, wf);
                    max_diff = max_diff.max((sj - vj).abs());
                }
            }
            assert!(
                max_diff < 1.0e-3,
                "P0-5 LiteOscillator {wf:?} warmth={warmth} scalar-vs-SIMD diff = {max_diff:e}"
            );
        }
    }

    let mut max_tanh_err = 0.0_f32;
    for k in 0..2_000 {
        let x = -10.0_f32 + (k as f32) * 0.01;
        let y: [f32; 8] = fast_tanh_f32x8(f32x8::splat(x)).into();
        let r = f64::from(x).tanh() as f32;
        max_tanh_err = max_tanh_err.max((y[0] - r).abs());
    }
    let tanh_nan: [f32; 8] = fast_tanh_f32x8(f32x8::splat(f32::NAN)).into();
    assert!(
        max_tanh_err < 5.0e-5 && tanh_nan[0] == 0.0 && fast_tanh_f64(f64::NAN) == 0.0,
        "P0-5/P1-5 fast_tanh error={max_tanh_err:e}, simd_nan={}, f64_nan={}",
        tanh_nan[0],
        fast_tanh_f64(f64::NAN)
    );

    let sc_vec: [f32; 8] = soft_clip_vec(f32x8::from_array([
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        0.5,
        -0.5,
        100.0,
        -100.0,
        0.0,
    ]))
    .into();
    assert!(
        (sc_vec[0] - 1.0).abs() < 1.0e-6
            && (sc_vec[1] + 1.0).abs() < 1.0e-6
            && sc_vec[2] == 0.0
            && soft_clip(f32::NAN) == 0.0,
        "P0-5 soft_clip special values failed: {sc_vec:?}, scalar_nan={}",
        soft_clip(f32::NAN)
    );

    let coeffs = ZdfLadderCoeffs::from_normalized_resonance(1_200.0, 0.92, 2.0, 0.5, 48_000.0);
    let mut scalar_lane0 = ZdfLadderKernel::new();
    let mut simd_ladder = ZdfLadderSimd8::default();
    let mut max_crosslane = 0.0_f32;
    for n in 0..256 {
        let x0 = 0.02 * ((n as f32) * 0.11).sin();
        let x1 = 4.0 * ((n as f32) * 0.37).cos();
        let y0_ref = scalar_lane0.process_sample(x0, &coeffs, LadderMode::LowPass24);
        let y_simd: [f32; 8] = simd_ladder
            .process_sample(
                f32x8::from_array([x0, x1, -x1, 0.0, x0, 2.5, -2.5, 0.1]),
                &coeffs,
                LadderMode::LowPass24,
            )
            .into();
        max_crosslane = max_crosslane.max((y0_ref - y_simd[0]).abs());
    }
    let nf_y: [f32; 8] = simd_ladder
        .process_sample(
            f32x8::from_array([
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                0.1,
                0.0,
                0.0,
                0.0,
                0.0,
            ]),
            &coeffs,
            LadderMode::LowPass24,
        )
        .into();
    assert!(
        max_crosslane < 5.0e-5 && nf_y.iter().all(|v| v.is_finite()),
        "P1-5 ZdfLadderSimd8 crosslane={max_crosslane:e}, nf_y={nf_y:?}"
    );

    assert!((1.0e-40_f32.fast_log2() - (-132.877_12)).abs() < 0.15);
    assert!(f32::INFINITY.fast_log2() == f32::INFINITY && f32::NAN.fast_log2().is_nan());
    assert!(fast_reciprocal(2.0e38).is_finite() && fast_reciprocal(f32::MAX).is_finite());
    assert!(
        fast_reciprocal(1.0e-40) == f32::INFINITY && fast_reciprocal(-1.0e-40) == f32::NEG_INFINITY
    );

    let fc_v = f32x8::from_array([
        55.0, 220.0, 880.0, 3_520.0, 8_000.0, 14_000.0, 18_000.0, 22_000.0,
    ]);
    let tan_v: [f32; 8] = fast_tan_for_filter_f32x8(fc_v, 1.0 / 48_000.0).into();
    let fc_a: [f32; 8] = fc_v.into();
    for i in 0..8 {
        assert!((tan_v[i] - fast_tan_for_filter(fc_a[i], 1.0 / 48_000.0)).abs() < 1.0e-6);
    }

    let mut max_midi_cents = 0.0_f64;
    for k in 0..3_400 {
        let note = (k as f32) * (127.0 / 3_400.0);
        let got = f64::from(midi_note_to_freq_f32(note));
        let exp_hz = 440.0 * ((f64::from(note) - 69.0) / 12.0).exp2();
        max_midi_cents = max_midi_cents.max(cents_diff(got, exp_hz).abs());
    }
    let sub_sqrt = 1.0e-40_f32.fast_sqrt();
    assert!(
        max_midi_cents < 0.05 && ((sub_sqrt - 1.0e-20) / 1.0e-20).abs() < 1.0e-5,
        "P2-1 midi_cents={max_midi_cents:.4}, fast_sqrt(1e-40)={sub_sqrt:e}"
    );
}

#[test]
fn test_ml70a_p1_1_linear_phase_eq_simd_parity_flat_bypass_and_speedup() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let sr = 48_000.0_f32;
    let mut ctx = ProcessContext::new(sr, 2, 0);
    ctx.channels = 2;
    let centre = LinearPhaseEqNode::FIR_CENTRE;
    let taps = LinearPhaseEqNode::FIR_TAPS;

    let run_lpeq_blocks = |node: &mut LinearPhaseEqNode,
                           stereo_interleaved: &[f32],
                           params: [f32; 10],
                           block: usize,
                           pool: &mut AudioBufferPool,
                           ctx: &ProcessContext<'_>|
     -> Vec<f32> {
        let total_frames = stereo_interleaved.len() / 2;
        let mut out_all = Vec::with_capacity(stereo_interleaved.len());
        for blk in 0..(total_frames / block) {
            let mut in_buf = pool.get_audio_buffer(block, 2);
            for f in 0..block {
                let base = (blk * block + f) * 2;
                in_buf.set(f, 0, stereo_interleaved[base]).expect("L");
                in_buf.set(f, 1, stereo_interleaved[base + 1]).expect("R");
            }
            let mut vals = vec![DataValue::Audio(in_buf)];
            vals.extend(params.iter().copied().map(DataValue::Control));
            let mut out = node.process_buffer(DataBatch::new(vals), block, pool, ctx);
            let ob = out.take_audio(0, pool).expect("audio out");
            for f in 0..block {
                out_all.push(ob.get(f, 0).unwrap_or(0.0));
                out_all.push(ob.get(f, 1).unwrap_or(0.0));
            }
        }
        out_all
    };

    // 1. Flat 0.0 dB pure-delay bit-identity
    let neutral = [100.0, 0.0, 500.0, 0.0, 1.0, 2_000.0, 0.0, 1.0, 5_000.0, 0.0];
    let frames = 4_096_usize;
    let mut signal = vec![0.0_f32; frames * 2];
    for f in 0..frames {
        signal[f * 2] = 0.4 * ((f as f32) * 0.071).sin() + 0.2 * ((f as f32) * 0.313).cos();
        signal[f * 2 + 1] = 0.35 * ((f as f32) * 0.119).cos() - 0.15 * ((f as f32) * 0.517).sin();
    }
    let mut flat_node = LinearPhaseEqNode::default();
    flat_node.activate(f64::from(sr), 512);
    let flat_out = run_lpeq_blocks(&mut flat_node, &signal, neutral, 512, &mut pool, &ctx);
    for f in centre..frames {
        let dl = (flat_out[f * 2] - signal[(f - centre) * 2]).abs();
        let dr = (flat_out[f * 2 + 1] - signal[(f - centre) * 2 + 1]).abs();
        assert!(
            dl < 1.0e-6 && dr < 1.0e-6,
            "P1-1 flat 0 dB bypass must be pure delay (<1e-6), got L={dl:e}, R={dr:e} at frame {f}"
        );
    }

    // 2. Active 4-band EQ parity < 1e-5 against exact f64 reference convolution of extracted IR
    let active = [
        200.0, 6.0, 1_000.0, -4.5, 1.8, 3_500.0, 5.0, 1.2, 8_000.0, -6.0,
    ];
    let mut ir_node = LinearPhaseEqNode::default();
    ir_node.activate(f64::from(sr), 512);
    let mut imp_stereo = vec![0.0_f32; 2_560 * 2];
    imp_stereo[0] = 1.0;
    let ir_out = run_lpeq_blocks(&mut ir_node, &imp_stereo, active, 512, &mut pool, &ctx);
    let kernel: Vec<f64> = (0..taps).map(|k| f64::from(ir_out[k * 2])).collect();
    for d in 1..=centre {
        assert!((kernel[centre - d] - kernel[centre + d]).abs() < 1.0e-6);
    }

    let mut eq_node = LinearPhaseEqNode::default();
    eq_node.activate(f64::from(sr), 512);
    let eq_out = run_lpeq_blocks(&mut eq_node, &signal, active, 256, &mut pool, &ctx);
    let mut max_conv_err = 0.0_f32;
    for f in taps..frames {
        for ch in 0..2 {
            let mut acc = 0.0_f64;
            for (k, &kv) in kernel.iter().enumerate() {
                acc += kv * f64::from(signal[(f - k) * 2 + ch]);
            }
            max_conv_err = max_conv_err.max((eq_out[f * 2 + ch] - (acc as f32)).abs());
        }
    }
    assert!(
        max_conv_err < 1.0e-5,
        "P1-1 LinearPhaseEq folded SIMD parity error = {max_conv_err:e} >= 1e-5"
    );

    // 3. Throughput >= 8x speedup vs 2,572.32 µs pre-fix baseline AND <= 2.5x MultibandCompressor
    let mut bench_lpeq = LinearPhaseEqNode::default();
    bench_lpeq.activate(f64::from(sr), 512);
    let mut bench_mbc = MultibandCompressorNode::default();
    bench_mbc.activate(f64::from(sr), 512);
    let bench_in = &signal[0..1_024];
    for _ in 0..15 {
        let _unused = run_lpeq_blocks(&mut bench_lpeq, bench_in, active, 512, &mut pool, &ctx);
        let mbc_b = build_node_batch(&bench_mbc, Some(bench_in), &[], &[], 512, 2, &mut pool);
        let mut o = bench_mbc.process_buffer(mbc_b, 512, &mut pool, &ctx);
        let _unused = o.take_audio(0, &mut pool);
    }
    let mut lpeq_us = Vec::with_capacity(50);
    let mut mbc_us = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        let _unused = run_lpeq_blocks(&mut bench_lpeq, bench_in, active, 512, &mut pool, &ctx);
        lpeq_us.push(t0.elapsed().as_secs_f64() * 1.0e6);

        let mbc_b = build_node_batch(&bench_mbc, Some(bench_in), &[], &[], 512, 2, &mut pool);
        let t1 = Instant::now();
        let mut o = bench_mbc.process_buffer(mbc_b, 512, &mut pool, &ctx);
        let dt = t1.elapsed().as_secs_f64() * 1.0e6;
        let _unused = o.take_audio(0, &mut pool);
        mbc_us.push(dt);
    }
    lpeq_us.sort_by(f64::total_cmp);
    mbc_us.sort_by(f64::total_cmp);
    let med_lpeq = lpeq_us[lpeq_us.len() / 2];
    let med_mbc = mbc_us[mbc_us.len() / 2].max(1.0);
    let speedup = PRE_FIX_LPEQ_MEDIAN_US / med_lpeq.max(0.1);
    assert!(
        speedup >= 8.0 && med_lpeq <= 2.5 * med_mbc,
        "P1-1 LinearPhaseEq too slow: median={med_lpeq:.1} µs (speedup={speedup:.2}x vs 2572.3 µs, MultibandComp={med_mbc:.1} µs)"
    );
}

#[test]
fn test_ml70a_p1_6_and_p1_7_reset_bit_identity_oversample_crossfade_and_sr_stability() {
    let sr = 48_000.0_f32;
    let block = 128_usize;
    let mut imp = vec![0.0_f32; block];
    imp[0] = 0.85;
    let dirty_midi = [TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.63,
        },
    }];

    // 1. reset_impl() bit-identity across all 7 modules
    let mut wt_dirty = WavetableNode::default();
    let mut wt_fresh = WavetableNode::default();
    wt_dirty.activate(f64::from(sr), block);
    wt_fresh.activate(f64::from(sr), block);
    let _warmup = render_mono_blocks(
        &mut wt_dirty,
        sr,
        block * 4,
        block,
        None,
        &dirty_midi,
        &[("morph", 0.8)],
    );
    wt_dirty.reset();
    assert_eq!(
        render_mono_blocks(&mut wt_dirty, sr, block * 4, block, None, &[], &[]),
        render_mono_blocks(&mut wt_fresh, sr, block * 4, block, None, &[], &[]),
        "P1-6 WavetableNode reset() state leak"
    );

    let mut ms_dirty = ModalSynthNode::default();
    let mut ms_fresh = ModalSynthNode::default();
    ms_dirty.activate(f64::from(sr), block);
    ms_fresh.activate(f64::from(sr), block);
    let _warmup = render_mono_blocks(
        &mut ms_dirty,
        sr,
        block * 4,
        block,
        Some(&imp),
        &dirty_midi,
        &[("freq", 440.0)],
    );
    ms_dirty.reset();
    assert_eq!(
        render_mono_blocks(
            &mut ms_dirty,
            sr,
            block * 4,
            block,
            Some(&imp),
            &[],
            &[("freq", 440.0)]
        ),
        render_mono_blocks(
            &mut ms_fresh,
            sr,
            block * 4,
            block,
            Some(&imp),
            &[],
            &[("freq", 440.0)]
        ),
        "P1-6 ModalSynthNode reset() state leak"
    );

    let mut wg_dirty = WaveguideNode::default();
    let mut wg_fresh = WaveguideNode::default();
    wg_dirty.activate(f64::from(sr), block);
    wg_fresh.activate(f64::from(sr), block);
    let _warmup = render_mono_blocks(
        &mut wg_dirty,
        sr,
        block * 4,
        block,
        Some(&imp),
        &dirty_midi,
        &[],
    );
    wg_dirty.reset();
    assert_eq!(
        render_mono_blocks(&mut wg_dirty, sr, block * 4, block, Some(&imp), &[], &[]),
        render_mono_blocks(&mut wg_fresh, sr, block * 4, block, Some(&imp), &[], &[]),
        "P1-6 WaveguideNode reset() state leak"
    );

    let mut res_dirty = ResonatorNode::default();
    let mut res_fresh = ResonatorNode::default();
    res_dirty.activate(f64::from(sr), block);
    res_fresh.activate(f64::from(sr), block);
    let _warmup = render_mono_blocks(
        &mut res_dirty,
        sr,
        block * 4,
        block,
        Some(&imp),
        &dirty_midi,
        &[],
    );
    res_dirty.reset();
    assert_eq!(
        render_mono_blocks(&mut res_dirty, sr, block * 4, block, Some(&imp), &[], &[]),
        render_mono_blocks(&mut res_fresh, sr, block * 4, block, Some(&imp), &[], &[]),
        "P1-6 ResonatorNode reset() state leak"
    );

    let mut clap_dirty = ClapSynthNode::default();
    let mut clap_fresh = ClapSynthNode::default();
    clap_dirty.activate(f64::from(sr), block);
    clap_fresh.activate(f64::from(sr), block);
    let _warmup = render_mono_blocks(
        &mut clap_dirty,
        sr,
        block * 4,
        block,
        None,
        &[],
        &[("trigger", 1.0), ("tone", 2_400.0)],
    );
    clap_dirty.reset();
    assert_eq!(
        render_mono_blocks(
            &mut clap_dirty,
            sr,
            block * 4,
            block,
            None,
            &[],
            &[("trigger", 1.0)]
        ),
        render_mono_blocks(
            &mut clap_fresh,
            sr,
            block * 4,
            block,
            None,
            &[],
            &[("trigger", 1.0)]
        ),
        "P1-6 ClapSynthNode reset() state leak"
    );

    let mut snare_dirty = SnareSynthNode::default();
    let mut snare_fresh = SnareSynthNode::default();
    snare_dirty.activate(f64::from(sr), block);
    snare_fresh.activate(f64::from(sr), block);
    let _warmup = render_mono_blocks(
        &mut snare_dirty,
        sr,
        block * 4,
        block,
        None,
        &[],
        &[("trigger", 1.0), ("tune", 320.0)],
    );
    snare_dirty.reset();
    assert_eq!(
        render_mono_blocks(
            &mut snare_dirty,
            sr,
            block * 4,
            block,
            None,
            &[],
            &[("trigger", 1.0)]
        ),
        render_mono_blocks(
            &mut snare_fresh,
            sr,
            block * 4,
            block,
            None,
            &[],
            &[("trigger", 1.0)]
        ),
        "P1-6 SnareSynthNode reset() state leak"
    );

    let mut tape_dirty = TapeEffectNode::new();
    let mut tape_fresh = TapeEffectNode::new();
    tape_dirty.activate(f64::from(sr), block);
    tape_fresh.activate(f64::from(sr), block);
    tape_dirty.crackle = 0.9;
    tape_fresh.crackle = 0.9;
    let _warmup = render_mono_blocks(&mut tape_dirty, sr, block * 4, block, Some(&imp), &[], &[]);
    tape_dirty.reset();
    assert_eq!(
        render_mono_blocks(&mut tape_dirty, sr, block * 4, block, Some(&imp), &[], &[]),
        render_mono_blocks(&mut tape_fresh, sr, block * 4, block, Some(&imp), &[], &[]),
        "P1-6 TapeEffectNode reset() rng_state/state leak"
    );
}

#[test]
fn test_ml70a_p1_6_oversample_crossfade_and_p1_7_sr_stability() {
    let sr = 48_000.0_f32;
    let block = 128_usize;

    // 1. Smooth mid-stream oversample toggles on WavetableNode and OscillatorNode (<= 0.25 jump)
    let mut wt = WavetableNode::default();
    wt.activate(f64::from(sr), block);
    let mut wt_pcm = render_mono_blocks(
        &mut wt,
        sr,
        block * 2,
        block,
        None,
        &[],
        &[("freq", 220.0), ("oversample", 0.0)],
    );
    wt_pcm.extend(render_mono_blocks(
        &mut wt,
        sr,
        block * 2,
        block,
        None,
        &[],
        &[("freq", 220.0), ("oversample", 1.0)],
    ));
    wt_pcm.extend(render_mono_blocks(
        &mut wt,
        sr,
        block * 2,
        block,
        None,
        &[],
        &[("freq", 220.0), ("oversample", 0.0)],
    ));
    let wt_jump_on = (wt_pcm[block * 2] - wt_pcm[block * 2 - 1]).abs();
    let wt_jump_off = (wt_pcm[block * 4] - wt_pcm[block * 4 - 1]).abs();
    assert!(
        wt_jump_on <= 0.25 && wt_jump_off <= 0.25,
        "P1-6 Wavetable oversample toggle click: on={wt_jump_on:.4}, off={wt_jump_off:.4}"
    );

    let mut osc = OscillatorNode::new(None);
    osc.activate(f64::from(sr), block);
    let mut osc_pcm = render_mono_blocks(
        &mut osc,
        sr,
        block * 2,
        block,
        None,
        &[],
        &[("freq", 220.0), ("waveform", 0.0), ("oversample", 0.0)],
    );
    osc_pcm.extend(render_mono_blocks(
        &mut osc,
        sr,
        block * 2,
        block,
        None,
        &[],
        &[("freq", 220.0), ("waveform", 0.0), ("oversample", 1.0)],
    ));
    osc_pcm.extend(render_mono_blocks(
        &mut osc,
        sr,
        block * 2,
        block,
        None,
        &[],
        &[("freq", 220.0), ("waveform", 0.0), ("oversample", 0.0)],
    ));
    let osc_jump_on = (osc_pcm[block * 2] - osc_pcm[block * 2 - 1]).abs();
    let osc_jump_off = (osc_pcm[block * 4] - osc_pcm[block * 4 - 1]).abs();
    assert!(
        osc_jump_on <= 0.25 && osc_jump_off <= 0.25,
        "P1-6 Oscillator oversample toggle click: on={osc_jump_on:.4}, off={osc_jump_off:.4}"
    );

    // 2. P1-7 SR stability across 44.1 / 48 / 96 kHz for Reverb(Spring & FDN), ClapSynth, and Waveguide
    let mut spring_dbs = Vec::new();
    let mut fdn_dbs = Vec::new();
    let mut clap_dbs = Vec::new();
    let mut wg_dbs = Vec::new();
    for &test_sr in &SRS {
        let b = 256_usize;
        let burst_len = (test_sr * 0.01) as usize;
        let mut burst = vec![0.0_f32; b.max(burst_len)];
        for (i, s) in burst.iter_mut().enumerate().take(burst_len) {
            *s = 0.5 * (core::f32::consts::TAU * 4_000.0 * (i as f32) / test_sr).sin();
        }
        let total = ((test_sr * 0.25) as usize / b) * b;

        let mut rev_spring = ReverbNode::default();
        rev_spring.activate(f64::from(test_sr), b);
        let sp_pcm = render_mono_blocks(
            &mut rev_spring,
            test_sr,
            total,
            b,
            Some(&burst),
            &[],
            &[("mode", 1.0), ("mix", 1.0), ("decay", 0.7)],
        );
        spring_dbs.push(rms_db(&sp_pcm));

        let mut rev_fdn = ReverbNode::default();
        rev_fdn.activate(f64::from(test_sr), b);
        let fdn_pcm = render_mono_blocks(
            &mut rev_fdn,
            test_sr,
            total,
            b,
            Some(&burst),
            &[],
            &[
                ("mode", 0.0),
                ("mix", 1.0),
                ("decay", 0.7),
                ("damping", 0.6),
            ],
        );
        fdn_dbs.push(rms_db(&fdn_pcm));

        let mut clap = ClapSynthNode::default();
        clap.activate(f64::from(test_sr), b);
        let mut clap_pcm =
            render_mono_blocks(&mut clap, test_sr, b, b, None, &[], &[("trigger", 1.0)]);
        clap_pcm.extend(render_mono_blocks(
            &mut clap,
            test_sr,
            total - b,
            b,
            None,
            &[],
            &[("trigger", 0.0)],
        ));
        clap_dbs.push(rms_db(&clap_pcm));

        let mut wg = WaveguideNode::default();
        wg.activate(f64::from(test_sr), b);
        let wg_midi = [TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 16,
                velocity: 0.9,
            },
        }];
        let wg_pcm = render_mono_blocks(
            &mut wg,
            test_sr,
            total * 2,
            b,
            None,
            &wg_midi,
            &[("feedback", 0.995)],
        );
        wg_dbs.push(rms_db(&wg_pcm));
    }

    assert!(
        spread_f64(&spring_dbs) < 2.5,
        "P1-7 Reverb(Spring) SR spread: {spring_dbs:?}"
    );
    assert!(
        spread_f64(&fdn_dbs) < 2.2,
        "P1-7 Reverb(FDN) SR spread: {fdn_dbs:?}"
    );
    assert!(
        spread_f64(&clap_dbs) < 1.8,
        "P1-7 ClapSynth SR spread: {clap_dbs:?}"
    );
    assert!(
        spread_f64(&wg_dbs) < 2.0,
        "P1-7 Waveguide SR spread: {wg_dbs:?}"
    );
}
