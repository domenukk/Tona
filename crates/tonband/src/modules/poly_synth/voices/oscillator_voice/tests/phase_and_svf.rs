use super::*;
use crate::modules::poly_synth::patch::ALL_PATCHES;

#[test]
fn vibrato_ratio_is_off_by_default_and_bounded_when_enabled() {
    const RATE_HZ: f32 = 5.0;
    const DEPTH_SEMITONES: f32 = 0.5;
    const DELAY_SECONDS: f32 = 0.3;
    const SAMPLE_STEP_SECONDS: f32 = 0.002;
    const SAMPLED_STEPS: usize = 200;

    let mut voice = OscillatorVoice::new(PolySynthPatch::Saw, 440.0, 0.8, 44100.0);
    assert_eq!(
        voice.vibrato_ratio(0.5),
        1.0,
        "vibrato must be off by default"
    );

    voice.vibrato_rate = RATE_HZ;
    voice.vibrato_depth = DEPTH_SEMITONES;
    voice.vibrato_delay = DELAY_SECONDS;
    assert!(
        (voice.vibrato_ratio(0.0) - 1.0).abs() < 1e-6,
        "vibrato must fade in from zero at note onset"
    );

    let max_ratio = crate::fast_math::semitone_ratio(DEPTH_SEMITONES) + 1e-3;
    let min_ratio = crate::fast_math::semitone_ratio(-DEPTH_SEMITONES) - 1e-3;
    let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
    for step in 0..SAMPLED_STEPS {
        let ratio = voice.vibrato_ratio(DELAY_SECONDS + step as f32 * SAMPLE_STEP_SECONDS);
        assert!(
            (min_ratio..=max_ratio).contains(&ratio),
            "vibrato ratio {ratio} exceeds the configured depth"
        );
        lowest = lowest.min(ratio);
        highest = highest.max(ratio);
    }
    let full_swing = max_ratio - min_ratio;
    assert!(
        highest - lowest > 0.8 * full_swing,
        "settled vibrato must reach its full depth: swing {} of {full_swing}",
        highest - lowest
    );
}

#[test]
fn regression_high_note_harmonic_rolloff_and_cutoff_ceiling_respected() {
    const SAMPLE_RATE_HZ: f32 = 44100.0;
    let dt_a3 = 220.0 / SAMPLE_RATE_HZ;
    let dt_a5 = 880.0 / SAMPLE_RATE_HZ;

    // 1. Above A3 (220 Hz), acoustic patches must attenuate upper partials (h3..h8) relative
    // to the fundamental so high registers sound warm rather than like a static additive ringtone.
    for patch in [
        PolySynthPatch::Piano,
        PolySynthPatch::Guitar,
        PolySynthPatch::TinePiano,
        PolySynthPatch::Vibes,
        PolySynthPatch::Horns,
        PolySynthPatch::Sax,
        PolySynthPatch::Accordion,
        PolySynthPatch::Strings,
    ] {
        let mut diff_sq_a3 = 0.0_f32;
        let mut pow_a3 = 0.0_f32;
        let mut diff_sq_a5 = 0.0_f32;
        let mut pow_a5 = 0.0_f32;
        let step_phase = 1.0 / 64.0;
        let mut prev_a3 = OscillatorVoice::generate_waveform_scalar(
            patch,
            0.0,
            0.55,
            dt_a3,
            0.15,
            SAMPLE_RATE_HZ,
        );
        let mut prev_a5 = OscillatorVoice::generate_waveform_scalar(
            patch,
            0.0,
            0.55,
            dt_a5,
            0.15,
            SAMPLE_RATE_HZ,
        );
        for k in 1..256 {
            let p = k as f32 * step_phase;
            let s_a3 = OscillatorVoice::generate_waveform_scalar(
                patch,
                p,
                0.55,
                dt_a3,
                0.15,
                SAMPLE_RATE_HZ,
            );
            let s_a5 = OscillatorVoice::generate_waveform_scalar(
                patch,
                p,
                0.55,
                dt_a5,
                0.15,
                SAMPLE_RATE_HZ,
            );
            let d3 = s_a3 - prev_a3;
            let d5 = s_a5 - prev_a5;
            diff_sq_a3 += d3 * d3;
            pow_a3 += s_a3 * s_a3;
            diff_sq_a5 += d5 * d5;
            pow_a5 += s_a5 * s_a5;
            prev_a3 = s_a3;
            prev_a5 = s_a5;
        }
        let norm_hf_a3 = diff_sq_a3 / pow_a3.max(1e-6);
        let norm_hf_a5 = diff_sq_a5 / pow_a5.max(1e-6);
        assert!(
            norm_hf_a5 < norm_hf_a3 * 0.85,
            "{patch:?} at A5 (880Hz) must have warmer per-cycle harmonic roll-off than A3 (220Hz): a5={norm_hf_a5}, a3={norm_hf_a3}"
        );
    }

    // 2. When cutoff_auto sweeps a voice down (e.g. 0.25), effective_cutoff must not be forced
    // above `self.cutoff` by an unclamped `12.5 * freq_hz` open floor on high notes.
    let mut voice_a5 = OscillatorVoice::new(PolySynthPatch::Sax, 880.0, 0.90, SAMPLE_RATE_HZ);
    voice_a5.cutoff = 2400.0;
    let fc_swept = voice_a5.effective_cutoff(0.0, 0.25, 0.30);
    assert!(
        fc_swept <= voice_a5.cutoff,
        "Swept cutoff ({fc_swept} Hz) on A5 Sax must never exceed voice.cutoff ({} Hz)",
        voice_a5.cutoff
    );
}

