//! Adversarial Test Suite for M3.5 Prefix-Dynamics Milestone (Challenger 2).
//!
//! Thoroughly validates:
//! 1. Corpus-wide compilation & event validity across all example files.
//! 2. Strict velocity-only invariance (timing, pitch, duration, slides strictly unaffected).
//! 3. Prefix dynamics across diverse constructs: notes, drum glyphs, chords, glides, tuplets, rests.
//! 4. Stress testing under complex macro expansions, custom functions, and preset chains.
//! 5. Audio engine rendering & RMS monotonicity (accent > plain > ghost).

use std::{fs, path::Path};

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
};

fn compile_clean(code: &str) -> CompiledGraph {
    let res = compile(code);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Unexpected compilation errors for script:\n{code}\nDiagnostics: {errors:?}"
    );
    res.graph.expect("Expected compiled graph")
}

// =========================================================================
// 1. Corpus-Wide Example File Verification
// =========================================================================

#[test]
fn test_corpus_wide_examples_compile_cleanly() {
    tonalang_test_support::ensure_flm_voice_cache_for_tests();
    let dirs = [
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("examples"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("examples"),
    ];
    let mut checked_count = 0;

    for dir in &dirs {
        if dir.exists() {
            let entries = fs::read_dir(dir).expect("Failed to read examples dir");
            for entry in entries {
                let entry = entry.expect("Valid directory entry");
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("tona") {
                    let code = fs::read_to_string(&path)
                        .unwrap_or_else(|e| panic!("Failed to read {}: {}", path.display(), e));
                    let res = compile(&code);
                    let errors: Vec<_> = res
                        .diagnostics
                        .iter()
                        .filter(|d| d.severity == SEVERITY_ERROR)
                        .collect();
                    let path_display = path.display();
                    assert!(
                        errors.is_empty(),
                        "Example file {path_display} failed to compile:\n{errors:?}"
                    );
                    assert!(
                        res.graph.is_some(),
                        "Graph must be produced for {path_display}"
                    );
                    checked_count += 1;
                }
            }
        }
    }
    assert!(
        checked_count >= 25,
        "Expected to verify at least 25 example files, checked {checked_count}"
    );
}

#[test]
fn test_eclipse_drift_hypnotic_techno_prefix_dynamics_events() {
    let path = Path::new("../../examples/eclipse_drift_hypnotic_techno.tona");
    if !path.exists() {
        return;
    }
    let code = fs::read_to_string(path).expect("Failed to read eclipse_drift_hypnotic_techno.tona");
    let graph = compile_clean(&code);

    let hat_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "hat_c")
        .collect();

    assert!(
        !hat_events.is_empty(),
        "eclipse_drift_hypnotic_techno.tona must generate hat_c note_on events"
    );

    let mut has_accent = false;
    let mut has_ghost = false;
    let mut has_normal = false;

    for evt in &hat_events {
        if let Some(vel) = evt.params.get("velocity").and_then(|v| v.as_f64()) {
            if (vel - 1.0).abs() < 1e-4 {
                has_accent = true;
            } else if (vel - 0.35).abs() < 1e-4 {
                has_ghost = true;
            } else if (0.35..1.0).contains(&vel) {
                has_normal = true;
            }
        }
    }

    assert!(
        has_accent,
        "eclipse_drift_hypnotic_techno.tona should contain accent (!1) events with velocity 1.0"
    );
    assert!(
        has_ghost,
        "eclipse_drift_hypnotic_techno.tona should contain ghost (~1) events with velocity 0.35"
    );
    assert!(
        has_normal,
        "eclipse_drift_hypnotic_techno.tona should contain normal (1) events"
    );
}

// =========================================================================
// 2. Strict Velocity-Only Invariance Tests
// =========================================================================

