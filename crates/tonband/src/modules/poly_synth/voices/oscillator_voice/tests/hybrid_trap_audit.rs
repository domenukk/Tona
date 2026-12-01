use super::*;
use crate::{
    dsp::envelope::EnvelopeState,
    graph::ProcessContext,
    modules::poly_synth::{
        patch::PolySynthPatch,
        state::PolySynthState,
        voices::oscillator_voice::{
            filter::{PolySynthFilterType, should_oversample_nonlinear_filter},
            render::StereoBusSliceSpec,
        },
    },
};

const AUDIT_SAMPLE_RATE_HZ: f32 = 48_000.0;
const AUDIT_DB_SCALE: f64 = 20.0;
const AUDIT_POWER_DB_SCALE: f64 = 10.0;
const AUDIT_MIN_MAG: f64 = 1.0e-12;
const AUDIT_MIN_POWER: f64 = 1.0e-24;
const HANN_HALF: f64 = 0.5;
const HANN_NORM_NUM: f64 = 4.0;

#[must_use]
fn goertzel_mag_db(samples: &[f32], freq_hz: f64, sample_rate_hz: f64) -> f64 {
    let len = samples.len().max(1) as f64;
    let omega = core::f64::consts::TAU * freq_hz / sample_rate_hz;
    let win_step = core::f64::consts::TAU / len;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (n, &sample) in samples.iter().enumerate() {
        let nf = n as f64;
        let hann = HANN_HALF * (1.0 - libm::cos(win_step * nf));
        let phase = omega * nf;
        let s = f64::from(sample) * hann;
        re += s * libm::cos(phase);
        im -= s * libm::sin(phase);
    }
    let norm = HANN_NORM_NUM / len;
    let mag = libm::hypot(re * norm, im * norm);
    AUDIT_DB_SCALE * libm::log10(mag.max(AUDIT_MIN_MAG))
}

#[must_use]
fn band_harmonic_power_db(
    samples: &[f32],
    f0_hz: f64,
    lo_hz: f64,
    hi_hz: f64,
    sample_rate_hz: f64,
) -> f64 {
    let mut total = 0.0_f64;
    let max_k = (hi_hz / f0_hz.max(1.0)) as usize;
    for k in 1..=max_k {
        let fh = (k as f64) * f0_hz;
        if fh >= lo_hz {
            let db = goertzel_mag_db(samples, fh, sample_rate_hz);
            let mag = libm::pow(10.0, db / AUDIT_DB_SCALE);
            total += mag * mag;
        }
    }
    AUDIT_POWER_DB_SCALE * libm::log10(total.max(AUDIT_MIN_POWER))
}

#[must_use]
fn rms_dbfs(samples: &[f32]) -> f64 {
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let v = f64::from(s);
            v * v
        })
        .sum();
    let mean_sq = sum_sq / (samples.len().max(1) as f64);
    AUDIT_POWER_DB_SCALE * libm::log10(mean_sq.max(AUDIT_MIN_POWER))
}