#[test]
fn every_tonal_patch_is_continuous_across_the_phase_modulus_wrap() {
    // `cont_phase` wraps every CONT_PHASE_MODULUS fundamental cycles (~1 s at C7, ~8 s at C4).
    // A partial or detune ratio that is not a multiple of 1 / CONT_PHASE_MODULUS jumps there,
    // so a held note clicks once per wrap. Sample both sides of the wrap at the same offset.
    const MODULUS: f32 = CONT_PHASE_MODULUS_F32;
    const PROBE_PHASES: [f32; 3] = [0.125, 0.375, 0.8125];
    const NOTE_AGE_SEC: f32 = 0.7;
    const WRAP_TOLERANCE: f32 = 0.02;
    let dt = 261.63 / GENERATOR_SAMPLE_RATE_HZ;
    let mut wrap_jumps = alloc::vec::Vec::new();
    for patch in ALL_PATCHES {
        for phase in PROBE_PHASES {
            let before_wrap = OscillatorVoice::generate_waveform_scalar(
                patch,
                phase,
                0.5,
                dt,
                NOTE_AGE_SEC,
                GENERATOR_SAMPLE_RATE_HZ,
            );
            let after_wrap = OscillatorVoice::generate_waveform_scalar(
                patch,
                phase + MODULUS,
                0.5,
                dt,
                NOTE_AGE_SEC,
                GENERATOR_SAMPLE_RATE_HZ,
            );
            if (before_wrap - after_wrap).abs() >= WRAP_TOLERANCE {
                wrap_jumps.push(alloc::format!(
                    "{patch:?} @ phase {phase}: {before_wrap} vs {after_wrap}"
                ));
            }
        }
    }
    assert!(
        wrap_jumps.is_empty(),
        "patches must be periodic modulo CONT_PHASE_MODULUS (use dyadic k / 2048 ratios): {wrap_jumps:#?}"
    );
}

/// Renders a held note sample by sample through the scalar voice path.
fn render_held_note_scalar(voice: &mut OscillatorVoice, frames: usize) -> alloc::vec::Vec<f32> {
    let mut output = alloc::vec![0.0; frames];
    for frame in 0..frames {
        voice.process_scalar_sample(&mut output, frame, 0, None, 0);
    }
    output
}

/// Renders a held note in 8-sample blocks through the SIMD voice path.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
fn render_held_note_simd(voice: &mut OscillatorVoice, frames: usize) -> alloc::vec::Vec<f32> {
    let mut output = alloc::vec![0.0; frames];
    let mut frame = 0;
    while frame + SIMD_BLOCK_SAMPLES <= frames {
        frame += voice.process_simd_block(&mut output, frame, 0, None, 0);
    }
    output.truncate(frame);
    output
}

/// Largest deviation from the sinusoid recurrence `x[n+1] + x[n-1] = 2 cos(w) x[n]`, relative
/// to the peak. Near-unison sines satisfy it to ~1e-4; a phase jump of `d` cycles in a component
/// of amplitude `a` breaks it by up to `2 a sin(pi d)`.
fn max_recurrence_residual(signal: &[f32], cycles_per_sample: f32) -> f32 {
    let twice_cos = 2.0 * libm::cosf(core::f32::consts::TAU * cycles_per_sample);
    let peak = signal
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    let residual = signal
        .windows(3)
        .map(|window| (window[2] + window[0] - twice_cos * window[1]).abs())
        .fold(0.0_f32, f32::max);
    residual / peak
}

#[test]
fn detuned_secondary_and_unison_stay_continuous_across_every_phase_wrap() {
    const SAMPLE_RATE: f32 = 48_000.0;
    // Low enough that the post-filter saturation harmonics barely disturb the recurrence.
    const NOTE_HZ: f32 = 500.0;
    // Fine detune whose ratio times the phase modulus is far from an integer.
    const DETUNE_SEMITONES: f32 = 0.07;
    const OSC_MIX: f32 = 0.5;
    const UNISON: f32 = 0.6;
    const ATTACK_SECONDS: f32 = 0.005;
    const SETTLE_SECONDS: f32 = 0.3;
    // Covers the main wrap and every sub-oscillator wrap (all ratios lie within 1 %).
    const WRAP_COVERAGE: f32 = 1.05;
    const MAX_RELATIVE_RESIDUAL: f32 = 0.02;
    type Renderer = fn(&mut OscillatorVoice, usize) -> alloc::vec::Vec<f32>;

    let frames_per_wrap = CONT_PHASE_MODULUS_F32 * SAMPLE_RATE / NOTE_HZ;
    let frames = (frames_per_wrap * WRAP_COVERAGE) as usize;
    let settle_frames = (SETTLE_SECONDS * SAMPLE_RATE) as usize;
    let renderers: &[(&str, Renderer)] = &[
        ("scalar", render_held_note_scalar),
        #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
        ("simd", render_held_note_simd),
    ];

    for &(path, render) in renderers {
        let mut voice = OscillatorVoice::new(PolySynthPatch::Sine, NOTE_HZ, 0.8, SAMPLE_RATE);
        voice.waveform_secondary = Some(PolySynthPatch::Sine);
        voice.osc_mix_smoother = crate::graph::GraphParameterSmoother::new(OSC_MIX);
        voice.osc_detune_smoother = crate::graph::GraphParameterSmoother::new(DETUNE_SEMITONES);
        voice.unison = UNISON;
        voice.unison_smoother = crate::graph::GraphParameterSmoother::new(UNISON);
        voice.attack = ATTACK_SECONDS;
        voice.sustain = 1.0;
        voice.setup_envelopes(SAMPLE_RATE);

        let output = render(&mut voice, frames);
        let residual = max_recurrence_residual(&output[settle_frames..], NOTE_HZ / SAMPLE_RATE);
        assert!(
            residual < MAX_RELATIVE_RESIDUAL,
            "{path}: secondary/unison phase jumped (relative recurrence residual {residual})"
        );
    }
}

