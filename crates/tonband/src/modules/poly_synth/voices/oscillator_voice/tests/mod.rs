mod hybrid_trap_audit;
mod oversample_2x;
mod phase_and_svf;

use super::*;
use crate::modules::poly_synth::patch::PolySynthPatch;

/// Engine rate the direct generator probes run at (matches the `dt` values below).
pub(super) const GENERATOR_SAMPLE_RATE_HZ: f32 = 44_100.0;

#[test]
fn test_oscillator_voice_construction_defaults() {
    let voice = OscillatorVoice::new(PolySynthPatch::Saw, 440.0, 0.8, 44100.0);
    assert_eq!(voice.velocity, 0.8);
    assert!(!voice.is_fast_release);
    assert_eq!(voice.glide, 0.0);
    assert_eq!(voice.mpe_bend_range, 48.0);
}

#[test]
fn test_oscillator_voice_phase_inc_calculation() {
    let voice = OscillatorVoice::new(PolySynthPatch::Sine, 440.0, 1.0, 44100.0);
    let expected = 440.0 / 44100.0;
    assert!((voice.phase_inc - expected).abs() < 1e-6);
}

#[test]
fn test_oscillator_voice_trigger_sets_envelope() {
    let voice = OscillatorVoice::new(PolySynthPatch::Triangle, 440.0, 1.0, 44100.0);
    // Envelope should be in Attack state after trigger
    assert_eq!(
        voice.envelope.state,
        crate::dsp::envelope::EnvelopeState::Attack
    );
}

#[test]
fn test_oscillator_voice_svf_state_defaults() {
    let voice = OscillatorVoice::new(PolySynthPatch::Pulse, 440.0, 1.0, 44100.0);
    // SVF state should be in default (zeroed) state
    let default_svf = VoiceSvfState::default();
    let debug_voice = alloc::format!("{:?}", voice.svf_state);
    let debug_default = alloc::format!("{default_svf:?}");
    assert_eq!(
        debug_voice, debug_default,
        "SVF state should be default/zeroed"
    );
}

#[test]
fn test_oscillator_voice_pluck_adsr_preset() {
    let voice = OscillatorVoice::new(PolySynthPatch::Pluck, 440.0, 1.0, 44100.0);
    assert!(voice.attack < 0.01, "Pluck should have very short attack");
    assert_eq!(voice.sustain, 0.0, "Pluck should have zero sustain");
}

#[test]
fn test_oscillator_voice_continuous_unwrapped_phase_no_period_reset() {
    // At phase = 0.999 vs 1.001 (crossing a fundamental period boundary),
    // detuned / inharmonic patches must evolve continuously rather than hard-resetting
    // their non-integer partials to 0.0 at cont_phase = 1.0. `Sax` is deliberately absent:
    // a single mode-locked reed is strictly periodic (see `sax_is_a_single_mode_locked_reed`).
    let dt = 440.0 / GENERATOR_SAMPLE_RATE_HZ;
    for patch in [
        PolySynthPatch::Pad,
        PolySynthPatch::Piano,
        PolySynthPatch::Guitar,
        PolySynthPatch::TinePiano,
        PolySynthPatch::Vibes,
        PolySynthPatch::UprightBass,
        PolySynthPatch::Horns,
        PolySynthPatch::Accordion,
        PolySynthPatch::Strings,
    ] {
        let s_before = OscillatorVoice::generate_waveform_scalar(
            patch,
            10.9995,
            0.5,
            dt,
            0.05,
            GENERATOR_SAMPLE_RATE_HZ,
        );
        let s_after = OscillatorVoice::generate_waveform_scalar(
            patch,
            11.0005,
            0.5,
            dt,
            0.05,
            GENERATOR_SAMPLE_RATE_HZ,
        );
        // Also check that cycle 0 vs cycle 17 differ due to continuous inharmonic/detuned phase progression
        let c0 = OscillatorVoice::generate_waveform_scalar(
            patch,
            0.37,
            0.5,
            dt,
            0.05,
            GENERATOR_SAMPLE_RATE_HZ,
        );
        let c17 = OscillatorVoice::generate_waveform_scalar(
            patch,
            17.37,
            0.5,
            dt,
            0.05,
            GENERATOR_SAMPLE_RATE_HZ,
        );
        assert!(
            s_before.is_finite() && s_after.is_finite(),
            "Waveform samples must be finite for {patch:?}"
        );
        assert!(
            (c0 - c17).abs() > 1e-4,
            "Inharmonic/detuned patch {patch:?} should evolve across cycles (not freeze 1-cycle period): c0={c0}, c17={c17}"
        );
    }
}

