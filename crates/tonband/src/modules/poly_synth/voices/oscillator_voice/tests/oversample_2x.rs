//! Gate R verification tests for `ML.101` per-voice 16th-order Cauer elliptic polyphase allpass
//! half-band IIR (`HIIR`) 2× oversampling inside [`OscillatorVoice`].

use super::*;
use crate::{
    dsp::filter::resonance_to_svf_q,
    modules::poly_synth::{
        patch::PolySynthPatch,
        voices::oscillator_voice::filter::{
            OVERSAMPLE_HYSTERESIS, OversampleGateState, PolySynthFilterType, VoiceOversampler2x,
            next_oversample_rate, oversample_drive_min,
        },
    },
};

const TEST_SR_HZ: f32 = 48_000.0;
const TEST_SR_F64: f64 = 48_000.0;
const SUBBLOCK_LEN: usize = 8;
const HANN_HALF: f64 = 0.5;
const MIN_MAG: f64 = 1.0e-12;
const DB_SCALE: f64 = 20.0;
const AMP_STEP_SETTLE_FRAMES: usize = 512;

#[must_use]
fn goertzel_mag_db(samples: &[f32], freq_hz: f64, sr_hz: f64) -> f64 {
    let len = samples.len().max(1) as f64;
    let omega = core::f64::consts::TAU * freq_hz / sr_hz;
    let win_step = core::f64::consts::TAU / len;
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (n, &sample) in samples.iter().enumerate() {
        let nf = n as f64;
        let hann = HANN_HALF * (1.0 - libm::cos(win_step * nf));
        let s = f64::from(sample) * hann;
        let angle = omega * nf;
        re += s * libm::cos(angle);
        im -= s * libm::sin(angle);
    }
    let mag = libm::sqrt(re * re + im * im) * (4.0 / len);
    DB_SCALE * libm::log10(mag.max(MIN_MAG))
}

#[test]
fn ml101_hiir_oversampler_passband_flatness_and_dc_priming() {
    const FLAT_TEST_FREQS_HZ: [f64; 4] = [1_000.0, 10_000.0, 16_000.0, 18_000.0];
    const TOTAL_FRAMES: usize = 4_096;
    const SETTLE_FRAMES: usize = 512;
    const MAX_RIPPLE_DB: f64 = 0.10;
    const MAX_DC_ERR: f32 = 1.0e-4;

    // 1. Exact DC priming produces zero cold-start ringing across a constant input.
    const DC_VAL: f32 = 0.42;
    let mut os = VoiceOversampler2x::new();
    os.prime_dc(DC_VAL, DC_VAL);
    for step in 0..64 {
        let (e, o) = os.up.process_sample(DC_VAL);
        let y = os.down.process_pair(e, o);
        assert!(
            (e - DC_VAL).abs() < MAX_DC_ERR
                && (o - DC_VAL).abs() < MAX_DC_ERR
                && (y - DC_VAL).abs() < MAX_DC_ERR,
            "DC prime ringing at step {step}: e={e}, o={o}, y={y}"
        );
    }

    // 2. Round-trip unity gain in passband up to 18 kHz (< 0.1 dB ripple vs -1.75..-2.1 dB before).
    for &freq_hz in &FLAT_TEST_FREQS_HZ {
        let mut roundtrip = VoiceOversampler2x::new();
        let mut inp = alloc::vec![0.0_f32; TOTAL_FRAMES];
        let mut out = alloc::vec![0.0_f32; TOTAL_FRAMES];
        let step_rad = core::f64::consts::TAU * freq_hz / TEST_SR_F64;
        for i in 0..TOTAL_FRAMES {
            let x = libm::sin(step_rad * (i as f64)) as f32;
            inp[i] = x;
            let (e, o) = roundtrip.up.process_sample(x);
            out[i] = roundtrip.down.process_pair(e, o);
        }
        let in_db = goertzel_mag_db(&inp[SETTLE_FRAMES..], freq_hz, TEST_SR_F64);
        let out_db = goertzel_mag_db(&out[SETTLE_FRAMES..], freq_hz, TEST_SR_F64);
        let delta_db = (out_db - in_db).abs();
        assert!(
            delta_db <= MAX_RIPPLE_DB,
            "HIIR 2x round-trip droop at {freq_hz} Hz must stay <= {MAX_RIPPLE_DB} dB, got {delta_db:.4} dB"
        );
    }
}