#[test]
fn zero_detune_secondary_stays_phase_locked_after_a_voice_start_phase() {
    const SAMPLE_RATE: f32 = 48_000.0;
    const NOTE_HZ: f32 = 220.0;
    const OSC_MIX: f32 = 0.5;
    // Start phase the node gives its second voice (golden-ratio spread).
    const START_PHASE: f64 = 0.381_966_011_25;
    const FRAMES: usize = 4_800;
    const MAX_DEVIATION: f32 = 1e-4;
    type Renderer = fn(&mut OscillatorVoice, usize) -> alloc::vec::Vec<f32>;

    let renderers: &[(&str, Renderer)] = &[
        ("scalar", render_held_note_scalar),
        #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
        ("simd", render_held_note_simd),
    ];

    for &(path, render) in renderers {
        let render_voice = |secondary: Option<PolySynthPatch>| {
            let mut voice = OscillatorVoice::new(PolySynthPatch::Sine, NOTE_HZ, 0.8, SAMPLE_RATE);
            voice.waveform_secondary = secondary;
            voice.osc_mix_smoother = crate::graph::GraphParameterSmoother::new(OSC_MIX);
            voice.set_start_phase(START_PHASE);
            voice.sustain = 1.0;
            voice.setup_envelopes(SAMPLE_RATE);
            render(&mut voice, FRAMES)
        };
        let main_only = render_voice(None);
        let doubled = render_voice(Some(PolySynthPatch::Sine));
        let deviation = main_only
            .iter()
            .zip(&doubled)
            .map(|(main, both)| (main - both).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            deviation < MAX_DEVIATION,
            "{path}: a zero-detune secondary must double the main oscillator in phase (max deviation {deviation})"
        );
    }
}

/// Natural log of the amp envelope level a fixed time into a sustain-free pluck at `note_hz`.
fn pluck_envelope_log_level(note_hz: f32, decay_keytrack: f32) -> f32 {
    const SAMPLE_RATE: f32 = 44_100.0;
    const VELOCITY: f32 = 0.8;
    const ATTACK_SECONDS: f32 = 0.000_5;
    const DECAY_SECONDS: f32 = 0.8;
    const PROBE_SECONDS: f32 = 0.3;

    let mut voice = OscillatorVoice::new(PolySynthPatch::Pluck, note_hz, VELOCITY, SAMPLE_RATE);
    voice.attack = ATTACK_SECONDS;
    voice.decay = DECAY_SECONDS;
    voice.sustain = 0.0;
    voice.decay_keytrack = decay_keytrack;
    voice.setup_envelopes(SAMPLE_RATE);
    let mut level = 0.0;
    for _ in 0..(PROBE_SECONDS * SAMPLE_RATE) as usize {
        level = voice.envelope.process();
    }
    libm::logf(level)
}

#[test]
fn decay_keytrack_shortens_the_amp_decay_of_higher_notes() {
    const FULL_TRACKING: f32 = 1.0;
    const MAX_RELATIVE_ERROR: f32 = 0.08;
    let octave_up_hz = 2.0 * KEYTRACK_REFERENCE_HZ;
    let octave_down_hz = 0.5 * KEYTRACK_REFERENCE_HZ;

    // The log level grows linearly with time / decay, so its ratio is the inverse decay ratio.
    let flat_ratio = pluck_envelope_log_level(octave_up_hz, 0.0)
        / pluck_envelope_log_level(KEYTRACK_REFERENCE_HZ, 0.0);
    assert!(
        (flat_ratio - 1.0).abs() < MAX_RELATIVE_ERROR,
        "decay_keytrack = 0 must keep the decay pitch-independent (log-level ratio {flat_ratio})"
    );

    let reference = pluck_envelope_log_level(KEYTRACK_REFERENCE_HZ, FULL_TRACKING);
    let up_ratio = pluck_envelope_log_level(octave_up_hz, FULL_TRACKING) / reference;
    let down_ratio = pluck_envelope_log_level(octave_down_hz, FULL_TRACKING) / reference;
    assert!(
        (up_ratio / 2.0 - 1.0).abs() < MAX_RELATIVE_ERROR,
        "decay_keytrack = 1 must halve the decay one octave up (log-level ratio {up_ratio}, want 2)"
    );
    assert!(
        (down_ratio / 0.5 - 1.0).abs() < MAX_RELATIVE_ERROR,
        "decay_keytrack = 1 must double the decay one octave down (log-level ratio {down_ratio}, want 0.5)"
    );
}

