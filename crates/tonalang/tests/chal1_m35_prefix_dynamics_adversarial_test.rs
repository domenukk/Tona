use tonalang::{
    compile,
    types::{CompiledGraph, DiagnosticCode, constants::SEVERITY_ERROR},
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

#[test]
fn test_m35_exact_velocity_assertions() {
    let code = r"
        lead = PolySynth()
        #main 1bar {
            lead [C3@1 C3@0.35 C3 Eb3@0.35 G3@1]
        }
    ";
    let graph = compile_clean(code);
    let lead_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();

    assert!(
        lead_events.len() >= 5,
        "Expected at least 5 note_on events, got {}",
        lead_events.len()
    );

    let v0 = lead_events[0].params["velocity"].as_f64().expect("vel");
    let v1 = lead_events[1].params["velocity"].as_f64().expect("vel");
    let v2 = lead_events[2].params["velocity"].as_f64().expect("vel");
    let v3 = lead_events[3].params["velocity"].as_f64().expect("vel");
    let v4 = lead_events[4].params["velocity"].as_f64().expect("vel");

    assert!(
        (v0 - 1.0).abs() < 1e-6,
        "C3@1 must be exactly 1.0, got {v0}"
    );
    assert!(
        (v1 - 0.35).abs() < 1e-6,
        "C3@0.35 must be exactly 0.35, got {v1}"
    );
    assert!(
        (v2 - 0.85).abs() < 1e-6,
        "plain C3 must be exactly 0.85, got {v2}"
    );
    assert!(
        (v3 - 0.35).abs() < 1e-6,
        "Eb3@0.35 must be exactly 0.35, got {v3}"
    );
    assert!(
        (v4 - 1.0).abs() < 1e-6,
        "G3@1 must be exactly 1.0, got {v4}"
    );
}

#[test]
fn test_m35_eclipse_drift_hypnotic_techno_pattern_separation() {
    let code = r"
        hat_c = Drum(#hat_closed)
        #drop 1bar {
            hat_c [x x@0.35 x@1 x@0.35]
        }
    ";
    let graph = compile_clean(code);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "hat_c")
        .collect();

    assert!(
        events.len() >= 4,
        "Expected at least 4 note_on events for [x x@0.35 x@1 x@0.35]"
    );

    let v0 = events[0].params["velocity"].as_f64().expect("vel");
    let v1 = events[1].params["velocity"].as_f64().expect("vel");
    let v2 = events[2].params["velocity"].as_f64().expect("vel");
    let v3 = events[3].params["velocity"].as_f64().expect("vel");

    assert!(v2 > v0, "Accent x@1 ({v2}) must be > plain x ({v0})");
    assert!(v0 > v1, "Plain x ({v0}) must be > ghost x@0.35 ({v1})");
    assert!(
        (v1 - v3).abs() < 1e-6,
        "Ghost x@0.35 ({v1}) must equal second ghost x@0.35 ({v3})"
    );
    assert!((v2 - 1.0).abs() < 1e-6, "Accent x@1 must be 1.0, got {v2}");
    assert!(
        (v1 - 0.35).abs() < 1e-6,
        "Ghost x@0.35 must be 0.35, got {v1}"
    );
}

#[test]
fn test_m35_timing_and_pitch_invariance() {
    let plain_code = r"
        lead = PolySynth()
        #main 1bar {
            lead [C3 D3 E3 F3]
        }
    ";
    let dynamic_code = r"
        lead = PolySynth()
        #main 1bar {
            lead [C3@1 D3@0.35 E3 F3@1]
        }
    ";

    let g_plain = compile_clean(plain_code);
    let g_dyn = compile_clean(dynamic_code);

    let ev_plain: Vec<_> = g_plain
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .collect();
    let ev_dyn: Vec<_> = g_dyn
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .collect();

    assert_eq!(ev_plain.len(), ev_dyn.len(), "Event counts must match");
    assert_ne!(ev_plain.len(), 0);

    for i in 0..ev_plain.len() {
        let p_ev = ev_plain[i];
        let d_ev = ev_dyn[i];
        assert_eq!(p_ev.time_in_beats, d_ev.time_in_beats);
        assert_eq!(p_ev.params.get("note"), d_ev.params.get("note"));
        assert_eq!(
            p_ev.params.get("duration_beats"),
            d_ev.params.get("duration_beats")
        );
        assert_eq!(p_ev.target_id, d_ev.target_id);
        assert_eq!(p_ev.event_type, d_ev.event_type);
    }

    let v_dyn: Vec<f64> = ev_dyn
        .iter()
        .map(|e| e.params["velocity"].as_f64().expect("vel"))
        .collect();
    assert!((v_dyn[0] - 1.0).abs() < 1e-6);
    assert!((v_dyn[1] - 0.35).abs() < 1e-6);
    assert!((v_dyn[2] - 0.85).abs() < 1e-6);
    assert!((v_dyn[3] - 1.0).abs() < 1e-6);
}

#[test]
fn test_m35_nested_patterns_and_tuplet_subdivisions() {
    let code = r"
        lead = PolySynth()
        #main 1bar {
            lead [[C3@1 D3@0.35] [E3 G3@1 A3@0.35]]
        }
    ";
    let graph = compile_clean(code);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();

    assert!(
        events.len() >= 5,
        "Expected at least 5 subdivided events, got {}",
        events.len()
    );

    let v0 = events[0].params["velocity"].as_f64().expect("vel");
    let v1 = events[1].params["velocity"].as_f64().expect("vel");
    let v2 = events[2].params["velocity"].as_f64().expect("vel");
    let v3 = events[3].params["velocity"].as_f64().expect("vel");
    let v4 = events[4].params["velocity"].as_f64().expect("vel");

    assert!((v0 - 1.0).abs() < 1e-6);
    assert!((v1 - 0.35).abs() < 1e-6);
    assert!((v2 - 0.85).abs() < 1e-6);
    assert!((v3 - 1.0).abs() < 1e-6);
    assert!((v4 - 0.35).abs() < 1e-6);
}

#[test]
fn test_m35_legacy_bang_and_tilde_prefixes_emit_removed_spelling() {
    for legacy in [
        r#"lead = PolySynth()
lead [!C3 _ _ _]
"#,
        r#"lead = PolySynth()
lead [~C3 _ _ _]
"#,
    ] {
        let res = compile(legacy);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR
                    && d.code == Some(DiagnosticCode::RemovedSpelling)),
            "Expected RemovedSpelling error on:\n{legacy}\ngot: {:?}",
            res.diagnostics
        );
    }
}