#[test]
fn ml101_svf_lp_10khz_harmonic_flatness_1x_vs_2x_within_0_3_db() {
    const PROBE_HZ: f64 = 10_000.0;
    const OPEN_CUTOFF_HZ: f32 = 20_000.0;
    const PROBE_AMP: f32 = 0.05;
    const TOTAL_FRAMES: usize = 4_096;
    const SETTLE_FRAMES: usize = 512;
    const MAX_DROOP_DIFF_DB: f64 = 0.30;

    // Compare small-signal linear passband ratio relative to a low-frequency 1 kHz probe so
    // drive/makeup scalars cancel out; old 2-tap averaging drooped by -1.75 to -2.1 dB at 10 kHz.
    let render_ref = |freq_hz: f64, timbre: f32| -> f64 {
        let mut v = OscillatorVoice::new(PolySynthPatch::Saw, 110.0, 1.0, TEST_SR_HZ);
        v.filter_type = PolySynthFilterType::SvfLp;
        v.cutoff = OPEN_CUTOFF_HZ;
        v.resonance = 0.0;
        let step_rad = core::f64::consts::TAU * freq_hz / TEST_SR_F64;
        let mut out = alloc::vec![0.0_f32; TOTAL_FRAMES];
        let fc_lanes = [OPEN_CUTOFF_HZ; SUBBLOCK_LEN];
        for chunk_start in (0..TOTAL_FRAMES).step_by(SUBBLOCK_LEN) {
            let mut blk = [0.0_f32; SUBBLOCK_LEN];
            for (k, slot) in blk.iter_mut().enumerate() {
                *slot = PROBE_AMP * libm::sin(step_rad * ((chunk_start + k) as f64)) as f32;
            }
            v.filter_and_saturate_block_8_mono(&mut blk, &fc_lanes, timbre);
            out[chunk_start..chunk_start + SUBBLOCK_LEN].copy_from_slice(&blk);
        }
        goertzel_mag_db(&out[SETTLE_FRAMES..], freq_hz, TEST_SR_F64)
    };

    let tilt_1x_db = render_ref(PROBE_HZ, 0.0) - render_ref(1_000.0, 0.0);
    let tilt_2x_db = render_ref(PROBE_HZ, 0.5) - render_ref(1_000.0, 0.5);
    let hf_droop_vs_1x = (tilt_2x_db - tilt_1x_db).abs();
    assert!(
        hf_droop_vs_1x <= MAX_DROOP_DIFF_DB,
        "2x HIIR SvfLp 10 kHz response (normalized to 1 kHz) must stay within +/-{MAX_DROOP_DIFF_DB} dB of 1x (1x={tilt_1x_db:.3} dB, 2x={tilt_2x_db:.3} dB, diff={hf_droop_vs_1x:.3} dB)"
    );
}