#[test]
fn test_oscillator_voice_physical_modeling_partial_decay() {
    // Plucked/struck instruments should have higher high-frequency derivative energy
    // at note onset (note_age_sec = 0.002s) than late in the note tail (note_age_sec = 0.45s).
    let dt = 220.0 / GENERATOR_SAMPLE_RATE_HZ;
    for patch in [
        PolySynthPatch::Piano,
        PolySynthPatch::Guitar,
        PolySynthPatch::TinePiano,
        PolySynthPatch::Vibes,
        PolySynthPatch::UprightBass,
        PolySynthPatch::Pluck,
    ] {
        let mut onset_hf_energy = 0.0_f32;
        let mut tail_hf_energy = 0.0_f32;
        let mut prev_onset = OscillatorVoice::generate_waveform_scalar(
            patch,
            0.0,
            0.5,
            dt,
            0.001,
            GENERATOR_SAMPLE_RATE_HZ,
        );
        let mut prev_tail = OscillatorVoice::generate_waveform_scalar(
            patch,
            100.0,
            0.5,
            dt,
            0.450,
            GENERATOR_SAMPLE_RATE_HZ,
        );
        for k in 1..256 {
            let p = k as f32 * dt;
            let cur_onset = OscillatorVoice::generate_waveform_scalar(
                patch,
                p,
                0.5,
                dt,
                0.001 + p / 220.0,
                GENERATOR_SAMPLE_RATE_HZ,
            );
            let cur_tail = OscillatorVoice::generate_waveform_scalar(
                patch,
                100.0 + p,
                0.5,
                dt,
                0.450 + p / 220.0,
                GENERATOR_SAMPLE_RATE_HZ,
            );
            let d_on = cur_onset - prev_onset;
            let d_tail = cur_tail - prev_tail;
            onset_hf_energy += d_on * d_on;
            tail_hf_energy += d_tail * d_tail;
            prev_onset = cur_onset;
            prev_tail = cur_tail;
        }
        assert!(
            onset_hf_energy > tail_hf_energy * 1.15,
            "Plucked/struck patch {patch:?} should have brighter attack transient than late tail: onset_hf={onset_hf_energy}, tail_hf={tail_hf_energy}"
        );
    }
}

#[test]
fn test_poly_synth_node_set_parameter_forwards_to_state_and_voices() {
    use crate::graph::{DataValue, GraphNode};
    let mut node = crate::modules::poly_synth::PolySynthNode::new(8);
    node.set_parameter("unison", DataValue::Control(0.45));
    node.set_parameter("detune", DataValue::Control(0.18));
    node.set_parameter("glide", DataValue::Control(0.04));
    node.set_parameter("env_mod", DataValue::Control(0.35));
    node.set_parameter("mix", DataValue::Control(0.30));

    assert_eq!(node.get_parameter("unison"), Some(DataValue::Control(0.45)));
    assert_eq!(node.get_parameter("detune"), Some(DataValue::Control(0.18)));
    assert_eq!(node.get_parameter("glide"), Some(DataValue::Control(0.04)));
    assert_eq!(
        node.get_parameter("filter_env_amount"),
        Some(DataValue::Control(0.35))
    );
    assert_eq!(node.get_parameter("mix"), Some(DataValue::Control(0.30)));
}