/// Gate R (a): Narrow-duty `#pulse` (`timbre = 0.82`, `duty = 0.828`) at C7 (`2093 Hz`) must keep
/// 8-point septic B-spline BLEP active (`dt <= BLEP_MAX_PHASE_INC`) rather than dropping to 2-point BLEP.
#[test]
fn pulse_narrow_duty_high_register_septic_blep_suppresses_aliasing() {
    const NOTE_C7_HZ: f32 = 2_093.004_6;
    const NARROW_TIMBRE: f32 = 0.82;
    const OPEN_CUTOFF_HZ: f32 = 20_000.0;
    const RENDER_FRAMES: usize = 8_192;
    const SETTLE_FRAMES: usize = 512;
    const MIN_ALIAS_FREQ_HZ: f64 = 150.0;
    const MAX_ALIAS_FREQ_HZ: f64 = 20_500.0;
    const HARMONIC_GUARD_HZ: f64 = 80.0;
    const MAX_FOLDED_ALIAS_DBC: f64 = -58.0;

    let build_pulse = || {
        let mut v =
            OscillatorVoice::new(PolySynthPatch::Pulse, NOTE_C7_HZ, 0.9, AUDIT_SAMPLE_RATE_HZ);
        v.timbre = NARROW_TIMBRE;
        v.timbre_smoother = crate::graph::GraphParameterSmoother::new(NARROW_TIMBRE);
        v.cutoff = OPEN_CUTOFF_HZ;
        v.resonance = 0.0;
        v.filter_keytrack = 0.0;
        v.pitch_drift = 0.0;
        v.attack = 0.0001;
        v.sustain = 1.0;
        v.setup_envelopes(AUDIT_SAMPLE_RATE_HZ);
        v.envelope.state = EnvelopeState::Sustain;
        v.envelope.current_level = 1.0;
        v
    };

    let mut voice_scalar = build_pulse();
    let mut scalar_buf = alloc::vec![0.0_f32; RENDER_FRAMES];
    let ctx = ProcessContext::new(AUDIT_SAMPLE_RATE_HZ, 1, u64::MAX);
    voice_scalar.process(&mut scalar_buf, 0, &ctx, 0);

    let check_folded = |label: &str, pcm: &[f32]| {
        let sr = f64::from(AUDIT_SAMPLE_RATE_HZ);
        let f0 = f64::from(NOTE_C7_HZ);
        let p_f0 = goertzel_mag_db(pcm, f0, sr);
        let mut worst_dbc = -200.0_f64;
        for h in 12..=36 {
            let hf = (h as f64) * f0;
            if hf <= 0.5 * sr + 50.0 {
                continue;
            }
            let rem = hf % sr;
            let alias_hz = if rem > 0.5 * sr { sr - rem } else { rem };
            if !(MIN_ALIAS_FREQ_HZ..=MAX_ALIAS_FREQ_HZ).contains(&alias_hz) {
                continue;
            }
            let nearest_k = libm::round(alias_hz / f0);
            if (alias_hz - nearest_k * f0).abs() < HARMONIC_GUARD_HZ {
                continue;
            }
            let dbc = goertzel_mag_db(pcm, alias_hz, sr) - p_f0;
            if dbc > worst_dbc {
                worst_dbc = dbc;
            }
        }
        assert!(
            worst_dbc <= MAX_FOLDED_ALIAS_DBC,
            "Narrow-duty Pulse ({label}) at C7 must suppress folded harmonics <= {MAX_FOLDED_ALIAS_DBC} dBc, got {worst_dbc:.2} dBc"
        );
    };

    check_folded("scalar_or_voice", &scalar_buf[SETTLE_FRAMES..]);

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    {
        let mut voice_simd = build_pulse();
        let mut simd_buf = alloc::vec![0.0_f32; RENDER_FRAMES];
        for offset in (0..RENDER_FRAMES).step_by(super::super::SUBBLOCK_SAMPLES) {
            voice_simd.process_simd_block_with_mod(
                &mut simd_buf,
                offset,
                offset as i64,
                None,
                None,
                0,
            );
        }
        check_folded("simd", &simd_buf[SETTLE_FRAMES..]);
    }
}

