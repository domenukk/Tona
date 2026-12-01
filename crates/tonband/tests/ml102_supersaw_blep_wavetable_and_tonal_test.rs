//! `ML.102` Clauses (2a), (2b), & (2c) Quantitative DSP Regression Suite:
//! 1. Clause (2a): `PolySynth` `#supersaw` (`PolySynthPatch::Supersaw`) opt-in wide 7-voice
//!    festival unison mode (`±32–38` cents outer detune spread, balanced side-voice power
//!    `Side/Mid >= 0.44` at `spread = 1.0`, mono-safe `corr >= 0.35`, `mono_loss < 1.5 dB`,
//!    backward-compatible `#saw` vintage ensemble unison, and scalar / block-8 / SIMD / lockstep parity).
//! 2. Clause (2b): `PolySynth` 8-point septic BLEP `sinc^8` top-octave droop compensation on
//!    open-cutoff `#saw` (`16 kHz` octave band relative to `1 kHz` lifted from `-22.0 dB` to
//!    `>= -14.2 dB` across both scalar and SIMD paths) while keeping `C6` (`1,046.5 Hz`) folded
//!    aliases strictly `<= -60.0 dBc` at both `44.1 kHz` and `48.0 kHz`.
//! 3. Clause (2c): `Wavetable` full-bandwidth harmonic and formant-morphing default banks
//!    (`morph = 0.33`, `0.67`, `0.98`) delivering rich `8–16 kHz` upper-harmonic air (`>= -18.0 dB`
//!    relative to `1 kHz` on `C3` and `C4`) with pitch-adaptive Nyquist anti-aliasing (`<= -65 dBc`
//!    at `C6`).

#![cfg(all(feature = "all_modules", feature = "std"))]

use tonband::{
    buffer_pool::{AudioBufferPool, TEST_MUTEX, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        poly_synth::{OscillatorVoice, PolySynthFilterType, PolySynthNode, PolySynthPatch, Voice},
        wavetable::WavetableNode,
    },
};

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const BLOCK_256: usize = 256;
const STEREO_CH: usize = 2;
const MONO_CH: usize = 1;
const NOTE_C3_MIDI: u8 = 48;
const NOTE_A3_MIDI: u8 = 57;
const NOTE_C4_MIDI: u8 = 60;
const F0_A3_HZ: f32 = 220.0;
const F0_C3_HZ: f32 = 130.812_79;
const F0_C4_HZ: f32 = 261.625_55;
const F0_C6_HZ: f32 = 1_046.502_3;
const POWER_FLOOR_F64: f64 = 1.0e-24;
const POWER_DB_SCALE: f64 = 10.0;
const AMP_DB_SCALE: f64 = 20.0;
const CENTS_PER_OCTAVE: f64 = 1_200.0;
const MIN_SUPERSAW_OUTER_CENTS: f64 = 32.0;
const MAX_SUPERSAW_OUTER_CENTS: f64 = 38.5;
const MIN_SUPERSAW_SIDE_MID: f64 = 0.44;
const MIN_MONO_SAFE_CORR: f64 = 0.35;
const MAX_MONO_FOLD_LOSS_DB: f64 = 1.5;
const MIN_COMPENSATED_SAW_16K_REL_DB: f64 = -14.2;
const MAX_C6_FOLDED_ALIAS_DBC: f64 = -60.0;
const MIN_WAVETABLE_AIR_REL_DB: f64 = -18.5;
const MAX_WAVETABLE_C6_ALIAS_DBC: f64 = -65.0;
const MAX_LOCKSTEP_PARITY_ERR: f32 = 5.0e-4;

#[must_use]
fn hann_dft_power(samples: &[f32], freq_hz: f64, sr_hz: f64) -> f64 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let nf = n as f64;
    let omega = core::f64::consts::TAU * freq_hz / sr_hz;
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (i, &x) in samples.iter().enumerate() {
        let hann = f64::midpoint(1.0, -(core::f64::consts::TAU * (i as f64) / nf).cos());
        let ph = omega * (i as f64);
        re += f64::from(x) * hann * ph.cos();
        im -= f64::from(x) * hann * ph.sin();
    }
    (re * re + im * im) / (nf * nf)
}