#[test]
fn regression_resonance_zero_maps_to_butterworth_q() {
    // Regression: previously `resonance: 0.0` mapped to `Q = 0.5` (critically damped dual-real-pole),
    // which rolled off -6 dB at cutoff and muffled acoustic transients. `resonance: 0.0` must map
    // to Butterworth maximally-flat `Q = 0.7071`.
    let q0 = crate::dsp::filter::resonance_to_svf_q(0.0);
    assert!(
        (q0 - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3,
        "Expected Butterworth Q ~ FRAC_1_SQRT_2 at resonance=0.0, got {q0}"
    );
    let q_high = crate::dsp::filter::resonance_to_svf_q(0.8);
    assert!(q_high > 5.0, "High resonance should increase Q: {q_high}");
}

#[test]
fn regression_same_note_retrigger_preserves_is_fast_release_across_update_params() {
    // Regression: in `PolySynthNode::process`, retriggering an already-active MIDI note previously
    // set `osc.release = FAST_RELEASE_TIME` directly without setting `osc.is_fast_release = true`,
    // so `voice.update_params(&self.state)` on the very same block overwrote `osc.release` back
    // to the slow patch release (e.g. 520ms), causing overlapping same-note comb-filtering.
    use crate::{
        constants::FAST_RELEASE_TIME,
        modules::poly_synth::{state::PolySynthState, voice::PolyVoice},
    };

    let state = PolySynthState {
        release: 0.52,
        ..PolySynthState::default()
    };

    let mut poly_voice = PolyVoice::from_oscillator(OscillatorVoice::new(
        PolySynthPatch::Guitar,
        440.0,
        0.9,
        44100.0,
    ));
    poly_voice.init_from_state(&state, None);

    // Same-note retrigger calls `poly_voice.trigger_release_fast()` followed by
    // `poly_voice.update_params(&state)` in the per-block voice loop.
    poly_voice.trigger_release_fast();
    poly_voice.update_params(&state);

    let PolyVoice::Oscillator(osc) = &poly_voice else {
        panic!("Expected Oscillator voice");
    };
    assert!(
        osc.is_fast_release,
        "Expected trigger_release_fast() to set is_fast_release = true"
    );
    assert!(
        osc.release <= FAST_RELEASE_TIME + 1e-6,
        "Expected fast release time <= {FAST_RELEASE_TIME}, got {} after update_params",
        osc.release
    );
}

#[test]
fn regression_acoustic_pitch_contour_and_continuous_decay_without_organ_shelf() {
    // 1. Acoustic pitch contour: plucked strings start slightly sharp from pluck displacement,
    // horns/sax scoop up from flat during lip/reed lock, and expressive vibrato engages after 100ms.
    let guitar_onset = OscillatorVoice::acoustic_pitch_ratio(PolySynthPatch::Guitar, 0.0);
    let guitar_settled = OscillatorVoice::acoustic_pitch_ratio(PolySynthPatch::Guitar, 0.06);
    assert!(
        guitar_onset > 1.003 && guitar_onset > guitar_settled,
        "Guitar onset should start sharp from pluck tension: onset={guitar_onset}, settled={guitar_settled}"
    );

    let horns_onset = OscillatorVoice::acoustic_pitch_ratio(PolySynthPatch::Horns, 0.0);
    let horns_settled = OscillatorVoice::acoustic_pitch_ratio(PolySynthPatch::Horns, 0.07);
    assert!(
        horns_onset < 0.992 && horns_onset < horns_settled,
        "Horns onset should scoop up from below: onset={horns_onset}, settled={horns_settled}"
    );

    // Delayed vibrato depth on Horns should exceed +-8 cents (> 0.009 peak-to-peak ratio excursion) after 250ms
    let mut min_ratio = f32::MAX;
    let mut max_ratio = f32::MIN;
    for step in 0..100 {
        let t = 0.25 + step as f32 * 0.002;
        let r = OscillatorVoice::acoustic_pitch_ratio(PolySynthPatch::Horns, t);
        min_ratio = min_ratio.min(r);
        max_ratio = max_ratio.max(r);
    }
    assert!(
        (max_ratio - min_ratio) > 0.009,
        "Horns delayed vibrato excursion should be musical (>0.009 peak-to-peak), got {}",
        max_ratio - min_ratio
    );

    // 2. Plucked/struck resonators must compensate for LiteEnvelope's LN_001 (-6.91) time constant
    // so a 500ms decay does not collapse to a flat organ sustain shelf in 80ms.
    let mut voice = OscillatorVoice::new(PolySynthPatch::Guitar, 220.0, 0.9, 44100.0);
    voice.attack = 0.003;
    voice.decay = 0.50;
    voice.sustain = 0.22;
    voice.release = 0.35;
    voice.setup_envelopes(44100.0);

    // Advance 120ms (5,292 samples): envelope must still be actively decaying well above 0.30,
    // not already sitting flat on a 0.22 sustain shelf.
    let mut env_120ms = 0.0;
    for _ in 0..(44100 * 12 / 100) {
        env_120ms = voice.envelope.process();
    }
    // Advance to 450ms: envelope must continue decaying smoothly (env_120ms > env_450ms + 0.15)
    let mut env_450ms = 0.0;
    for _ in 0..(44100 * 33 / 100) {
        env_450ms = voice.envelope.process();
    }
    assert!(
        env_120ms > 0.30 && env_120ms > env_450ms + 0.15,
        "Guitar envelope should decay continuously from 120ms ({env_120ms}) to 450ms ({env_450ms}) instead of sitting on a flat organ shelf"
    );
}

#[test]
fn regression_effective_cutoff_positive_key_tracking_and_open_harmonics() {
    let sample_rate = 44100.0;
    let mut voice_low = OscillatorVoice::new(PolySynthPatch::Guitar, 220.0, 0.85, sample_rate);
    voice_low.cutoff = 4000.0;

    let mut voice_high = OscillatorVoice::new(PolySynthPatch::Guitar, 659.25, 0.85, sample_rate);
    voice_high.cutoff = 4000.0;

    let fc_low = voice_low.effective_cutoff(0.60, 0.25, sample_rate);
    let fc_high = voice_high.effective_cutoff(0.60, 0.25, sample_rate);

    assert!(
        fc_high > fc_low * 1.25,
        "Higher notes (E5=659Hz, fc={fc_high}) must key-track to a more open cutoff than lower notes (A3=220Hz, fc={fc_low})"
    );
    assert!(
        fc_high >= 659.25 * 6.0,
        "E5 effective cutoff ({fc_high} Hz) must stay open above at least 6x fundamental ({} Hz)",
        659.25 * 6.0
    );
}

#[test]
fn regression_effective_cutoff_high_acoustic_note_does_not_panic() {
    // Acoustic patches floor the cutoff at up to 12.5x the fundamental. For very high
    // notes that floor exceeded MAX_CUTOFF_HZ and `f32::clamp(min > max)` panicked
    // (high-octave acoustic voice cutoff floor).
    const SAMPLE_RATE_HZ: f32 = 44100.0;
    const HIGH_NOTE_HZ: f32 = 2093.0;
    const FULL_VELOCITY: f32 = 1.0;
    const NOTE_AGE_SEC: f32 = 0.1;
    for patch in [
        PolySynthPatch::Piano,
        PolySynthPatch::Vibes,
        PolySynthPatch::Pluck,
        PolySynthPatch::Strings,
    ] {
        let voice = OscillatorVoice::new(patch, HIGH_NOTE_HZ, FULL_VELOCITY, SAMPLE_RATE_HZ);
        let fc = voice.effective_cutoff(0.0, 1.0, NOTE_AGE_SEC);
        assert!(
            fc.is_finite() && fc <= crate::constants::MAX_CUTOFF_HZ,
            "{patch:?} cutoff {fc} must stay finite and <= MAX_CUTOFF_HZ"
        );
    }
}

#[test]
fn regression_scalar_simd_parity_and_damper_release_articulation() {
    // 1. Verify scalar and SIMD waveform generation match closely at note_age_sec = 0.35s
    // without linear `note_age_sec * 3.0` pitch-ramp divergence or 8-sample staircase jumps.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    {
        let dt = 220.0 / GENERATOR_SAMPLE_RATE_HZ;
        let dt_simd = f32x8::splat(dt);
        let phases = [14.10, 14.11, 14.12, 14.13, 14.14, 14.15, 14.16, 14.17];
        let phases_simd = f32x8::from_array(phases);
        for patch in [
            PolySynthPatch::Piano,
            PolySynthPatch::Guitar,
            PolySynthPatch::TinePiano,
            PolySynthPatch::Vibes,
            PolySynthPatch::UprightBass,
            PolySynthPatch::Horns,
            PolySynthPatch::Sax,
            PolySynthPatch::Accordion,
        ] {
            let simd_out: [f32; 8] = OscillatorVoice::generate_waveform_simd(
                patch,
                &phases_simd,
                0.65,
                dt_simd,
                0.35,
                GENERATOR_SAMPLE_RATE_HZ,
            )
            .into();
            for (idx, &p) in phases.iter().enumerate() {
                let scalar_out = OscillatorVoice::generate_waveform_scalar(
                    patch,
                    p,
                    0.65,
                    dt,
                    0.35,
                    GENERATOR_SAMPLE_RATE_HZ,
                );
                let diff = (simd_out[idx] - scalar_out).abs();
                assert!(
                    diff < 0.025,
                    "Scalar vs SIMD mismatch for {patch:?} at lane {idx}: scalar={scalar_out}, simd={}, diff={diff}",
                    simd_out[idx]
                );
            }
        }
    }

    // 2. Verify that NoteOff damper release (`release = 0.165`) is not clamped to >= 0.68s,
    // so offbeat chord chops decay cleanly within 200ms after NoteOff.
    let sample_rate = 44100.0;
    let mut voice = OscillatorVoice::new(PolySynthPatch::TinePiano, 220.0, 0.85, sample_rate);
    voice.attack = 0.004;
    voice.decay = 0.82;
    voice.sustain = 0.10;
    voice.release = 0.165;
    voice.setup_envelopes(sample_rate);

    // Hold for 100ms, then trigger NoteOff release
    for _ in 0..(44100 / 10) {
        voice.envelope.process();
    }
    let level_at_release = voice.envelope.current_level;
    voice.trigger_release();
    // Advance 180ms after NoteOff: damper must have attenuated the voice by > 85%
    let mut level_after_180ms = 0.0;
    for _ in 0..(44100 * 18 / 100) {
        level_after_180ms = voice.envelope.process();
    }
    assert!(
        level_after_180ms < level_at_release * 0.12,
        "Expected damper release (165ms) to attenuate tine-piano chord chop below 12% within 180ms, got {level_after_180ms} from {level_at_release}"
    );
}