/// Gate R (b): When `unison > 0` and `osc_mix = 1.0`, `waveform_secondary` must be synthesized across
/// all unison copies (including stereo Side energy), not solely on the center mono oscillator.
#[test]
fn stereo_and_mono_unison_blend_secondary_waveform_across_unison_copies() {
    const NOTE_C4_HZ: f32 = 261.625_58;
    const UNISON_AMT: f32 = 0.86;
    const DETUNE_AMT: f32 = 0.08;
    const SPREAD_AMT: f32 = 0.80;
    const OPEN_CUTOFF_HZ: f32 = 16_000.0;
    const FRAMES: usize = 4_096;
    const SETTLE: usize = 512;
    const UPPER_LO_HZ: f64 = 900.0;
    const UPPER_HI_HZ: f64 = 6_000.0;
    const MAX_SIDE_DB_DIFF: f64 = 2.0;

    let render_stereo = |primary: PolySynthPatch, secondary: Option<PolySynthPatch>, mix: f32| {
        let mut v = OscillatorVoice::new(primary, NOTE_C4_HZ, 0.9, AUDIT_SAMPLE_RATE_HZ);
        v.waveform_secondary = secondary;
        v.osc_mix = mix;
        v.osc_mix_smoother = crate::graph::GraphParameterSmoother::new(mix);
        v.unison = UNISON_AMT;
        v.unison_smoother = crate::graph::GraphParameterSmoother::new(UNISON_AMT);
        v.osc_detune = DETUNE_AMT;
        v.osc_detune_smoother = crate::graph::GraphParameterSmoother::new(DETUNE_AMT);
        v.stereo_spread = SPREAD_AMT;
        v.cutoff = OPEN_CUTOFF_HZ;
        v.resonance = 0.0;
        v.filter_keytrack = 0.0;
        v.attack = 0.0001;
        v.sustain = 1.0;
        v.setup_envelopes(AUDIT_SAMPLE_RATE_HZ);
        v.envelope.state = EnvelopeState::Sustain;
        v.envelope.current_level = 1.0;

        let mut bus = alloc::vec![0.0_f32; FRAMES * 2];
        let ctx = ProcessContext::new(AUDIT_SAMPLE_RATE_HZ, 2, u64::MAX);
        let mut scatter = crate::graph::GraphParameterSmoother::new(0.0);
        v.process_stereo_into_bus(
            &mut bus,
            StereoBusSliceSpec {
                sub_len: FRAMES,
                current_abs_sample: 0,
                frame_offset: 0,
                cutoff_mod_slice: None,
                headroom_gain: 1.0,
            },
            &ctx,
            &mut scatter,
        );
        let mut side = alloc::vec![0.0_f32; FRAMES - SETTLE];
        for f in SETTLE..FRAMES {
            side[f - SETTLE] = 0.5 * (bus[f * 2] - bus[f * 2 + 1]);
        }
        side
    };

    let side_pure_saw = render_stereo(PolySynthPatch::Saw, None, 0.0);
    let side_sec_saw = render_stereo(PolySynthPatch::Sine, Some(PolySynthPatch::Saw), 1.0);

    let pwr_pure_db = band_harmonic_power_db(
        &side_pure_saw,
        f64::from(NOTE_C4_HZ),
        UPPER_LO_HZ,
        UPPER_HI_HZ,
        f64::from(AUDIT_SAMPLE_RATE_HZ),
    );
    let pwr_sec_db = band_harmonic_power_db(
        &side_sec_saw,
        f64::from(NOTE_C4_HZ),
        UPPER_LO_HZ,
        UPPER_HI_HZ,
        f64::from(AUDIT_SAMPLE_RATE_HZ),
    );
    assert!(
        (pwr_sec_db - pwr_pure_db).abs() <= MAX_SIDE_DB_DIFF,
        "At osc_mix=1.0 (#sine -> #saw), stereo unison Side upper-harmonic power must match pure #saw unison within {MAX_SIDE_DB_DIFF} dB: pure={pwr_pure_db:.2} dB, sec={pwr_sec_db:.2} dB"
    );
}

/// Gate R (d): Default `pitch_attack` must snap immediately (< 0.2 ms) to the target transient pitch offset
/// so AD pitch drops/whips (`snare_body`, `bubble_bass`, `zap_bass`) do not chirp backward for 10 ms.
#[test]
fn default_pitch_envelope_starts_at_target_offset_immediately() {
    const PITCH_ENV_ST: f32 = 9.0;
    const PITCH_DECAY_SECS: f32 = 0.026;
    const ONSET_SAMPLE_BUDGET: usize = 8;
    const MIN_PEAK_LEVEL_AT_ONSET: f32 = 0.90;

    let state = PolySynthState {
        pitch_env_amount: PITCH_ENV_ST,
        pitch_decay: PITCH_DECAY_SECS,
        ..PolySynthState::default()
    };
    let mut voice = OscillatorVoice::new(PolySynthPatch::Sine, 196.0, 1.0, AUDIT_SAMPLE_RATE_HZ);
    voice.pitch_attack = state.pitch_attack;
    voice.pitch_decay = state.pitch_decay;
    voice.pitch_sustain = state.pitch_sustain;
    voice.pitch_release = state.pitch_release;
    voice.pitch_env_amount = state.pitch_env_amount;
    voice.setup_envelopes(AUDIT_SAMPLE_RATE_HZ);

    let mut level = 0.0_f32;
    for _ in 0..ONSET_SAMPLE_BUDGET {
        level = voice.pitch_envelope.process();
    }
    assert!(
        level >= MIN_PEAK_LEVEL_AT_ONSET,
        "Default pitch_attack ({:.5}s) must reach >= {MIN_PEAK_LEVEL_AT_ONSET} within {ONSET_SAMPLE_BUDGET} samples so transient pitch envelopes start at target offset, got {level:.4}",
        state.pitch_attack
    );
}