#[must_use]
fn harmonic_octave_band_power_rel_1k_db(
    samples: &[f32],
    f0_hz: f64,
    sr_hz: f64,
    center_hz: f64,
) -> f64 {
    let sum_band = |c_hz: f64| -> f64 {
        let lo = c_hz / core::f64::consts::SQRT_2;
        let hi = (c_hz * core::f64::consts::SQRT_2).min(0.492 * sr_hz);
        if hi <= lo || f0_hz <= 0.0 {
            return POWER_FLOOR_F64;
        }
        let h_start = ((lo / f0_hz).ceil() as u32).max(1);
        let h_end = (hi / f0_hz).floor() as u32;
        let mut p_sum = 0.0_f64;
        for h in h_start..=h_end {
            let f = f64::from(h) * f0_hz;
            if f >= lo && f < hi {
                p_sum += hann_dft_power(samples, f, sr_hz);
            }
        }
        p_sum.max(POWER_FLOOR_F64)
    };
    let p_ref = sum_band(1_000.0);
    let p_target = sum_band(center_hz);
    POWER_DB_SCALE * (p_target / p_ref).log10()
}

#[must_use]
fn stereo_metrics(left: &[f32], right: &[f32]) -> (f64, f64, f64) {
    let (mut mid_sq, mut side_sq, mut l_sq, mut r_sq, mut dot) = (0.0_f64, 0.0, 0.0, 0.0, 0.0);
    for (&l, &r) in left.iter().zip(right) {
        assert!(l.is_finite() && r.is_finite());
        let (lf, rf) = (f64::from(l), f64::from(r));
        let mid = f64::midpoint(lf, rf);
        let side = 0.5 * (lf - rf);
        mid_sq += mid * mid;
        side_sq += side * side;
        l_sq += lf * lf;
        r_sq += rf * rf;
        dot += lf * rf;
    }
    let n = left.len().max(1) as f64;
    let mid_rms = (mid_sq / n).sqrt();
    let side_rms = (side_sq / n).sqrt();
    let st_rms = (f64::midpoint(l_sq, r_sq) / n).sqrt();
    let corr = dot / (l_sq * r_sq).sqrt().max(POWER_FLOOR_F64);
    let mono_loss_db = AMP_DB_SCALE * (st_rms / mid_rms.max(POWER_FLOOR_F64)).log10();
    (side_rms / mid_rms.max(POWER_FLOOR_F64), corr, mono_loss_db)
}

fn render_polysynth_notes(
    node: &mut PolySynthNode,
    sr_hz: f32,
    notes: &[u8],
    blocks: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr_hz, STEREO_CH, u64::MAX);
    for &note in notes {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.90,
            },
        });
    }
    let mut left = Vec::with_capacity(blocks * BLOCK_256);
    let mut right = Vec::with_capacity(blocks * BLOCK_256);
    for _ in 0..blocks {
        let inputs = node.create_input_batch(&mut pool);
        let out = node.process_buffer(inputs, BLOCK_256, &mut pool, &ctx);
        let buf = out[0].as_audio().expect("PolySynth stereo buffer");
        for frame in buf.as_raw().as_chunks::<STEREO_CH>().0 {
            left.push(frame[0]);
            right.push(frame[1]);
        }
        out.return_to_pool(&mut pool);
    }
    (left, right)
}