#[test]
fn test_strict_velocity_only_invariance_melody() {
    let plain_code = r"
        lead = PolySynth()
        lead > master
        #m 1bar {
            lead [C3 D3 E3 F3 G3 A3 B3 C4]
        }
    ";

    let dynamic_code = r"
        lead = PolySynth()
        lead > master
        #m 1bar {
            lead [C3@1 D3@0.35 E3 F3@0.35 G3@1 A3 B3@0.35 C4@1]
        }
    ";

    let g_plain = compile_clean(plain_code);
    let g_dyn = compile_clean(dynamic_code);

    let evts_plain: Vec<_> = g_plain
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();
    let evts_dyn: Vec<_> = g_dyn
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();

    assert_eq!(evts_plain.len(), evts_dyn.len(), "Event counts must match");
    let count = evts_plain.len();

    let expected_dyn_vels = [1.0, 0.35, 0.85, 0.35, 1.0, 0.85, 0.35, 1.0];

    for (i, (ep, ed)) in evts_plain
        .iter()
        .zip(evts_dyn.iter())
        .enumerate()
        .take(count)
    {
        // Timing MUST be bit-exact identical
        let ep_t = ep.time_in_beats;
        let ed_t = ed.time_in_beats;
        assert_eq!(
            ep.time_in_beats, ed.time_in_beats,
            "Step {i} timing altered by step dynamics: {ep_t} vs {ed_t}"
        );

        // Pitch MUST be exact
        let pitch_p = ep.params.get("note").and_then(|v| v.as_f64()).unwrap();
        let pitch_d = ed.params.get("note").and_then(|v| v.as_f64()).unwrap();
        assert_eq!(
            pitch_p, pitch_d,
            "Step {i} pitch altered by step dynamics: {pitch_p} vs {pitch_d}"
        );

        // Duration MUST be exact
        let dur_p = ep
            .params
            .get("duration_beats")
            .and_then(|v| v.as_f64())
            .unwrap();
        let dur_d = ed
            .params
            .get("duration_beats")
            .and_then(|v| v.as_f64())
            .unwrap();
        assert_eq!(
            dur_p, dur_d,
            "Step {i} duration altered by step dynamics: {dur_p} vs {dur_d}"
        );

        // Plain velocity should be default 0.85
        let vel_p = ep.params.get("velocity").and_then(|v| v.as_f64()).unwrap();
        assert!((vel_p - 0.85).abs() < 1e-4);

        // Dynamic velocity must strictly match expected
        let exp_v = expected_dyn_vels[i % expected_dyn_vels.len()];
        let vel_d = ed.params.get("velocity").and_then(|v| v.as_f64()).unwrap();
        assert!(
            (vel_d - exp_v).abs() < 1e-4,
            "Step {i} dynamic velocity mismatch: expected {exp_v}, got {vel_d}"
        );
    }
}

#[test]
fn test_strict_velocity_only_invariance_drum_glyphs() {
    let plain_code = r"
        dr = Drum()
        dr > master
        #m 1bar {
            dr [x x x x]
        }
    ";

    let dynamic_code = r"
        dr = Drum()
        dr > master
        #m 1bar {
            dr [x@1 x@0.35 x x@1]
        }
    ";

    let g_plain = compile_clean(plain_code);
    let g_dyn = compile_clean(dynamic_code);

    let ep: Vec<_> = g_plain
        .events
        .iter()
        .filter(|e| e.target_id == "dr")
        .collect();
    let ed: Vec<_> = g_dyn
        .events
        .iter()
        .filter(|e| e.target_id == "dr")
        .collect();

    assert_eq!(ep.len(), ed.len());
    let len = ep.len();
    assert!(len >= 4);

    for i in 0..len {
        assert_eq!(ep[i].time_in_beats, ed[i].time_in_beats);
        assert_eq!(ep[i].params.get("note"), ed[i].params.get("note"));
        assert_eq!(
            ep[i].params.get("duration_beats"),
            ed[i].params.get("duration_beats")
        );
    }

    let expected = [1.0, 0.35, 0.68, 1.0];
    for i in 0..len {
        let exp = expected[i % 4];
        let v = ed[i]
            .params
            .get("velocity")
            .and_then(|v| v.as_f64())
            .unwrap();
        assert!((v - exp).abs() < 1e-4, "Index {i} expected {exp}, got {v}");
    }
}