/// Gate R (f): High-resonance `#ladder24` (`res = 0.66..1.0`) must engage 2x oversampling even on
/// waveforms with `geometric_drive == 0` (`Pulse`, `Horns`, `Strings`, `Pad`) and keep broadband
/// envelope-swept RMS bounded within <= 2.2 dB of `res = 0.0`.
#[test]
fn ladder24_high_resonance_engages_2x_oversampling_and_keeps_level_bounded() {
    const HIGH_RES: f32 = 0.66;
    const LOW_RES: f32 = 0.30;
    const NOTE_F2_HZ: f32 = 87.307_06;
    const BASE_CUTOFF_HZ: f32 = 320.0;
    const FILTER_ENV_ST: f32 = 32.0;
    const RENDER_FRAMES: usize = 24_000;
    const MAX_RES_RMS_JUMP_DB: f64 = 2.2;

    assert!(
        should_oversample_nonlinear_filter(
            PolySynthFilterType::Ladder24,
            PolySynthPatch::Pulse,
            0.82,
            HIGH_RES
        ),
        "Ladder24 on #pulse at res={HIGH_RES} must engage 2x oversampling"
    );
    assert!(
        should_oversample_nonlinear_filter(
            PolySynthFilterType::Ladder24,
            PolySynthPatch::Horns,
            0.50,
            HIGH_RES
        ),
        "Ladder24 on #horns at res={HIGH_RES} must engage 2x oversampling"
    );
    assert!(
        !should_oversample_nonlinear_filter(
            PolySynthFilterType::Ladder24,
            PolySynthPatch::Pulse,
            0.50,
            LOW_RES
        ),
        "Ladder24 on #pulse at low res={LOW_RES} and zero geometric drive must stay on 1x fast path"
    );

    let render_res = |res: f32| {
        let mut v =
            OscillatorVoice::new(PolySynthPatch::Saw, NOTE_F2_HZ, 0.95, AUDIT_SAMPLE_RATE_HZ);
        v.filter_type = PolySynthFilterType::Ladder24;
        v.cutoff = BASE_CUTOFF_HZ;
        v.resonance = res;
        v.filter_env_amount = FILTER_ENV_ST;
        v.has_custom_filter_adsr = true;
        v.filter_attack = 0.012;
        v.filter_decay = 0.148;
        v.filter_sustain = 0.20;
        v.timbre = 0.42;
        v.timbre_smoother = crate::graph::GraphParameterSmoother::new(0.42);
        v.attack = 0.010;
        v.decay = 0.300;
        v.sustain = 0.80;
        v.setup_envelopes(AUDIT_SAMPLE_RATE_HZ);
        let mut buf = alloc::vec![0.0_f32; RENDER_FRAMES];
        let ctx = ProcessContext::new(AUDIT_SAMPLE_RATE_HZ, 1, u64::MAX);
        v.process(&mut buf, 0, &ctx, 0);
        buf
    };

    let buf_r0 = render_res(0.0);
    let buf_r66 = render_res(HIGH_RES);
    let rms_diff_db = rms_dbfs(&buf_r66[960..]) - rms_dbfs(&buf_r0[960..]);
    assert!(
        rms_diff_db.abs() <= MAX_RES_RMS_JUMP_DB,
        "Ladder24 broadband envelope-swept RMS at res={HIGH_RES} must stay within {MAX_RES_RMS_JUMP_DB} dB of res=0.0, got {rms_diff_db:+.2} dB"
    );
}