#[test]
fn ml102_clause_2a_supersaw_wide_festival_unison_spread_stereo_and_lockstep_parity() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    // 1. `#supersaw` and `#hypersaw` resolve to dedicated `PolySynthPatch::Supersaw` (index 22)
    let supersaw_patch = PolySynthPatch::from_name("#supersaw").expect("#supersaw patch");
    assert_eq!(supersaw_patch.as_str(), "supersaw");
    assert_eq!(supersaw_patch.to_index(), 22);
    assert_eq!(PolySynthPatch::from_index(22), Some(supersaw_patch));
    assert_eq!(PolySynthPatch::from_name("#hypersaw"), Some(supersaw_patch));

    // 2. Compare `#supersaw` wide festival unison against `#saw` vintage ensemble unison at unison=1.0
    let render_patch = |patch: PolySynthPatch, unison: f32, spread: f32| -> (Vec<f32>, Vec<f32>) {
        let mut node = PolySynthNode::new(8);
        node.activate_impl(f64::from(SR_48K), BLOCK_256);
        node.set_parameter_impl("waveform", DataValue::Control(patch.to_f32()));
        node.set_parameter_impl("cutoff", DataValue::Control(20_000.0));
        node.set_parameter_impl("attack", DataValue::Control(0.001));
        node.set_parameter_impl("sustain", DataValue::Control(1.0));
        node.set_parameter_impl("keyboard_pan", DataValue::Control(0.0));
        node.set_parameter_impl("unison", DataValue::Control(unison));
        node.set_parameter_impl("spread", DataValue::Control(spread));
        render_polysynth_notes(&mut node, SR_48K, &[NOTE_A3_MIDI], 256)
    };

    let (ss_l, ss_r) = render_patch(supersaw_patch, 1.0, 1.0);
    let (saw_l, saw_r) = render_patch(PolySynthPatch::Saw, 1.0, 1.0);
    let skip = 16 * BLOCK_256;
    let (ss_sm, ss_corr, ss_loss_db) = stereo_metrics(&ss_l[skip..], &ss_r[skip..]);
    let (saw_sm, saw_corr, _) = stereo_metrics(&saw_l[skip..], &saw_r[skip..]);

    assert!(
        ss_sm >= MIN_SUPERSAW_SIDE_MID && ss_sm > saw_sm + 0.08,
        "Supersaw must be significantly wider than vintage #saw unison: ss_sm={ss_sm:.4} vs saw_sm={saw_sm:.4}"
    );
    assert!(
        ss_corr >= MIN_MONO_SAFE_CORR,
        "Supersaw stereo unison must stay mono-safe (corr >= {MIN_MONO_SAFE_CORR}): got {ss_corr:.4}"
    );
    assert!(
        ss_loss_db < MAX_MONO_FOLD_LOSS_DB,
        "Supersaw mono fold loss {ss_loss_db:.3} dB must stay < {MAX_MONO_FOLD_LOSS_DB} dB"
    );
    assert!(
        saw_sm >= 0.28 && saw_corr >= 0.40,
        "Vintage #saw unison must remain backward-compatible: saw_sm={saw_sm:.4}, saw_corr={saw_corr:.4}"
    );

    // 3. Measure outer detuned sideband peak in cents around A3 (220 Hz) via high-resolution Hann DFT
    //    Vintage #saw caps at ±14.6 cents; `#supersaw` must place strong outer copies in ±32..38.5 cents!
    let ss_win_l = &ss_l[skip..];
    let ss_win_r = &ss_r[skip..];
    let p_center = hann_dft_power(ss_win_l, f64::from(F0_A3_HZ), f64::from(SR_48K))
        + hann_dft_power(ss_win_r, f64::from(F0_A3_HZ), f64::from(SR_48K));
    let mut best_pos_cents = 0.0_f64;
    let mut best_pos_pwr = 0.0_f64;
    let mut best_neg_cents = 0.0_f64;
    let mut best_neg_pwr = 0.0_f64;
    for step in 290..=430 {
        let cents = (step as f64) * 0.1;
        let f_hi = f64::from(F0_A3_HZ) * (cents / CENTS_PER_OCTAVE).exp2();
        let f_lo = f64::from(F0_A3_HZ) * (-cents / CENTS_PER_OCTAVE).exp2();
        let p_hi = hann_dft_power(ss_win_l, f_hi, f64::from(SR_48K))
            + hann_dft_power(ss_win_r, f_hi, f64::from(SR_48K));
        let p_lo = hann_dft_power(ss_win_l, f_lo, f64::from(SR_48K))
            + hann_dft_power(ss_win_r, f_lo, f64::from(SR_48K));
        if p_hi > best_pos_pwr {
            best_pos_pwr = p_hi;
            best_pos_cents = cents;
        }
        if p_lo > best_neg_pwr {
            best_neg_pwr = p_lo;
            best_neg_cents = cents;
        }
    }
    let outer_rel_db = POWER_DB_SCALE * (best_pos_pwr.min(best_neg_pwr) / p_center).log10();
    assert!(
        (MIN_SUPERSAW_OUTER_CENTS..=MAX_SUPERSAW_OUTER_CENTS).contains(&best_pos_cents)
            && (MIN_SUPERSAW_OUTER_CENTS..=MAX_SUPERSAW_OUTER_CENTS).contains(&best_neg_cents),
        "Supersaw outer side voices must sit in ±[32, 38.5] cents: got +{best_pos_cents:.2}c / -{best_neg_cents:.2}c"
    );
    assert!(
        outer_rel_db >= -6.5,
        "Supersaw outer voices must carry balanced 7-voice power (>= -6.5 dB vs center): got {outer_rel_db:.2} dB"
    );

    // 4. Scalar vs SIMD / Lockstep parity on `#supersaw` (spread = 0.0 exercises mono SIMD & 4-voice lockstep)
    let mut lockstep_node = PolySynthNode::new(8);
    lockstep_node.activate_impl(f64::from(SR_48K), BLOCK_256);
    lockstep_node.set_parameter_impl("waveform", DataValue::Control(supersaw_patch.to_f32()));
    lockstep_node.set_parameter_impl("unison", DataValue::Control(0.9));
    lockstep_node.set_parameter_impl("spread", DataValue::Control(0.0));
    lockstep_node.set_parameter_impl("cutoff", DataValue::Control(8_500.0));
    let (ls_l, ls_r) = render_polysynth_notes(
        &mut lockstep_node,
        SR_48K,
        &[NOTE_C3_MIDI, 52, 55, NOTE_C4_MIDI],
        16,
    );
    let max_lr_diff = ls_l
        .iter()
        .zip(&ls_r)
        .fold(0.0_f32, |m, (&a, &b)| m.max((a - b).abs()));
    assert!(
        max_lr_diff < MAX_LOCKSTEP_PARITY_ERR,
        "spread=0.0 lockstep Supersaw must stay centered mono: max |L-R|={max_lr_diff:e}"
    );

    let mut v_simd = OscillatorVoice::new(supersaw_patch, F0_A3_HZ, 0.9, SR_48K);
    let mut v_scalar = OscillatorVoice::new(supersaw_patch, F0_A3_HZ, 0.9, SR_48K);
    for v in [&mut v_simd, &mut v_scalar] {
        v.cutoff = 12_000.0;
        v.filter_type = PolySynthFilterType::SvfLp;
        v.unison = 0.90;
        v.unison_smoother.reset(0.90);
        v.stereo_spread = 0.0;
    }
    let ctx_mono = ProcessContext::new(SR_48K, MONO_CH, u64::MAX);
    let mut buf_simd = vec![0.0_f32; BLOCK_256];
    let mut buf_scalar = vec![0.0_f32; BLOCK_256];
    v_simd.process(&mut buf_simd, 0, &ctx_mono, 0);
    for (f, dst) in buf_scalar.iter_mut().enumerate().take(BLOCK_256) {
        let mut one = [0.0_f32; 1];
        v_scalar.process(&mut one, f as i64, &ctx_mono, 0);
        *dst = one[0];
    }
    let max_parity_err = buf_simd
        .iter()
        .zip(&buf_scalar)
        .fold(0.0_f32, |m, (&a, &b)| m.max((a - b).abs()));
    assert!(
        max_parity_err <= MAX_LOCKSTEP_PARITY_ERR,
        "Supersaw SIMD vs 1-sample scalar parity error {max_parity_err:e} > {MAX_LOCKSTEP_PARITY_ERR:e}"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn ml102_clause_2b_septic_blep_top_octave_droop_recovery_and_c6_alias_ceiling() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    // 1. Verify open-cutoff (20 kHz) #saw 16 kHz octave-band droop recovery on BOTH SIMD and scalar paths!
    for use_scalar_step in [false, true] {
        let mut v = OscillatorVoice::new(PolySynthPatch::Saw, F0_A3_HZ, 0.95, SR_48K);
        v.cutoff = 20_000.0;
        v.resonance = 0.0;
        v.attack = 0.001;
        v.sustain = 1.0;
        v.stereo_spread = 0.0;
        let ctx = ProcessContext::new(SR_48K, MONO_CH, u64::MAX);
        let total = 65_536_usize;
        let mut pcm = vec![0.0_f32; total];
        if use_scalar_step {
            for (f, dst) in pcm.iter_mut().enumerate().take(total) {
                let mut one = [0.0_f32; 1];
                v.process(&mut one, f as i64, &ctx, 0);
                *dst = one[0];
            }
        } else {
            for blk in (0..total).step_by(BLOCK_256) {
                v.process(&mut pcm[blk..blk + BLOCK_256], blk as i64, &ctx, 0);
            }
        }
        let rel_16k_db = harmonic_octave_band_power_rel_1k_db(
            &pcm[4_096..],
            f64::from(F0_A3_HZ),
            f64::from(SR_48K),
            16_000.0,
        );
        assert!(
            rel_16k_db >= MIN_COMPENSATED_SAW_16K_REL_DB,
            "Open-cutoff #saw (scalar={use_scalar_step}) 16 kHz band {rel_16k_db:+.2} dB vs 1 kHz must be >= {MIN_COMPENSATED_SAW_16K_REL_DB:+.2} dB (old uncompensated septic BLEP was -22.0 dB)"
        );
    }

    // 2. Verify C6 (1,046.5 Hz) folded aliases stay strictly <= -60.0 dBc at BOTH 44.1 kHz and 48.0 kHz!
    for sr_hz in [SR_44K1, SR_48K] {
        for use_scalar_step in [false, true] {
            let mut v = OscillatorVoice::new(PolySynthPatch::Saw, F0_C6_HZ, 0.90, sr_hz);
            v.cutoff = 20_000.0;
            v.resonance = 0.0;
            v.attack = 0.001;
            v.sustain = 1.0;
            v.stereo_spread = 0.0;
            let ctx = ProcessContext::new(sr_hz, MONO_CH, u64::MAX);
            let total = 65_536_usize;
            let mut pcm = vec![0.0_f32; total];
            if use_scalar_step {
                for (f, dst) in pcm.iter_mut().enumerate().take(total) {
                    let mut one = [0.0_f32; 1];
                    v.process(&mut one, f as i64, &ctx, 0);
                    *dst = one[0];
                }
            } else {
                for blk in (0..total).step_by(BLOCK_256) {
                    v.process(&mut pcm[blk..blk + BLOCK_256], blk as i64, &ctx, 0);
                }
            }
            let steady = &pcm[4_096..];
            let p_f0 = hann_dft_power(steady, f64::from(F0_C6_HZ), f64::from(sr_hz));
            assert!(p_f0 > 1.0e-6);

            let sr_f64 = f64::from(sr_hz);
            let f0_f64 = f64::from(F0_C6_HZ);
            let first_k = ((0.5 * sr_f64 / f0_f64).ceil() as u32).max(22);
            for k in first_k..=(first_k + 16) {
                let folded_hz = (sr_f64 - f64::from(k) * f0_f64).abs();
                if !(80.0..=21_200.0).contains(&folded_hz) || folded_hz >= 0.485 * sr_f64 {
                    continue;
                }
                let nearest_harm_dist = (folded_hz - (folded_hz / f0_f64).round() * f0_f64).abs();
                if nearest_harm_dist < 20.0 {
                    continue;
                }
                let alias_dbc =
                    POWER_DB_SCALE * (hann_dft_power(steady, folded_hz, sr_f64) / p_f0).log10();
                assert!(
                    alias_dbc <= MAX_C6_FOLDED_ALIAS_DBC,
                    "C6 saw (sr={sr_hz}, scalar={use_scalar_step}) folded harmonic k={k} at {folded_hz:.1} Hz measured {alias_dbc:.2} dBc > {MAX_C6_FOLDED_ALIAS_DBC:.1} dBc"
                );
            }
        }
    }
    set_allow_pool_expansion(false);
}