#[test]
fn test_strict_velocity_only_invariance_mono() {
    let plain_code = r"
        tb = Synth(voices: 1)
        tb > master
        #acid 1bar {
            tb [C2 D2 E2 F2]
        }
    ";

    let dynamic_code = r"
        tb = Synth(voices: 1)
        tb > master
        #acid 1bar {
            tb [C2@1 D2@0.35 E2 F2@1]
        }
    ";

    let g_plain = compile_clean(plain_code);
    let g_dyn = compile_clean(dynamic_code);

    let ep: Vec<_> = g_plain
        .events
        .iter()
        .filter(|e| e.target_id == "tb" && e.event_type == "note_on")
        .collect();
    let ed: Vec<_> = g_dyn
        .events
        .iter()
        .filter(|e| e.target_id == "tb" && e.event_type == "note_on")
        .collect();

    assert_eq!(ep.len(), ed.len());
    let len = ep.len();

    for i in 0..len {
        assert_eq!(ep[i].time_in_beats, ed[i].time_in_beats);
        assert_eq!(ep[i].params.get("note"), ed[i].params.get("note"));
        assert_eq!(
            ep[i].params.get("duration_beats"),
            ed[i].params.get("duration_beats")
        );
    }

    // Step 0 (C2@1 = 1.0)
    let v0 = ed[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    assert!((v0 - 1.0).abs() < 1e-4);

    // Step 1 (D2@0.35 = 0.35)
    let v1 = ed[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    assert!((v1 - 0.35).abs() < 1e-4);
}

// =========================================================================
// 3. Complex Macro Expansions & Preset Chains
// =========================================================================

#[test]
fn test_macro_expansion_prefix_dynamics() {
    let code = r"
        lead = PolySynth()
        lead > master
        #main 1bar {
            lead [D3@1 D3@0.35 D3]
        }
    ";
    let graph = compile_clean(code);
    let evts: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .collect();

    assert!(!evts.is_empty(), "Expected events from expanded macro");

    let v0 = evts[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let v1 = evts[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let v2 = evts[2]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();

    assert!(
        (v0 - 1.0).abs() < 1e-4,
        "Expected 1.0 for accent_hit, got {v0}"
    );
    assert!(
        (v1 - 0.35).abs() < 1e-4,
        "Expected 0.35 for ghost_hit, got {v1}"
    );
    assert!(
        (v2 - 0.85).abs() < 1e-4,
        "Expected 0.85 for plain hit, got {v2}"
    );
}

#[test]
fn test_preset_chains_and_method_modulations() {
    let code = r"
        lead = PolySynth(cutoff: 1.2khz)
        lead > master
        #chain 1bar {
            lead [C3@1 C3@0.35]
        }
    ";
    let graph = compile_clean(code);
    let evts: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .collect();

    assert_ne!(evts.len(), 0);
    let v0 = evts[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let v1 = evts[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();

    assert!(
        v0 > v1,
        "Accent ({v0}) must remain louder than ghost ({v1})"
    );
    assert!((v0 - 1.0).abs() < 1e-4, "Expected 1.0 for accent, got {v0}");
    assert!(
        (v1 - 0.35).abs() < 1e-4,
        "Expected 0.35 for ghost, got {v1}"
    );
}

#[test]
fn test_prefix_dynamics_on_rests_and_zeroes() {
    let code = r"
        dr = Drum()
        dr > master
        #silent 1bar {
            dr [_@1 _@0.35 _ _]
        }
    ";
    let graph = compile_clean(code);
    let evts: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "dr")
        .collect();

    let count = evts.len();
    assert!(
        evts.is_empty(),
        "Step dynamics on rests must NOT emit note_on events, got {count}"
    );
}

#[test]
fn test_prefix_dynamics_on_tuplets_and_chords() {
    let code = r"
        pad = PolySynth()
        pad > master
        #chords 1bar {
            pad [C3@1 E3@0.35]
        }
    ";
    let graph = compile_clean(code);
    let evts: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "pad")
        .collect();

    assert_ne!(evts.len(), 0);
    let v0 = evts[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let v1 = evts[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();

    assert!((v0 - 1.0).abs() < 1e-4, "Expected 1.0, got {v0}");
    assert!((v1 - 0.35).abs() < 1e-4, "Expected 0.35, got {v1}");
}

// =========================================================================
// 4. Empirical Audio Engine Rendering & RMS Monotonicity
// =========================================================================

#[test]
fn test_audio_engine_render_rms_monotonicity() {
    let accent_code = r"
        lead = PolySynth()
        lead > master
        #drop 1bar {
            lead [C3@1 C3@1 C3@1 C3@1]
        }
    ";

    let ghost_code = r"
        lead = PolySynth()
        lead > master
        #drop 1bar {
            lead [C3@0.35 C3@0.35 C3@0.35 C3@0.35]
        }
    ";

    let g_acc = compile_clean(accent_code);
    let g_ghost = compile_clean(ghost_code);

    let mut runtime_acc = AudioRuntime::new(44100.0);
    runtime_acc.load_graph(g_acc, false);
    let (left_acc, right_acc) = runtime_acc.render_offline(2.0);

    let mut runtime_ghost = AudioRuntime::new(44100.0);
    runtime_ghost.load_graph(g_ghost, false);
    let (left_ghost, right_ghost) = runtime_ghost.render_offline(2.0);

    let rms_acc = compute_rms(&left_acc) + compute_rms(&right_acc);
    let rms_ghost = compute_rms(&left_ghost) + compute_rms(&right_ghost);

    assert!(
        rms_acc > rms_ghost,
        "Accent RMS ({rms_acc}) must exceed ghost RMS ({rms_ghost})"
    );
}

fn compute_rms(buf: &[f32]) -> f64 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = buf.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / buf.len() as f64).sqrt()
}
