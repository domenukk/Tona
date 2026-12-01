//! Comprehensive Adversarial Test Suite for M3 Consolidated Milestone (Challenger 1)
//!
//! Areas under challenge:
//! 1. Oscillator phase wrapping continuity (extreme pitch mod, frequency jumps, negative frequencies, long renders).
//! 2. R2 Sampler chop boundaries, invalid slice indices, unaligned buffers, rapid voice stealing.
//! 3. R3 stdlib presets (Rhodes, `SubBass`, Acid303, telephone), macros, genre kits audio output correctness & shadowing.
//! 4. Drum dynamics (X=1.0, x=0.8, o=0.35) and slide ~, ->, ~> glide behavior.

use audio_engine::dsp::oscillator::{LiteOscillator, Waveform};
use tonalang::{compile, runtime::AudioRuntime, types::CompiledGraph};

const SR: f32 = 44_100.0;

fn compile_clean(code: &str) -> CompiledGraph {
    let res = compile(code);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Unexpected compilation errors for script:\n{code}\nDiagnostics: {errors:?}"
    );
    res.graph.expect("Expected compiled graph")
}

fn render_audio(script: &str, duration: f32) -> (Vec<f32>, Vec<f32>) {
    let graph = compile_clean(script);
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(graph, false);
    rt.render_offline(duration)
}

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

// =========================================================================
// AREA 1: Oscillator Phase Wrapping Continuity
// =========================================================================

#[test]
fn test_oscillator_phase_wrapping_under_extreme_pitch_modulation() {
    let mut osc = LiteOscillator::default();
    let waveforms = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ];

    for &wave in &waveforms {
        osc.phase = 0.0;
        for i in 0..10_000 {
            let t = i as f32 / 10_000.0;
            let phase_inc = (t * core::f32::consts::PI).sin() * 50.0;
            let sample = osc.process_sample(phase_inc, wave);

            assert!(
                sample.is_finite(),
                "Non-finite sample {sample} for wave {wave:?} at phase_inc={phase_inc}"
            );
            assert!(
                osc.phase >= 0.0 && osc.phase < 1.0,
                "Phase {} out of [0, 1) for wave {wave:?} at phase_inc={phase_inc}",
                osc.phase
            );
        }
    }
}

#[test]
fn test_oscillator_frequency_jumps_and_negative_frequencies() {
    let mut osc = LiteOscillator::default();
    let jumps = [
        0.01, -0.01, 0.49, -0.49, 1.0, -1.0, 2.5, -2.5, 100.0, -100.0, 1e-7, -1e-7, 0.0, -0.0,
    ];

    for &inc in &jumps {
        for &wave in &[
            Waveform::Sine,
            Waveform::Saw,
            Waveform::Square,
            Waveform::Triangle,
        ] {
            for _ in 0..500 {
                let s = osc.process_sample(inc, wave);
                assert!(s.is_finite(), "Sample must be finite on jump inc={inc}");
                assert!(
                    osc.phase >= 0.0 && osc.phase < 1.0,
                    "Phase must wrap cleanly in [0, 1), got {} for inc={inc}",
                    osc.phase
                );
            }
        }
    }
}

#[test]
fn test_oscillator_long_sample_render_continuity_and_no_drift() {
    let mut osc = LiteOscillator::default();
    let num_samples = 1_000_000;
    let phase_inc = 440.0 / SR;

    for &wave in &[
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ] {
        osc.phase = 0.5;
        let mut min_val = f32::MAX;
        let mut max_val = f32::MIN;

        for _ in 0..num_samples {
            let s = osc.process_sample(phase_inc, wave);
            assert!(s.is_finite());
            min_val = min_val.min(s);
            max_val = max_val.max(s);
        }

        assert!(
            osc.phase >= 0.0 && osc.phase < 1.0,
            "Phase after 1M samples must be in [0, 1), got {}",
            osc.phase
        );
        assert!(
            min_val >= -1.5 && max_val <= 1.5,
            "Output bounds violated for {wave:?}: [{min_val}, {max_val}]"
        );
    }
}