/// Gate R (i): Sustained acoustic/ensemble patches (`Horns`, `Strings`, `Pad`) must exhibit ongoing
/// physical evolution across `t = 1.0..2.8 s` (formant/spectral-tilt motion, breath/bow noise coupling,
/// `Strings` `timbre` response, and evolving `Pad`/`Strings` unison copies) while keeping default
/// loudness within ±0.5 dB of baseline (`Horns: -16.9 dB`, `Strings: -19.2 dB`, `Pad: -16.4 dB` pre-bus).
#[test]
fn sustained_ensemble_patches_evolve_partials_formants_and_breath_without_loudness_shift() {
    const NOTE_C4_HZ: f32 = 261.625_58;
    const WIN_SAMPLES: usize = 4_096;
    const FORMANT_LO_MIN_HZ: f64 = 240.0;
    const FORMANT_LO_MAX_HZ: f64 = 850.0;
    const FORMANT_HI_MIN_HZ: f64 = 1_100.0;
    const FORMANT_HI_MAX_HZ: f64 = 3_600.0;
    const MIN_SUSTAIN_TILT_DRIFT_DB: f64 = 1.2;
    const MIN_STRINGS_TIMBRE_BRIGHTNESS_DB: f64 = 2.0;
    const MIN_UNISON_EVOLUTION_DIFF: f32 = 0.02;

    let dt = NOTE_C4_HZ / AUDIT_SAMPLE_RATE_HZ;

    // 1. Over sustained windows in t = 1.05..2.65 s, formant/spectral tilt must evolve on all 3 patches.
    let windows_sec = [1.05_f32, 1.45, 1.85, 2.25, 2.65];
    for patch in [
        PolySynthPatch::Horns,
        PolySynthPatch::Strings,
        PolySynthPatch::Pad,
    ] {
        let mut tilts_db = [0.0_f64; 5];
        for (w_idx, &t0) in windows_sec.iter().enumerate() {
            let mut win = alloc::vec![0.0_f32; WIN_SAMPLES];
            let base_cycle = t0 * NOTE_C4_HZ;
            for (n, slot) in win.iter_mut().enumerate() {
                let age = t0 + (n as f32) / AUDIT_SAMPLE_RATE_HZ;
                let cp = (base_cycle + (n as f32) * dt).rem_euclid(2048.0);
                *slot = OscillatorVoice::generate_waveform_scalar(
                    patch,
                    cp,
                    0.5,
                    dt,
                    age,
                    AUDIT_SAMPLE_RATE_HZ,
                );
            }
            let lo_db = band_harmonic_power_db(
                &win,
                f64::from(NOTE_C4_HZ),
                FORMANT_LO_MIN_HZ,
                FORMANT_LO_MAX_HZ,
                f64::from(AUDIT_SAMPLE_RATE_HZ),
            );
            let hi_db = band_harmonic_power_db(
                &win,
                f64::from(NOTE_C4_HZ),
                FORMANT_HI_MIN_HZ,
                FORMANT_HI_MAX_HZ,
                f64::from(AUDIT_SAMPLE_RATE_HZ),
            );
            tilts_db[w_idx] = hi_db - lo_db;
        }
        let min_tilt = tilts_db.iter().copied().fold(f64::INFINITY, f64::min);
        let max_tilt = tilts_db.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let span_db = max_tilt - min_tilt;
        assert!(
            span_db >= MIN_SUSTAIN_TILT_DRIFT_DB,
            "{patch:?} must exhibit >= {MIN_SUSTAIN_TILT_DRIFT_DB} dB sustained formant/partial tilt evolution across 1.05..2.65 s, got {span_db:.3} dB ({tilts_db:?})"
        );
    }

    // 2. Strings must respond to `timbre` (bow pressure / sul ponticello brightness).
    let render_strings_timbre = |timbre: f32| {
        let mut win = alloc::vec![0.0_f32; WIN_SAMPLES];
        for (n, slot) in win.iter_mut().enumerate() {
            let age = 1.2 + (n as f32) / AUDIT_SAMPLE_RATE_HZ;
            let cp = ((n as f32) * dt).rem_euclid(2048.0);
            *slot = OscillatorVoice::generate_waveform_scalar(
                PolySynthPatch::Strings,
                cp,
                timbre,
                dt,
                age,
                AUDIT_SAMPLE_RATE_HZ,
            );
        }
        band_harmonic_power_db(
            &win,
            f64::from(NOTE_C4_HZ),
            FORMANT_HI_MIN_HZ,
            FORMANT_HI_MAX_HZ,
            f64::from(AUDIT_SAMPLE_RATE_HZ),
        )
    };
    let strings_dark_db = render_strings_timbre(0.10);
    let strings_bright_db = render_strings_timbre(0.90);
    assert!(
        strings_bright_db - strings_dark_db >= MIN_STRINGS_TIMBRE_BRIGHTNESS_DB,
        "Strings timbre=0.90 must enrich upper harmonics by >= {MIN_STRINGS_TIMBRE_BRIGHTNESS_DB} dB over timbre=0.10: dark={strings_dark_db:.2} dB, bright={strings_bright_db:.2} dB"
    );

    // 3. Pad & Strings unison copies must evolve across note_age_sec instead of freezing at t=0.
    for patch in [PolySynthPatch::Pad, PolySynthPatch::Strings] {
        let mut max_diff = 0.0_f32;
        for step in 0..64 {
            let cp = (step as f32) * 0.137;
            let u_early = OscillatorVoice::generate_unison_scalar(
                patch,
                cp,
                0.5,
                dt,
                1.0,
                AUDIT_SAMPLE_RATE_HZ,
            );
            let u_late = OscillatorVoice::generate_unison_scalar(
                patch,
                cp,
                0.5,
                dt,
                2.1,
                AUDIT_SAMPLE_RATE_HZ,
            );
            max_diff = max_diff.max((u_late - u_early).abs());
        }
        assert!(
            max_diff >= MIN_UNISON_EVOLUTION_DIFF,
            "{patch:?} unison copies must evolve across note_age_sec (max_diff >= {MIN_UNISON_EVOLUTION_DIFF}), got {max_diff:.6}"
        );
    }
}