#[test]
fn test_glide_convergence_is_sample_rate_invariant() {
    fn freq_after_30ms(sr: f32) -> f32 {
        let mut voice = OscillatorVoice::new(PolySynthPatch::Saw, 220.0, 0.85, sr);
        voice.glide = 0.5;
        voice.target_phase_inc = 440.0 / sr;
        let frames = (0.030 * sr) as usize;
        for _ in 0..frames {
            voice.apply_glide();
        }
        voice.phase_inc * sr
    }

    let f_44k = freq_after_30ms(44_100.0);
    let f_96k = freq_after_30ms(96_000.0);
    assert!(
        (f_44k - f_96k).abs() < 2.5,
        "Glide frequency after 30 ms must be sample-rate invariant: 44.1kHz={f_44k:.2} Hz, 96kHz={f_96k:.2} Hz"
    );
}

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[test]
fn test_pitch_envelope_engages_on_first_simd_block() {
    let sr = 44_100.0;
    let mut voice_pitched = OscillatorVoice::new(PolySynthPatch::Sine, 110.0, 0.9, sr);
    voice_pitched.pitch_attack = 0.0005;
    voice_pitched.pitch_decay = 0.080;
    voice_pitched.pitch_sustain = 0.0;
    voice_pitched.pitch_env_amount = 12.0;
    voice_pitched.setup_envelopes(sr);

    let mut voice_unpitched = OscillatorVoice::new(PolySynthPatch::Sine, 110.0, 0.9, sr);
    voice_unpitched.pitch_env_amount = 0.0;
    voice_unpitched.setup_envelopes(sr);

    let mut out_pitched = [0.0_f32; 8];
    let mut out_unpitched = [0.0_f32; 8];
    voice_pitched.process_simd_block(&mut out_pitched, 0, 0, None, 0);
    voice_unpitched.process_simd_block(&mut out_unpitched, 0, 0, None, 0);

    assert!(
        voice_pitched
            .cont_phase
            .abs_diff(voice_unpitched.cont_phase)
            > (1_u64 << 43),
        "Fast-attack pitch envelope (+12 st) must advance phase faster on the first 8-sample SIMD block: pitched={}, unpitched={}",
        voice_pitched.cont_phase,
        voice_unpitched.cont_phase
    );
}

#[test]
fn test_short_pulse_and_saw_decays_are_not_stretched_to_380ms() {
    let sr = 44_100.0;
    for patch in [PolySynthPatch::Pulse, PolySynthPatch::Saw] {
        let mut voice = OscillatorVoice::new(patch, 440.0, 0.9, sr);
        voice.attack = 0.002;
        voice.decay = 0.050;
        voice.sustain = 0.08;
        voice.setup_envelopes(sr);

        let mut env_at_120ms = 1.0_f32;
        for _ in 0..(0.120 * sr) as usize {
            env_at_120ms = voice.envelope.process();
        }
        assert!(
            env_at_120ms < 0.12,
            "Short 50 ms {patch:?} pluck must decay close to its 0.08 sustain by 120 ms, got {env_at_120ms}"
        );
    }
}

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[test]
fn test_simd_filter_sweep_matches_scalar_without_zero_fc_lane_artifacts() {
    let sr = 44_100.0;
    let mut voice_simd = OscillatorVoice::new(PolySynthPatch::Saw, 220.0, 0.9, sr);
    voice_simd.cutoff = 2_400.0;
    voice_simd.resonance = 0.25;
    voice_simd.filter_attack = 0.001;
    voice_simd.filter_decay = 0.040;
    voice_simd.filter_sustain = 0.0;
    voice_simd.filter_env_amount = 0.65;
    voice_simd.setup_envelopes(sr);

    let mut voice_scalar = OscillatorVoice::new(PolySynthPatch::Saw, 220.0, 0.9, sr);
    voice_scalar.cutoff = 2_400.0;
    voice_scalar.resonance = 0.25;
    voice_scalar.filter_attack = 0.001;
    voice_scalar.filter_decay = 0.040;
    voice_scalar.filter_sustain = 0.0;
    voice_scalar.filter_env_amount = 0.65;
    voice_scalar.setup_envelopes(sr);

    let mut out_simd = [0.0_f32; 64];
    let mut out_scalar = [0.0_f32; 64];
    for chunk in 0..8 {
        let offset = chunk * 8;
        voice_simd.process_simd_block(&mut out_simd, offset, offset as i64, None, 0);
        for s in 0..8 {
            voice_scalar.process_scalar_sample(
                &mut out_scalar,
                offset + s,
                (offset + s) as i64,
                None,
                0,
            );
        }
    }
    let max_diff = out_simd
        .iter()
        .zip(out_scalar.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_diff < 0.05,
        "SIMD 8-lane SVF filter sweep must closely track scalar per-sample SVF without zeroed intermediate fc_lanes: max_diff={max_diff}"
    );
}

#[test]
fn test_high_q_svf_filter_state_swings_cleanly_above_two_without_hard_clamp_corners() {
    let sr = 48_000.0_f32;
    let sr_inv = 1.0_f32 / sr;
    let fc = 1_000.0_f32;
    let resonance = 0.85_f32;
    let q = crate::dsp::filter::resonance_to_svf_q(resonance);
    assert!(q > 6.0, "resonance=0.85 must produce Q > 6.0, got {q}");

    let mut state = VoiceSvfState::default();
    state.update_coeffs(fc, q, sr_inv);

    let omega = core::f64::consts::TAU * f64::from(fc) / f64::from(sr);
    let mut max_abs_ic2eq = 0.0_f32;
    let mut steady = [0.0_f64; 256];

    for n in 0..512usize {
        let x = (0.8 * libm::sin(omega * (n as f64))) as f32;
        let y = state.step_topology(x, PolySynthFilterType::SvfLp, 0.0);
        assert!(y.is_finite(), "SVF output must remain finite at sample {n}");
        max_abs_ic2eq = max_abs_ic2eq.max(state.ic2eq.abs());
        if n >= 256 {
            steady[n - 256] = f64::from(y);
        }
    }

    assert!(
        max_abs_ic2eq > 3.5,
        "High-Q (Q={q:.2}) linear SVF integrator state ic2eq must swing above 3.5 without hard .clamp(-2.0, 2.0) truncation, got max_abs_ic2eq={max_abs_ic2eq:.4}"
    );

    let peak_y = steady.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
    let mut max_d2 = 0.0_f64;
    for i in 2..steady.len() {
        let d2 = (steady[i] - 2.0 * steady[i - 1] + steady[i - 2]).abs();
        max_d2 = max_d2.max(d2);
    }
    let normalized_d2 = max_d2 / peak_y.max(1e-9);
    // Exact 1 kHz sine curvature at 48 kHz is omega^2 ≈ 0.01714; C^0 hard clamping spikes > 0.06.
    assert!(
        normalized_d2 < 0.025,
        "High-Q SVF output must remain C^2 smooth without hard-clamp corner kinks: normalized |Δ²y|={normalized_d2:.5} (peak_y={peak_y:.3})"
    );

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    {
        let mut voice = OscillatorVoice::new(PolySynthPatch::Sine, fc, 1.0, sr);
        voice.resonance = resonance;
        voice.filter_type = PolySynthFilterType::SvfLp;
        let fc_lanes = [fc; 8];
        let mut max_simd_ic2eq = 0.0_f32;
        for blk in 0..64usize {
            let mut in_lanes = [0.0_f32; 8];
            for (lane, slot) in in_lanes.iter_mut().enumerate() {
                let n = blk * 8 + lane;
                *slot = (0.8 * libm::sin(omega * (n as f64))) as f32;
            }
            let out = voice.apply_simd_svf_filter(f32x8::from_array(in_lanes), &fc_lanes, 0.0);
            let out_arr: [f32; 8] = out.into();
            assert!(out_arr.iter().all(|s| s.is_finite()));
            max_simd_ic2eq = max_simd_ic2eq.max(voice.svf_state.ic2eq.abs());
        }
        assert!(
            max_simd_ic2eq > 3.5,
            "SIMD high-Q SVF integrator state ic2eq must also swing above 3.5 without .clamp(-2.0, 2.0), got {max_simd_ic2eq:.4}"
        );
    }
}