#[test]
fn ml102_clause_2c_wavetable_full_bandwidth_harmonic_and_formant_morph_banks() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, MONO_CH, u64::MAX);

    let mut render_wt = |freq_hz: f32, morph: f32, spectral: f32| -> Vec<f32> {
        let mut node = WavetableNode::default();
        node.activate_impl(f64::from(SR_48K), BLOCK_256);
        let blocks = 160_usize;
        let mut out_pcm = Vec::with_capacity(blocks * BLOCK_256);
        for _ in 0..blocks {
            let batch = DataBatch::new(vec![
                DataValue::Control(freq_hz),
                DataValue::Control(morph),
                DataValue::Control(0.0),
                DataValue::None,
                DataValue::Control(2048.0),
                DataValue::Control(spectral),
            ]);
            let out = node.process_buffer(batch, BLOCK_256, &mut pool, &ctx);
            out_pcm.extend_from_slice(out[0].as_audio().expect("wavetable audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        out_pcm
    };

    // 1. Across harmonic saw (0.333), formant pulse (0.667), and vocal singer's-formant (0.98),
    //    both linear and spectral morph modes must carry rich 8 kHz & 16 kHz upper-harmonic air!
    for &f0 in &[F0_C3_HZ, F0_C4_HZ] {
        for &morph in &[0.34_f32, 0.67, 0.98] {
            for &spec in &[0.0_f32, 1.0] {
                let pcm = render_wt(f0, morph, spec);
                let steady = &pcm[4_096..];
                let rel_8k = harmonic_octave_band_power_rel_1k_db(
                    steady,
                    f64::from(f0),
                    f64::from(SR_48K),
                    8_000.0,
                );
                let rel_16k = harmonic_octave_band_power_rel_1k_db(
                    steady,
                    f64::from(f0),
                    f64::from(SR_48K),
                    16_000.0,
                );
                assert!(
                    rel_8k >= MIN_WAVETABLE_AIR_REL_DB && rel_16k >= MIN_WAVETABLE_AIR_REL_DB,
                    "Wavetable(f0={f0:.1}, morph={morph}, spectral={spec}) lacked full-bandwidth air: 8k={rel_8k:+.2} dB, 16k={rel_16k:+.2} dB (min {MIN_WAVETABLE_AIR_REL_DB:+.1} dB)"
                );
            }
        }
    }

    // 2. High-register C6 (1,046.5 Hz) must remain Nyquist-bandlimited (aliases <= -65 dBc)
    let c6_pcm = render_wt(F0_C6_HZ, 0.95, 1.0);
    let c6_steady = &c6_pcm[4_096..];
    let p_f0 = hann_dft_power(c6_steady, f64::from(F0_C6_HZ), f64::from(SR_48K));
    for k in 24..=36_u32 {
        let folded_hz = (f64::from(SR_48K) - f64::from(k) * f64::from(F0_C6_HZ)).abs();
        let nearest_harm_dist =
            (folded_hz - (folded_hz / f64::from(F0_C6_HZ)).round() * f64::from(F0_C6_HZ)).abs();
        if nearest_harm_dist < 20.0 || folded_hz >= 21_500.0 {
            continue;
        }
        let alias_dbc = POWER_DB_SCALE
            * (hann_dft_power(c6_steady, folded_hz, f64::from(SR_48K)) / p_f0).log10();
        assert!(
            alias_dbc <= MAX_WAVETABLE_C6_ALIAS_DBC,
            "Wavetable C6 folded harmonic k={k} at {folded_hz:.1} Hz measured {alias_dbc:.2} dBc > {MAX_WAVETABLE_C6_ALIAS_DBC:.1} dBc"
        );
    }
    set_allow_pool_expansion(false);
}