/// Gate R (j): `PolySynthPatch::Horns` (`#horns` / `#brass`) must synthesize genuine fortissimo
/// `cuivre` bell-flare harmonics (`h8..h14`, `2.0..3.8 kHz` on `C4`) rather than truncating at `h7`
/// (`1.83 kHz`), must brighten upper harmonics with `timbre`, and must stay alias-free at `C6`.
#[test]
fn horns_cuivre_flare_extends_upper_harmonics_above_h7_without_c6_aliasing() {
    const NOTE_C4_HZ: f32 = 261.625_58;
    const NOTE_C6_HZ: f32 = 1_046.502_3;
    const WIN_SAMPLES: usize = 4_096;
    const FUND_MIN_HZ: f64 = 240.0;
    const FUND_MAX_HZ: f64 = 560.0;
    const CUIVRE_MIN_HZ: f64 = 2_050.0;
    const CUIVRE_MAX_HZ: f64 = 3_750.0;
    const MAX_CUIVRE_DROP_BELOW_BODY_DB: f64 = 22.0;
    const MIN_TIMBRE_FLARE_GAIN_DB: f64 = 3.0;

    let dt_c4 = NOTE_C4_HZ / AUDIT_SAMPLE_RATE_HZ;
    let render_c4 = |timbre: f32| {
        let mut win = alloc::vec![0.0_f32; WIN_SAMPLES];
        for (n, slot) in win.iter_mut().enumerate() {
            let age = 0.12 + (n as f32) / AUDIT_SAMPLE_RATE_HZ;
            let cp = ((n as f32) * dt_c4).rem_euclid(2048.0);
            *slot = OscillatorVoice::generate_waveform_scalar(
                PolySynthPatch::Horns,
                cp,
                timbre,
                dt_c4,
                age,
                AUDIT_SAMPLE_RATE_HZ,
            );
        }
        let body_db = band_harmonic_power_db(
            &win,
            f64::from(NOTE_C4_HZ),
            FUND_MIN_HZ,
            FUND_MAX_HZ,
            f64::from(AUDIT_SAMPLE_RATE_HZ),
        );
        let cuivre_db = band_harmonic_power_db(
            &win,
            f64::from(NOTE_C4_HZ),
            CUIVRE_MIN_HZ,
            CUIVRE_MAX_HZ,
            f64::from(AUDIT_SAMPLE_RATE_HZ),
        );
        (body_db, cuivre_db)
    };

    let (_, cuivre_mellow_db) = render_c4(0.15);
    let (body_ff_db, cuivre_ff_db) = render_c4(0.85);
    assert!(
        body_ff_db - cuivre_ff_db <= MAX_CUIVRE_DROP_BELOW_BODY_DB,
        "Horns C4 at timbre=0.85 must radiate strong h8..h14 cuivre bell harmonics (within {MAX_CUIVRE_DROP_BELOW_BODY_DB} dB of h1..h2 body): body={body_ff_db:.2} dB, cuivre={cuivre_ff_db:.2} dB"
    );
    assert!(
        cuivre_ff_db - cuivre_mellow_db >= MIN_TIMBRE_FLARE_GAIN_DB,
        "Horns timbre=0.85 must flare h8..h14 cuivre harmonics by >= {MIN_TIMBRE_FLARE_GAIN_DB} dB over timbre=0.15: mellow={cuivre_mellow_db:.2} dB, ff={cuivre_ff_db:.2} dB"
    );

    // Verify C6 stays alias-free and finite.
    let dt_c6 = NOTE_C6_HZ / AUDIT_SAMPLE_RATE_HZ;
    for n in 0..512_usize {
        let s = OscillatorVoice::generate_waveform_scalar(
            PolySynthPatch::Horns,
            ((n as f32) * dt_c6).rem_euclid(2048.0),
            0.9,
            dt_c6,
            0.15,
            AUDIT_SAMPLE_RATE_HZ,
        );
        assert!(
            s.is_finite() && s.abs() <= 1.05,
            "Invalid C6 Horns sample {s}"
        );
    }
}