#[test]
fn ml101_csharp7_saw_svf_lp_drive_aliases_below_minus_60_dbc() {
    // C#7 = MIDI 97 = 2217.46 Hz at 48 kHz with #svf_lp, cutoff 9 kHz, drive 0.6.
    const NOTE_F0_HZ: f64 = 2_217.461_047_814_976;
    const CUTOFF_HZ: f32 = 9_000.0;
    const DRIVE_TIMBRE: f32 = 0.6;
    const RENDER_FRAMES: usize = 8_192;
    const SETTLE_FRAMES: usize = 1_024;
    const MAX_ALIAS_FREQ_HZ: f64 = 16_000.0;
    const HARMONIC_GUARD_HZ: f64 = 120.0;
    const MAX_ALIAS_DBC: f64 = -60.0;

    let mut v = OscillatorVoice::new(PolySynthPatch::Saw, NOTE_F0_HZ as f32, 1.0, TEST_SR_HZ);
    v.filter_type = PolySynthFilterType::SvfLp;
    v.cutoff = CUTOFF_HZ;
    v.resonance = 0.0;
    v.attack = 0.0001;
    v.sustain = 1.0;
    v.timbre = DRIVE_TIMBRE;
    v.timbre_smoother = crate::graph::GraphParameterSmoother::new(DRIVE_TIMBRE);
    v.filter_keytrack = 0.0;

    let mut pcm = alloc::vec![0.0_f32; RENDER_FRAMES];
    let fc_lanes = [CUTOFF_HZ; SUBBLOCK_LEN];
    let dt = (NOTE_F0_HZ / TEST_SR_F64) as f32;
    let mut phase = 0.0_f64;
    for chunk_start in (0..RENDER_FRAMES).step_by(SUBBLOCK_LEN) {
        let mut blk = [0.0_f32; SUBBLOCK_LEN];
        for slot in &mut blk {
            let p = (phase % 1.0) as f32;
            *slot = OscillatorVoice::generate_waveform_scalar(
                PolySynthPatch::Saw,
                phase as f32,
                p,
                dt,
                0.0,
                TEST_SR_HZ,
            );
            phase += NOTE_F0_HZ / TEST_SR_F64;
        }
        v.filter_and_saturate_block_8_mono(&mut blk, &fc_lanes, DRIVE_TIMBRE);
        pcm[chunk_start..chunk_start + SUBBLOCK_LEN].copy_from_slice(&blk);
    }

    let steady = &pcm[SETTLE_FRAMES..];
    let fund_db = goertzel_mag_db(steady, NOTE_F0_HZ, TEST_SR_F64);
    let mut worst_alias_dbc = f64::NEG_INFINITY;
    let mut worst_freq = 0.0_f64;
    // Scan folded harmonics h * f0 modulo 48 kHz for h = 11..40.
    for h in 1..=40 {
        let raw_hz = f64::from(h) * NOTE_F0_HZ;
        if raw_hz <= TEST_SR_F64 * 0.5 {
            continue;
        }
        let rem = raw_hz % TEST_SR_F64;
        let alias_hz = if rem > TEST_SR_F64 * 0.5 {
            TEST_SR_F64 - rem
        } else {
            rem
        };
        if !(200.0..=MAX_ALIAS_FREQ_HZ).contains(&alias_hz) {
            continue;
        }
        let nearest_k = libm::round(alias_hz / NOTE_F0_HZ);
        if (alias_hz - nearest_k * NOTE_F0_HZ).abs() < HARMONIC_GUARD_HZ {
            continue;
        }
        let dbc = goertzel_mag_db(steady, alias_hz, TEST_SR_F64) - fund_db;
        if dbc > worst_alias_dbc {
            worst_alias_dbc = dbc;
            worst_freq = alias_hz;
        }
    }
    assert!(
        worst_alias_dbc <= MAX_ALIAS_DBC,
        "C#7 saw #svf_lp drive={DRIVE_TIMBRE} worst alias at {worst_freq:.1} Hz must stay <= {MAX_ALIAS_DBC} dBc, got {worst_alias_dbc:.2} dBc"
    );
}

#[test]
fn ml101_gate_hysteresis_prevents_chatter() {
    let threshold = oversample_drive_min(PolySynthFilterType::SvfLp);
    // SVF effective drive = 1.0 + 1.2 * timbre.
    let t_above = (threshold - 1.0 + 0.02) / 1.2;
    let t_hyst_mid = (threshold - 1.0 - OVERSAMPLE_HYSTERESIS * 0.5) / 1.2;
    let t_below = (threshold - 1.0 - OVERSAMPLE_HYSTERESIS - 0.02) / 1.2;

    assert!(next_oversample_rate(
        OversampleGateState::Uninitialized,
        PolySynthFilterType::SvfLp,
        PolySynthPatch::Saw,
        t_above,
        0.0,
    ));
    assert!(!next_oversample_rate(
        OversampleGateState::Rate1x,
        PolySynthFilterType::SvfLp,
        PolySynthPatch::Saw,
        t_hyst_mid,
        0.0,
    ));
    assert!(next_oversample_rate(
        OversampleGateState::Rate2x,
        PolySynthFilterType::SvfLp,
        PolySynthPatch::Saw,
        t_hyst_mid,
        0.0,
    ));
    assert!(!next_oversample_rate(
        OversampleGateState::Rate2x,
        PolySynthFilterType::SvfLp,
        PolySynthPatch::Saw,
        t_below,
        0.0,
    ));
}