#[test]
fn regression_velocity_drives_timbre_cutoff_and_filter_envelope() {
    let sample_rate = 44100.0;
    let mut ghost = OscillatorVoice::new(PolySynthPatch::TinePiano, 220.0, 0.30, sample_rate);
    ghost.cutoff = 3600.0;
    ghost.filter_env_amount = 1400.0; // Hz-style env_mod
    ghost.setup_envelopes(sample_rate);

    let mut accent = OscillatorVoice::new(PolySynthPatch::TinePiano, 220.0, 0.96, sample_rate);
    accent.cutoff = 3600.0;
    accent.filter_env_amount = 1400.0;
    accent.setup_envelopes(sample_rate);

    let t_ghost = ghost.effective_timbre(0.64);
    let t_accent = accent.effective_timbre(0.64);
    assert!(
        t_accent > t_ghost + 0.35,
        "Accented velocity must drive significantly brighter harmonic timbre than ghost note: ghost={t_ghost}, accent={t_accent}"
    );

    let fc_ghost = ghost.effective_cutoff(0.0, 1.0, 0.01);
    let fc_accent = accent.effective_cutoff(0.0, 1.0, 0.01);
    assert!(
        fc_accent > fc_ghost * 1.65,
        "Accented velocity must open filter cutoff by >1.65x over ghost note: ghost={fc_ghost}, accent={fc_accent}"
    );
}