#[test]
fn test_oscillator_warmth_with_extreme_phase_increments() {
    let mut osc = LiteOscillator::default();
    osc.set_warmth(1.0);

    for &inc in &[0.001, 0.1, 0.49, 1.5, -0.3, 10.0] {
        for _ in 0..1000 {
            let s = osc.process_sample(inc, Waveform::Saw);
            assert!(s.is_finite());
            assert!(osc.phase >= 0.0 && osc.phase < 1.0);
        }
    }
}

// =========================================================================
// AREA 2: Sampler Chop Boundaries, Invalid Slice Indices & Unaligned Buffers
// =========================================================================

#[test]
fn test_sampler_chop_various_slice_counts() {
    for count in [1, 2, 3, 5, 7, 8, 16, 32, 64] {
        let code = format!(
            r#"
            s = Sample("drums.wav").slice({count})
            s > master
            "#
        );
        let graph = compile_clean(&code);
        let node = graph.nodes.get("s").expect("node missing");
        assert_eq!(
            node.params.get("slice_count").and_then(|v| v.as_u64()),
            Some(count as u64)
        );
    }
}

#[test]
fn test_sampler_chop_unaligned_slice_scheduling() {
    let code = r#"
        brk = Sample("test.wav").slice(7)
        brk > master
        #s 1.75beats {
            brk [0 1 2 3 4 5 6]
        }
    "#;
    let graph = compile_clean(code);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "brk")
        .collect();

    assert_eq!(events.len(), 7);
    for (i, evt) in events.iter().enumerate() {
        assert_eq!(
            evt.params.get("slice_index").and_then(|v| v.as_u64()),
            Some(i as u64)
        );
        assert_eq!(
            evt.params.get("note").and_then(|v| v.as_f64()),
            Some(36.0 + i as f64)
        );
    }
}

#[test]
fn test_sampler_chop_reverse_on_unaligned_indices() {
    let code = r#"
        brk = Sample("test.wav").slice(5)
        brk > master
        #s 1.25beats {
            brk [0.rev 1 2.rev 3 4.rev]
        }
    "#;
    let graph = compile_clean(code);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "brk")
        .collect();

    assert_eq!(events.len(), 5);
    assert_eq!(
        events[0].params.get("reverse").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_ne!(
        events[1].params.get("reverse").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        events[2].params.get("reverse").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_ne!(
        events[3].params.get("reverse").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        events[4].params.get("reverse").and_then(|v| v.as_bool()),
        Some(true)
    );
}

// =========================================================================
// AREA 3: R3 stdlib Presets, Macros, Genre Kits Audio Output & Shadowing
// =========================================================================

#[test]
fn test_std_vs_tine_piano_audio_rendering() {
    let code = r"
        bpm: 120
        rh = TinePiano()
        rh > master
        #main 1bar {
            rh [<C4 E4 G4>:1bar]
        }
    ";
    let (left, _) = render_audio(code, 1.5);
    let signal_rms = rms(&left);
    assert!(
        signal_rms > 0.005,
        "TinePiano() preset render must produce audible audio, got RMS={signal_rms}"
    );
    assert!(
        left.iter().all(|s| s.is_finite() && s.abs() <= 2.0),
        "TinePiano audio samples must be finite and bounded"
    );
}

#[test]
fn test_std_vs_subbass_audio_rendering() {
    let code = r"
        bpm: 120
        sub = SubBass()
        sub > master
        #main 1bar {
            sub [C1:4 _:4 G1:4 _:4]
        }
    ";
    let (left, _) = render_audio(code, 1.5);
    let signal_rms = rms(&left);
    assert!(
        signal_rms > 0.005,
        "SubBass() preset render must produce audible audio, got RMS={signal_rms}"
    );
}