#[test]
fn test_ladder24_high_resonance_self_oscillation_peak_and_sub_ms_attack_floor() {
    use crate::{
        data_model::NodeState, graph::DataValue, modules::poly_synth::state::PolySynthState,
    };

    const SAMPLE_RATE_HZ: f32 = 48_000.0;
    const CUTOFF_HZ: f32 = 1_200.0;
    const PASSBAND_PROBE_HZ: f32 = 180.0;
    const LOW_RESONANCE: f32 = 0.20;
    const HIGH_RESONANCE: f32 = 0.96;
    const DRIVE_AMPLITUDE: f64 = 0.02;
    const TOTAL_SAMPLES: usize = 2_048;
    const SETTLE_SAMPLES: usize = 1_024;
    const MIN_PEAK_PROMINENCE_GAIN_DB: f64 = 20.0;
    const SUB_MS_ATTACK_SECS: f32 = 0.0002;
    const SUB_MS_TOLERANCE: f32 = 1e-6;

    let measure_scalar_prominence_db = |resonance: f32| -> f64 {
        let q = crate::dsp::filter::resonance_to_svf_q(resonance);
        let sr_inv = 1.0 / SAMPLE_RATE_HZ;
        let measure_rms = |probe_hz: f32| -> f64 {
            let mut svf = VoiceSvfState::default();
            svf.update_coeffs(CUTOFF_HZ, q, sr_inv);
            let omega = core::f64::consts::TAU * f64::from(probe_hz) / f64::from(SAMPLE_RATE_HZ);
            let mut sum_sq = 0.0_f64;
            for n in 0..TOTAL_SAMPLES {
                let x = (DRIVE_AMPLITUDE * libm::sin(omega * (n as f64))) as f32;
                let y = svf.step_topology(x, PolySynthFilterType::Ladder24, 0.0);
                assert!(
                    y.is_finite(),
                    "Ladder24 scalar output must remain finite at sample {n} (res={resonance})"
                );
                if n >= SETTLE_SAMPLES {
                    let yf = f64::from(y);
                    sum_sq += yf * yf;
                }
            }
            libm::sqrt(sum_sq / ((TOTAL_SAMPLES - SETTLE_SAMPLES) as f64))
        };
        let rms_cutoff = measure_rms(CUTOFF_HZ);
        let rms_passband = measure_rms(PASSBAND_PROBE_HZ);
        20.0 * libm::log10(rms_cutoff / rms_passband.max(1e-12))
    };

    let prom_low_db = measure_scalar_prominence_db(LOW_RESONANCE);
    let prom_high_db = measure_scalar_prominence_db(HIGH_RESONANCE);
    assert!(
        prom_high_db - prom_low_db > MIN_PEAK_PROMINENCE_GAIN_DB,
        "Ladder24 at res={HIGH_RESONANCE} must exceed res={LOW_RESONANCE} cutoff peak prominence by > {MIN_PEAK_PROMINENCE_GAIN_DB} dB: high={prom_high_db:.2} dB, low={prom_low_db:.2} dB"
    );

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    {
        let measure_simd_prominence_db = |resonance: f32| -> f64 {
            let measure_rms = |probe_hz: f32| -> f64 {
                let mut voice =
                    OscillatorVoice::new(PolySynthPatch::Saw, probe_hz, 1.0, SAMPLE_RATE_HZ);
                voice.resonance = resonance;
                voice.filter_type = PolySynthFilterType::Ladder24;
                let fc_lanes = [CUTOFF_HZ; 8];
                let omega =
                    core::f64::consts::TAU * f64::from(probe_hz) / f64::from(SAMPLE_RATE_HZ);
                let mut sum_sq = 0.0_f64;
                for blk in 0..(TOTAL_SAMPLES / 8) {
                    let mut in_lanes = [0.0_f32; 8];
                    for (lane, slot) in in_lanes.iter_mut().enumerate() {
                        let n = blk * 8 + lane;
                        *slot = (DRIVE_AMPLITUDE * libm::sin(omega * (n as f64))) as f32;
                    }
                    let out =
                        voice.apply_simd_svf_filter(f32x8::from_array(in_lanes), &fc_lanes, 0.0);
                    let out_arr: [f32; 8] = out.into();
                    for (lane, &s) in out_arr.iter().enumerate() {
                        assert!(
                            s.is_finite(),
                            "Ladder24 SIMD output must remain finite at block {blk} lane {lane}"
                        );
                        if blk * 8 + lane >= SETTLE_SAMPLES {
                            let sf = f64::from(s);
                            sum_sq += sf * sf;
                        }
                    }
                }
                libm::sqrt(sum_sq / ((TOTAL_SAMPLES - SETTLE_SAMPLES) as f64))
            };
            let rms_cutoff = measure_rms(CUTOFF_HZ);
            let rms_passband = measure_rms(PASSBAND_PROBE_HZ);
            20.0 * libm::log10(rms_cutoff / rms_passband.max(1e-12))
        };

        let simd_low_db = measure_simd_prominence_db(LOW_RESONANCE);
        let simd_high_db = measure_simd_prominence_db(HIGH_RESONANCE);
        assert!(
            simd_high_db - simd_low_db > MIN_PEAK_PROMINENCE_GAIN_DB,
            "SIMD Ladder24 at res={HIGH_RESONANCE} must exceed res={LOW_RESONANCE} cutoff peak prominence by > {MIN_PEAK_PROMINENCE_GAIN_DB} dB: high={simd_high_db:.2} dB, low={simd_low_db:.2} dB"
        );
    }

    let mut state = PolySynthState::default();
    state.set_parameter("attack", DataValue::Control(SUB_MS_ATTACK_SECS));
    state.set_parameter("pitch_attack", DataValue::Control(SUB_MS_ATTACK_SECS));
    assert!(
        (state.attack - SUB_MS_ATTACK_SECS).abs() < SUB_MS_TOLERANCE,
        "PolySynthState::set_parameter(\"attack\", {SUB_MS_ATTACK_SECS}) must preserve 0.2 ms sub-millisecond attack without clamping to 1.0 ms, got {}",
        state.attack
    );
    assert!(
        (state.pitch_attack - SUB_MS_ATTACK_SECS).abs() < SUB_MS_TOLERANCE,
        "PolySynthState::set_parameter(\"pitch_attack\", {SUB_MS_ATTACK_SECS}) must preserve 0.2 ms sub-millisecond pitch attack without clamping to 1.0 ms, got {}",
        state.pitch_attack
    );
}