#[test]
fn ml101_mid_note_drive_sweep_crossing_gate_is_click_free() {
    const TONE_HZ: f64 = 440.0;
    const TOTAL_FRAMES: usize = 2_048;
    const MAX_STEP_MULT: f32 = 3.5;

    for topology in [
        PolySynthFilterType::SvfLp,
        PolySynthFilterType::Ladder24,
        PolySynthFilterType::Diode,
        PolySynthFilterType::Korg35,
    ] {
        let mut v = OscillatorVoice::new(PolySynthPatch::Saw, TONE_HZ as f32, 1.0, TEST_SR_HZ);
        v.filter_type = topology;
        v.cutoff = 4_000.0;
        v.resonance = 0.2;
        let fc_lanes = [4_000.0_f32; SUBBLOCK_LEN];
        let mut out = alloc::vec![0.0_f32; TOTAL_FRAMES];
        let step_rad = core::f64::consts::TAU * TONE_HZ / TEST_SR_F64;

        for blk_start in (0..TOTAL_FRAMES).step_by(SUBBLOCK_LEN) {
            let mut blk = [0.0_f32; SUBBLOCK_LEN];
            for (k, s) in blk.iter_mut().enumerate() {
                *s = 0.5 * libm::sin(step_rad * ((blk_start + k) as f64)) as f32;
            }
            // Sweep drive up 0.0 -> 0.8 (first half), then back down 0.8 -> 0.0 (second half).
            let frac = (blk_start as f32) / (TOTAL_FRAMES as f32);
            let timbre = if frac < 0.5 {
                frac * 1.6
            } else {
                (1.0 - frac) * 1.6
            };
            v.filter_and_saturate_block_8_mono(&mut blk, &fc_lanes, timbre);
            out[blk_start..blk_start + SUBBLOCK_LEN].copy_from_slice(&blk);
        }

        let expected_sine_step = 0.5 * (core::f64::consts::TAU * TONE_HZ / TEST_SR_F64) as f32;
        let mut max_step = 0.0_f32;
        for i in AMP_STEP_SETTLE_FRAMES..TOTAL_FRAMES {
            assert!(
                out[i].is_finite(),
                "{topology:?} produced non-finite sample"
            );
            let d = (out[i] - out[i - 1]).abs();
            if d > max_step {
                max_step = d;
            }
        }
        assert!(
            max_step <= expected_sine_step * MAX_STEP_MULT,
            "{topology:?} mid-note gate transition spike: max_step={max_step:.4} vs baseline={expected_sine_step:.4}"
        );
    }
}

#[test]
fn ml101_scalar_and_block8_2x_parity_across_topologies() {
    const TOTAL_FRAMES: usize = 256;
    const CUTOFF_HZ: f32 = 3_200.0;
    const RES: f32 = 0.35;
    const TIMBRE_2X: f32 = 0.75;
    const MAX_DIFF: f32 = 2.0e-3;

    let step_rad = core::f64::consts::TAU * 330.0 / TEST_SR_F64;
    let q = resonance_to_svf_q(RES);
    let fc_lanes = [CUTOFF_HZ; SUBBLOCK_LEN];

    for topology in [
        PolySynthFilterType::SvfLp,
        PolySynthFilterType::Ladder12,
        PolySynthFilterType::Ladder24,
        PolySynthFilterType::Diode,
        PolySynthFilterType::Korg35,
        PolySynthFilterType::Korg35Hp,
    ] {
        let mut v_scalar = OscillatorVoice::new(PolySynthPatch::Saw, 330.0, 1.0, TEST_SR_HZ);
        let mut v_blk = OscillatorVoice::new(PolySynthPatch::Saw, 330.0, 1.0, TEST_SR_HZ);
        for v in [&mut v_scalar, &mut v_blk] {
            v.filter_type = topology;
            v.cutoff = CUTOFF_HZ;
            v.resonance = RES;
            v.timbre = TIMBRE_2X;
        }
        let mut max_diff = 0.0_f32;
        for blk_start in (0..TOTAL_FRAMES).step_by(SUBBLOCK_LEN) {
            let mut blk = [0.0_f32; SUBBLOCK_LEN];
            let mut s_out = [0.0_f32; SUBBLOCK_LEN];
            for k in 0..SUBBLOCK_LEN {
                let x = 0.6 * libm::sin(step_rad * ((blk_start + k) as f64)) as f32;
                blk[k] = x;
                s_out[k] =
                    v_scalar.apply_svf_filter_scalar_with_timbre(x, CUTOFF_HZ, q, 0.0, TIMBRE_2X);
            }
            v_blk.filter_and_saturate_block_8_mono(&mut blk, &fc_lanes, TIMBRE_2X);
            for k in 0..SUBBLOCK_LEN {
                let d = (blk[k] - s_out[k]).abs();
                if d > max_diff {
                    max_diff = d;
                }
            }
        }
        assert!(
            max_diff <= MAX_DIFF,
            "{topology:?} block-8 vs scalar 2x HIIR parity diff={max_diff:.6} exceeds {MAX_DIFF}"
        );
    }
}