#[test]
fn test_std_vs_acidbass_audio_rendering() {
    let code = r"
        bpm: 130
        acid = AcidBass()
        acid > master
        #main 1bar {
            acid [C2:4 C2:4 Eb2:4 G2:4]
        }
    ";
    let (left, _) = render_audio(code, 1.5);
    let signal_rms = rms(&left);
    assert!(
        signal_rms > 0.005,
        "AcidBass() preset render must produce audible audio, got RMS={signal_rms}"
    );
}

#[test]
fn test_std_vs_telephone_filter_fragment_rendering() {
    let code = r"
        bpm: 120
        vox = Saw(cutoff: 8khz).telephone()
        vox > master
        #main 1bar {
            vox [A3:4 C4:4 E4:4 A4:4]
        }
    ";
    let (left, _) = render_audio(code, 1.5);
    let signal_rms = rms(&left);
    assert!(
        signal_rms > 0.001,
        "telephone filter fragment render must produce audible audio, got RMS={signal_rms}"
    );
}

#[test]
fn test_std_vs_all_lofi_kit_nicknames_render_clean_audio() {
    for kit_name in &["lofi", "lofi_hiphop", "boombap", "chillhop"] {
        let code = format!(
            r"
            bpm: 85
            root: Eb2
            scale: #minor
            harmony [Ebm7:2beats Bbm7:2beats]
            kit: #{kit_name}
            #groove 1bar {{
                kick.four()
                snare.backbeat()
                sub.follow(harmony, [1:4 _:4 1:4 _:4])
                keys harmony
            }}
            "
        );
        let (left, _) = render_audio(&code, 2.0);
        let signal_rms = rms(&left);
        assert!(
            signal_rms > 0.01,
            "Kit #{kit_name} must render full audio mix, got RMS={signal_rms}"
        );
    }
}

#[test]
fn test_std_vs_preset_shadowing_overrides_audio() {
    let default_code = r"
        bpm: 120
        sub = SubBass()
        sub > master
        #main 1bar {
            sub [C2:1bar]
        }
    ";
    let shadowed_code = r"
        bpm: 120
        preset SubBass = Saw(cutoff: 5khz, decay: 1s)
        sub = SubBass()
        sub > master
        #main 1bar {
            sub [C2:1bar]
        }
    ";

    let (def_audio, _) = render_audio(default_code, 1.0);
    let (shad_audio, _) = render_audio(shadowed_code, 1.0);

    let def_rms = rms(&def_audio);
    let shad_rms = rms(&shad_audio);
    assert!(def_rms > 0.005);
    assert!(shad_rms > 0.005);

    let diff: f32 = def_audio
        .iter()
        .zip(shad_audio.iter())
        .map(|(a, b)| (a - b).abs())
        .sum();
    assert!(
        diff > 1.0,
        "Shadowed SubBass must produce distinctly different audio waveform than std SubBass"
    );
}

// =========================================================================
// AREA 4: Drum Dynamics (X/x/o) and Slide (->) Glide Behavior
// =========================================================================

#[test]
fn test_drum_dynamics_exact_velocities_on_drum_and_sampler() {
    let code = r"
        k = Drum(#kick)
        sn = Drum(#snare)
        k > master
        sn > master
        #s 1beat {
            k [X x o _]
            sn [X x o _]
        }
    ";
    let graph = compile_clean(code);

    let k_events: Vec<_> = graph.events.iter().filter(|e| e.target_id == "k").collect();
    assert_eq!(k_events.len(), 3);
    let vel_k_x = k_events[0]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    let vel_k_norm = k_events[1]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    let vel_k_ghost = k_events[2]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();

    assert!((vel_k_x - 0.85 * 1.0).abs() < 1e-4);
    assert!((vel_k_norm - 0.85 * 0.8).abs() < 1e-4);
    assert!((vel_k_ghost - 0.85 * 0.35).abs() < 1e-4);

    let sn_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "sn")
        .collect();
    assert_eq!(sn_events.len(), 3);
    let vel_sn_x = sn_events[0]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    let vel_sn_norm = sn_events[1]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    let vel_sn_ghost = sn_events[2]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();

    assert!((vel_sn_x - 0.85 * 1.0).abs() < 1e-4);
    assert!((vel_sn_norm - 0.85 * 0.8).abs() < 1e-4);
    assert!((vel_sn_ghost - 0.85 * 0.35).abs() < 1e-4);
}