#[must_use]
fn dft_bin_magnitude_db(samples: &[f32], freq_hz: f32, sample_rate_hz: f32) -> f64 {
    const HANN_HALF: f64 = 0.5;
    const HANN_NORM_NUM: f64 = 4.0;
    const DB_SCALE: f64 = 20.0;
    const MIN_MAG: f64 = 1e-12;

    let len = samples.len().max(1) as f64;
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate_hz);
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
    DB_SCALE * libm::log10(mag.max(MIN_MAG))
}

#[test]
fn ladder24_high_resonance_preserves_unquenched_formant_peak_on_triangle() {
    const SAMPLE_RATE_HZ: f32 = 48_000.0;
    const NOTE_B4_HZ: f32 = 493.88;
    const HARMONIC_3_HZ: f32 = 1_481.64;
    const VELOCITY: f32 = 1.0;
    const LOW_RES: f32 = 0.0;
    const HIGH_RES: f32 = 0.88;
    const TOTAL_FRAMES: usize = 2_048;
    const SETTLE_FRAMES: usize = 512;
    const MIN_RES_FORMANT_GAIN_DB: f64 = 10.0;
    const MIN_H3_TO_H1_DB: f64 = -4.0;

    let build_voice = |resonance: f32| -> OscillatorVoice {
        let mut voice = OscillatorVoice::new(
            PolySynthPatch::Triangle,
            NOTE_B4_HZ,
            VELOCITY,
            SAMPLE_RATE_HZ,
        );
        voice.filter_type = PolySynthFilterType::Ladder24;
        voice.cutoff = HARMONIC_3_HZ;
        voice.resonance = resonance;
        voice.filter_keytrack = 0.0;
        voice.sustain = 1.0;
        voice.setup_envelopes(SAMPLE_RATE_HZ);
        voice.envelope.state = crate::dsp::envelope::EnvelopeState::Sustain;
        voice.envelope.current_level = 1.0;
        voice.filter_envelope.current_level = 0.0;
        voice
    };

    let mut low_voice = build_voice(LOW_RES);
    let low_scalar = render_held_note_scalar(&mut low_voice, TOTAL_FRAMES);
    let low_rel_db =
        dft_bin_magnitude_db(&low_scalar[SETTLE_FRAMES..], HARMONIC_3_HZ, SAMPLE_RATE_HZ)
            - dft_bin_magnitude_db(&low_scalar[SETTLE_FRAMES..], NOTE_B4_HZ, SAMPLE_RATE_HZ);

    let mut high_voice = build_voice(HIGH_RES);
    let high_scalar = render_held_note_scalar(&mut high_voice, TOTAL_FRAMES);
    let high_rel_db =
        dft_bin_magnitude_db(&high_scalar[SETTLE_FRAMES..], HARMONIC_3_HZ, SAMPLE_RATE_HZ)
            - dft_bin_magnitude_db(&high_scalar[SETTLE_FRAMES..], NOTE_B4_HZ, SAMPLE_RATE_HZ);

    assert!(
        high_rel_db - low_rel_db >= MIN_RES_FORMANT_GAIN_DB,
        "Ladder24 res={HIGH_RES} must boost 3*f0 relative to f0 by >= {MIN_RES_FORMANT_GAIN_DB} dB over res={LOW_RES}: high_rel={high_rel_db:.2} dB, low_rel={low_rel_db:.2} dB"
    );
    assert!(
        high_rel_db >= MIN_H3_TO_H1_DB,
        "Ladder24 res={HIGH_RES} must preserve unquenched 3*f0 formant peak (H3 - H1 >= {MIN_H3_TO_H1_DB} dB), got {high_rel_db:.2} dB"
    );

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    {
        const MAX_SCALAR_SIMD_DIFF: f32 = 1e-4;
        let mut simd_voice = build_voice(HIGH_RES);
        let high_simd = render_held_note_simd(&mut simd_voice, TOTAL_FRAMES);
        let max_diff = high_scalar
            .iter()
            .zip(&high_simd)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff <= MAX_SCALAR_SIMD_DIFF,
            "Ladder24 scalar vs SIMD parity must hold within {MAX_SCALAR_SIMD_DIFF}, got max_diff={max_diff:.6}"
        );
    }
}

