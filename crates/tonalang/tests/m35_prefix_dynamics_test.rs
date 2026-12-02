use tonalang::compile;

fn compile_clean(code: &str) -> tonalang::types::CompiledGraph {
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

#[test]
fn test_prefix_dynamics_exact_velocities() {
    let code = r"
        lead = PolySynth()
        lead > master
        #main 1bar {
            lead [C3@1 C3@0.35 C3 Eb3@0.35 G3@1]
        }
    ";
    let graph = compile_clean(code);
    assert!(!graph.events.is_empty(), "Events should be generated");

    // Filter note-on events for target "lead"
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

    // Step 0 (C3@1 accent = 1.0)
    let v0 = lead_events[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("velocity exists");
    assert!(
        (v0 - 1.0).abs() < 1e-4,
        "Expected C3@1 velocity 1.0, got {v0}"
    );

    // Step 1 (C3@0.35 ghost = 0.35)
    let v1 = lead_events[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("velocity exists");
    assert!(
        (v1 - 0.35).abs() < 1e-4,
        "Expected C3@0.35 velocity 0.35, got {v1}"
    );

    // Step 2 (C3 plain = 0.85 context velocity)
    let v2 = lead_events[2]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("velocity exists");
    assert!(
        (v2 - 0.85).abs() < 1e-4,
        "Expected C3 velocity 0.85, got {v2}"
    );

    // Step 3 (Eb3@0.35 ghost = 0.35)
    let v3 = lead_events[3]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("velocity exists");
    assert!(
        (v3 - 0.35).abs() < 1e-4,
        "Expected Eb3@0.35 velocity 0.35, got {v3}"
    );

    // Step 4 (G3@1 accent = 1.0)
    let v4 = lead_events[4]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("velocity exists");
    assert!(
        (v4 - 1.0).abs() < 1e-4,
        "Expected G3@1 velocity 1.0, got {v4}"
    );
}

#[test]
fn test_eclipse_drift_hypnotic_techno_prefix_pattern_dynamics() {
    let code = r"
        hat_c = Drum(#hat_closed)
        hat_c > master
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
        "Expected at least 4 note_on events for eclipse_drift_hypnotic_techno pattern, got {}",
        events.len()
    );

    let v0 = events[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("vel");
    let v1 = events[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("vel");
    let v2 = events[2]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("vel");
    let v3 = events[3]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("vel");

    // v0 (plain hit = 0.8 * 0.85) > v1 (ghost note = 0.35)
    assert!(
        v0 > v1,
        "Plain hit v0 ({v0}) must be strictly greater than ghost v1 ({v1})"
    );
    // v2 (accent !1 = 1.0) > v0 (plain hit = 0.8 * 0.85)
    assert!(
        v2 > v0,
        "Accent v2 ({v2}) must be strictly greater than plain hit v0 ({v0})"
    );
    // v2 (accent !1 = 1.0) > v1 (ghost ~1 = 0.35)
    assert!(
        v2 > v1,
        "Accent v2 ({v2}) must be strictly greater than ghost v1 ({v1})"
    );
    // v3 (ghost ~1) == v1 (ghost ~1)
    assert!(
        (v3 - v1).abs() < 1e-4,
        "Ghost v3 ({v3}) must match ghost v1 ({v1})"
    );
}