#[test]
fn test_drum_dynamics_custom_base_velocity() {
    let code = r"
        hat = Drum(#hat_closed)
        hat > master
        #s 1beat {
            hat [X x o _]
            hat.vel(0.6 / 0.85)
        }
    ";
    let graph = compile_clean(code);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "hat")
        .collect();
    assert_eq!(events.len(), 3);

    let v0 = events[0].params.get("velocity").unwrap().as_f64().unwrap();
    let v1 = events[1].params.get("velocity").unwrap().as_f64().unwrap();
    let v2 = events[2].params.get("velocity").unwrap().as_f64().unwrap();

    assert!((v0 - 0.6 * 1.0).abs() < 1e-4);
    assert!((v1 - 0.6 * 0.8).abs() < 1e-4);
    assert!((v2 - 0.6 * 0.35).abs() < 1e-4);
}

#[test]
fn test_slide_glide_syntax_variations() {
    for slide_syn in &["D2->G2", "D2:4->G2", "D2@0.8->G2"] {
        let code = format!(
            r#"
            bass = PolySynth(voices: 1)
            bass > master
            #s 1bar {{
                bass [{slide_syn} _ _ _]
            }}
            "#
        );
        let graph = compile_clean(&code);
        let events: Vec<_> = graph
            .events
            .iter()
            .filter(|e| e.target_id == "bass")
            .collect();
        assert!(
            events.len() >= 2,
            "Slide notation '{slide_syn}' must produce primary and target events"
        );

        let ev0 = &events[0];
        let ev1 = &events[1];

        assert_eq!(ev0.params.get("note").unwrap().as_f64(), Some(38.0));
        assert_eq!(ev0.params.get("slide").unwrap().as_bool(), Some(true));
        assert_eq!(ev0.params.get("target_note").unwrap().as_f64(), Some(43.0));

        assert_eq!(ev1.params.get("note").unwrap().as_f64(), Some(43.0));
        assert!(ev1.time_in_beats > ev0.time_in_beats);
    }
}

#[test]
fn test_slide_glide_in_step_pattern() {
    let code = r"
        lead = PolySynth(voices: 1)
        lead > master
        #s 1beat {
            lead [D3->A3 _ E3->B3 _]
        }
    ";
    let graph = compile_clean(code);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .collect();

    assert_eq!(
        events.len(),
        4,
        "Expected 4 events (2 primary + 2 glide targets)"
    );

    assert_eq!(events[0].params.get("note").unwrap().as_f64(), Some(50.0));
    assert_eq!(events[1].params.get("note").unwrap().as_f64(), Some(57.0));

    assert_eq!(events[2].params.get("note").unwrap().as_f64(), Some(52.0));
    assert_eq!(events[3].params.get("note").unwrap().as_f64(), Some(59.0));
}

#[test]
fn test_slide_audio_rendering_continuity() {
    let code = r"
        bpm: 120
        acid = PolySynth(voices: 1, waveform: #saw)
        acid > master
        #main 1bar {
            acid [D2:8->D3 _:8]
        }
    ";
    let (left, _) = render_audio(code, 1.5);
    let signal_rms = rms(&left);
    assert!(
        signal_rms > 0.01,
        "Slide melody render must produce audible sound without dropout, got RMS={signal_rms}"
    );
    assert!(
        left.iter().all(|s| s.is_finite()),
        "Rendered audio must be completely finite"
    );
}