#[test]
fn geometric_saw_and_sine_timbre_drive_enriches_harmonics_monotonically() {
    const SAMPLE_RATE_HZ: f32 = 48_000.0;
    const NOTE_HZ: f32 = 220.0;
    const HARMONIC_3_HZ: f32 = 660.0;
    const CUTOFF_HZ: f32 = 4_000.0;
    const SAW_CUTOFF_HZ: f32 = 900.0;
    const SAW_UPPER_HZ: f32 = 2_640.0;
    const VELOCITY: f32 = 0.70;
    const TIMBRE_CLEAN: f32 = 0.0;
    const TIMBRE_MID: f32 = 0.45;
    const TIMBRE_DRIVEN: f32 = 0.6;
    const TOTAL_FRAMES: usize = 2_048;
    const SETTLE_FRAMES: usize = 512;
    const MIN_SINE_H3_GAIN_DB: f64 = 12.0;
    const MIN_SAW_UPPER_GAIN_DB: f64 = 1.5;
    const MAX_BOUNDED_PEAK: f32 = 1.0;

    assert_eq!(
        filter::geometric_drive(PolySynthPatch::Pulse, TIMBRE_DRIVEN),
        0.0
    );
    assert_eq!(
        filter::geometric_drive(PolySynthPatch::Piano, TIMBRE_DRIVEN),
        0.0
    );
    assert!(
        (filter::geometric_drive(PolySynthPatch::Saw, TIMBRE_DRIVEN) - TIMBRE_DRIVEN).abs() < 1e-6
    );

    let render_steady =
        |patch: PolySynthPatch, filter_type: PolySynthFilterType, cutoff: f32, timbre: f32| {
            let mut voice = OscillatorVoice::new(patch, NOTE_HZ, VELOCITY, SAMPLE_RATE_HZ);
            voice.filter_type = filter_type;
            voice.cutoff = cutoff;
            voice.resonance = 0.0;
            voice.filter_keytrack = 0.0;
            voice.timbre = timbre;
            voice.timbre_smoother = crate::graph::GraphParameterSmoother::new(timbre);
            voice.sustain = 1.0;
            voice.setup_envelopes(SAMPLE_RATE_HZ);
            voice.envelope.state = crate::dsp::envelope::EnvelopeState::Sustain;
            voice.envelope.current_level = 1.0;
            voice.filter_envelope.current_level = 0.0;
            render_held_note_scalar(&mut voice, TOTAL_FRAMES)
        };

    for filter_type in [PolySynthFilterType::SvfLp, PolySynthFilterType::Ladder24] {
        let clean = render_steady(PolySynthPatch::Sine, filter_type, CUTOFF_HZ, TIMBRE_CLEAN);
        let mid = render_steady(PolySynthPatch::Sine, filter_type, CUTOFF_HZ, TIMBRE_MID);
        let driven = render_steady(PolySynthPatch::Sine, filter_type, CUTOFF_HZ, TIMBRE_DRIVEN);
        for (label, buf) in [("clean", &clean), ("mid", &mid), ("driven", &driven)] {
            let peak = buf.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            assert!(
                peak < MAX_BOUNDED_PEAK,
                "Sine {filter_type:?} ({label}) peak must stay < {MAX_BOUNDED_PEAK}, got {peak:.4}"
            );
        }
        let h3_clean = dft_bin_magnitude_db(&clean[SETTLE_FRAMES..], HARMONIC_3_HZ, SAMPLE_RATE_HZ);
        let h3_mid = dft_bin_magnitude_db(&mid[SETTLE_FRAMES..], HARMONIC_3_HZ, SAMPLE_RATE_HZ);
        let h3_driven =
            dft_bin_magnitude_db(&driven[SETTLE_FRAMES..], HARMONIC_3_HZ, SAMPLE_RATE_HZ);
        assert!(
            h3_clean < h3_mid && h3_mid < h3_driven,
            "Sine {filter_type:?} 3rd harmonic must grow monotonically with timbre drive: clean={h3_clean:.2} dB, mid={h3_mid:.2} dB, driven={h3_driven:.2} dB"
        );
        assert!(
            h3_driven - h3_clean >= MIN_SINE_H3_GAIN_DB,
            "Sine {filter_type:?} timbre={TIMBRE_DRIVEN} must enrich 3rd harmonic by >= {MIN_SINE_H3_GAIN_DB} dB over timbre={TIMBRE_CLEAN}: clean={h3_clean:.2} dB, driven={h3_driven:.2} dB"
        );
    }

    let saw_clean = render_steady(
        PolySynthPatch::Saw,
        PolySynthFilterType::SvfLp,
        SAW_CUTOFF_HZ,
        TIMBRE_CLEAN,
    );
    let saw_driven = render_steady(
        PolySynthPatch::Saw,
        PolySynthFilterType::SvfLp,
        SAW_CUTOFF_HZ,
        TIMBRE_DRIVEN,
    );
    let saw_peak = saw_driven.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!(
        saw_peak < MAX_BOUNDED_PEAK,
        "Saw SvfLp driven peak must stay < 1.0, got {saw_peak:.4}"
    );
    let saw_up_clean =
        dft_bin_magnitude_db(&saw_clean[SETTLE_FRAMES..], SAW_UPPER_HZ, SAMPLE_RATE_HZ);
    let saw_up_driven =
        dft_bin_magnitude_db(&saw_driven[SETTLE_FRAMES..], SAW_UPPER_HZ, SAMPLE_RATE_HZ);
    assert!(
        saw_up_driven - saw_up_clean >= MIN_SAW_UPPER_GAIN_DB,
        "Saw SvfLp timbre={TIMBRE_DRIVEN} must enrich post-filter upper harmonics over timbre={TIMBRE_CLEAN}: clean={saw_up_clean:.2} dB, driven={saw_up_driven:.2} dB"
    );
}