#[test]
fn test_electronic_archetypes_filter_mapping_and_pad_pluck_simd_parity() {
    use crate::{data_model::NodeState, modules::poly_synth::state::PolySynthState};

    for alias in [
        "#acid", "#stab", "#chord", "#lead", "#rave", "#reese", "#bass",
    ] {
        assert_eq!(
            PolySynthPatch::from_name(alias),
            Some(PolySynthPatch::Saw),
            "Alias {alias} should resolve to PolySynthPatch::Saw"
        );
    }
    for ss_alias in ["#supersaw", "#hypersaw"] {
        assert_eq!(
            PolySynthPatch::from_name(ss_alias),
            Some(PolySynthPatch::Supersaw),
            "Alias {ss_alias} should resolve to PolySynthPatch::Supersaw"
        );
    }

    assert_eq!(
        PolySynthFilterType::from_f32(4.0),
        PolySynthFilterType::Ladder12
    );
    assert_eq!(
        PolySynthFilterType::from_f32(5.0),
        PolySynthFilterType::Ladder24
    );
    assert_eq!(
        PolySynthFilterType::from_f32(6.0),
        PolySynthFilterType::Korg35
    );
    assert_eq!(
        PolySynthFilterType::from_f32(7.0),
        PolySynthFilterType::Korg35Hp
    );
    assert_eq!(
        PolySynthFilterType::from_f32(8.0),
        PolySynthFilterType::Diode
    );

    let mut state = PolySynthState::default();
    state.set_parameter("spread", crate::graph::DataValue::Control(0.8));
    state.set_parameter("drive", crate::graph::DataValue::Control(1.2));
    assert!(state.unison >= 0.5);
    assert!(state.timbre >= 0.4);

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    {
        let dt = 220.0 / GENERATOR_SAMPLE_RATE_HZ;
        let dt_simd = f32x8::splat(dt);
        let phases = [3.10, 3.18, 3.26, 3.34, 3.42, 3.50, 3.58, 3.66];
        let phases_simd = f32x8::from_array(phases);
        for patch in [PolySynthPatch::Pad, PolySynthPatch::Pluck] {
            let simd_out: [f32; 8] = OscillatorVoice::generate_waveform_simd(
                patch,
                &phases_simd,
                0.72,
                dt_simd,
                0.12,
                GENERATOR_SAMPLE_RATE_HZ,
            )
            .into();
            for (idx, &p) in phases.iter().enumerate() {
                let scalar_out = OscillatorVoice::generate_waveform_scalar(
                    patch,
                    p,
                    0.72,
                    dt,
                    0.12,
                    GENERATOR_SAMPLE_RATE_HZ,
                );
                let diff = (simd_out[idx] - scalar_out).abs();
                assert!(
                    diff < 0.025,
                    "Scalar vs SIMD mismatch for {patch:?} at lane {idx}: scalar={scalar_out}, simd={}, diff={diff}",
                    simd_out[idx]
                );
            }
        }
    }
}