#[test]
fn test_scalar_subblock_8_simd_parity_and_q11_53_wrap_across_2048_cycles() {
    let sr = 48_000.0_f32;

    // 1. Q11.53 continuous phase wrap across > 2048 cycles (start at cycle 2046.0 -> 2050.0)
    // must remain C2-continuous with zero wrap discontinuity on both scalar_block_8 and simd.
    let f0 = 480.0_f32;
    let frames_wrap = 512; // 480/48000 = 0.01 cyc/sample -> 5.12 cycles -> crosses 2048.0 at sample 200
    let mut voice_wrap = OscillatorVoice::new(PolySynthPatch::Sine, f0, 0.8, sr);
    voice_wrap.set_start_phase(2_046.0);
    voice_wrap.cutoff = 20_000.0;
    voice_wrap.filter_keytrack = 0.0;
    voice_wrap.attack = 0.0001;
    voice_wrap.sustain = 1.0;
    voice_wrap.pitch_drift = 0.0;
    voice_wrap.setup_envelopes(sr);
    voice_wrap.envelope.state = crate::dsp::envelope::EnvelopeState::Sustain;
    voice_wrap.envelope.current_level = 1.0;

    let mut out_wrap = alloc::vec![0.0_f32; frames_wrap];
    for offset in (0..frames_wrap).step_by(SUBBLOCK_SAMPLES) {
        voice_wrap.process_scalar_block_8_with_mod(&mut out_wrap, offset, 0, None, None, 0);
    }
    // Wrapped past 2048 -> cycle index in top 11 bits must now be < 10
    assert!(
        (voice_wrap.cont_phase >> 53) < 10,
        "cont_phase must wrap cleanly past 2048 cycles, got cycle {}",
        voice_wrap.cont_phase >> 53
    );
    let residual = max_recurrence_residual(&out_wrap[64..], f0 / sr);
    assert!(
        residual < 5.0e-4,
        "Q11.53 wrap across 2048 cycles must have zero discontinuity, residual={residual}"
    );

    // 2. Scalar 8-sample sub-block (`embedded-dsp`) vs SIMD 8-sample sub-block correlation & RMS parity.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    for (patch, filter_type) in [
        (PolySynthPatch::Saw, PolySynthFilterType::SvfLp),
        (PolySynthPatch::Saw, PolySynthFilterType::Ladder24),
        (PolySynthPatch::TinePiano, PolySynthFilterType::SvfLp),
        (PolySynthPatch::Piano, PolySynthFilterType::SvfLp),
    ] {
        let make_v = || {
            let mut v = OscillatorVoice::new(patch, 220.0, 0.9, sr);
            v.filter_type = filter_type;
            v.cutoff = 1_800.0;
            v.resonance = 0.45;
            v.filter_env_amount = 18.0;
            v.unison = 0.4;
            v.unison_smoother = crate::graph::GraphParameterSmoother::new(0.4);
            v.setup_envelopes(sr);
            v
        };
        let mut v_scalar8 = make_v();
        let mut v_simd = make_v();
        let n_frames = 1_024;
        let mut buf_s8 = alloc::vec![0.0_f32; n_frames];
        let mut buf_simd = alloc::vec![0.0_f32; n_frames];
        for offset in (0..n_frames).step_by(SUBBLOCK_SAMPLES) {
            v_scalar8.process_scalar_block_8_with_mod(
                &mut buf_s8,
                offset,
                offset as i64,
                None,
                None,
                0,
            );
            v_simd.process_simd_block_with_mod(&mut buf_simd, offset, offset as i64, None, None, 0);
        }
        let mut dot = 0.0_f64;
        let mut e_s8 = 0.0_f64;
        let mut e_simd = 0.0_f64;
        for (&a, &b) in buf_s8.iter().zip(buf_simd.iter()) {
            let af = f64::from(a);
            let bf = f64::from(b);
            dot += af * bf;
            e_s8 += af * af;
            e_simd += bf * bf;
        }
        let corr = dot / libm::sqrt(e_s8 * e_simd).max(1e-12);
        let rms_db_diff = 10.0 * libm::log10((e_s8 / e_simd.max(1e-12)).max(1e-12));
        assert!(
            corr > 0.995 && rms_db_diff.abs() < 0.25,
            "Scalar 8-sample sub-block vs SIMD parity failed for {patch:?}/{filter_type:?}: corr={corr:.5}, rms_db_diff={rms_db_diff:.3} dB"
        );
    }
}