#[test]
fn test_pad_unison_and_modulus_wrap_continuity() {
    let dt = 220.0 / GENERATOR_SAMPLE_RATE_HZ;
    // Across the 2048.0 CONT_PHASE_MODULUS boundary, Pad must not have a phase-wrap jump
    let at_base = OscillatorVoice::generate_waveform_scalar(
        PolySynthPatch::Pad,
        0.25,
        0.5,
        dt,
        4.0,
        GENERATOR_SAMPLE_RATE_HZ,
    );
    let at_modulus = OscillatorVoice::generate_waveform_scalar(
        PolySynthPatch::Pad,
        2048.25,
        0.5,
        dt,
        4.0,
        GENERATOR_SAMPLE_RATE_HZ,
    );
    assert!(
        (at_modulus - at_base).abs() < 1e-3,
        "Pad dyadic detune ratios must be periodic modulo CONT_PHASE_MODULUS=2048: base={at_base}, mod={at_modulus}"
    );
    let u = OscillatorVoice::generate_unison_scalar(
        PolySynthPatch::Pad,
        1.25,
        0.5,
        dt,
        0.5,
        GENERATOR_SAMPLE_RATE_HZ,
    );
    assert!(u.is_finite() && u.abs() <= 1.0);
}

#[test]
fn test_poly_synth_dark_cutoff_respected_below_default_acoustic_cutoff() {
    let sample_rate = 44100.0;
    let mut voice_dark = OscillatorVoice::new(PolySynthPatch::TinePiano, 523.25, 0.90, sample_rate);
    voice_dark.cutoff = 900.0;

    let mut voice_bright =
        OscillatorVoice::new(PolySynthPatch::TinePiano, 523.25, 0.90, sample_rate);
    voice_bright.cutoff = 3600.0;

    let fc_dark = voice_dark.effective_cutoff(0.0, 1.0, 0.15);
    let fc_bright = voice_bright.effective_cutoff(0.0, 1.0, 0.15);
    assert!(
        fc_dark < fc_bright * 0.45,
        "Dark cutoff=900Hz on C5 tine-piano must produce much lower effective cutoff than 3600Hz: dark={fc_dark}, bright={fc_bright}"
    );
}
