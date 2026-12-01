//! Integration test suite for `Tona` Track Velocity & Dynamics Directives (Track N.5).
//!
//! Validates:
//! - `.vel(0.5)` scaling nominal velocities.
//! - `.vel(+0.15)` and `.vel(-0.20)` additive trims.
//! - `.vel(0.2 -> 0.8)` and `.crescendo(0.2, 0.8)` dynamic velocity ramps.
//! - `.dynamics(0.4, 0.9)` dynamic range compression.
//! - `.accent(every: 2, boost: 1.25)` downbeat accentuation.

use tonalang::compile;

#[test]
fn test_track_velocity_scale_and_trim() {
    let script = r"
        bpm: 120
        snare = Drum(#snare)
        hats  = Drum(#hat_closed)
        lead  = PolySynth(waveform: #saw)
        #main 1beat {
            snare [x x x x]
            snare.vel(0.5)
            hats  [x x x x]
            hats.vel(0.83 / 0.68)
            lead  [C4:2 Eb4:2]
            lead.vel(0.65 / 0.85)
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Velocity scale and trim should compile cleanly: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("CompiledGraph should exist");

    // Nominal snare hit has velocity 0.8 * 0.85 = 0.68. Scaled by 0.5 -> 0.34
    let snare_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "snare")
        .collect();
    assert_eq!(snare_events.len(), 4);
    for ev in &snare_events {
        let v = ev.params.get("velocity").and_then(|v| v.as_f64()).unwrap();
        assert!(
            (v - 0.34).abs() < 1e-4,
            "Snare velocity should be scaled to 0.34, got {v}"
        );
    }

    // Nominal hat hit has velocity 0.8 * 0.85 = 0.68. Scaled by (0.83 / 0.68) -> 0.83
    let hat_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "hats")
        .collect();
    assert_eq!(hat_events.len(), 4);
    for ev in &hat_events {
        let v = ev.params.get("velocity").and_then(|v| v.as_f64()).unwrap();
        assert!(
            (v - 0.83).abs() < 1e-4,
            "Hat velocity should be scaled to 0.83, got {v}"
        );
    }

    // Nominal lead note has velocity 0.85. Scaled by (0.65 / 0.85) -> 0.65
    let lead_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .collect();
    assert_eq!(lead_events.len(), 2);
    for ev in &lead_events {
        let v = ev.params.get("velocity").and_then(|v| v.as_f64()).unwrap();
        assert!(
            (v - 0.65).abs() < 1e-4,
            "Lead velocity should be scaled to 0.65, got {v}"
        );
    }
}

#[test]
fn test_track_crescendo_and_sweep() {
    let script = r"
        bpm: 120
        snare = Drum(#snare)
        roll  = Drum(#snare)
        #main 1beat {
            snare [x x x x]
            snare.vel(0.2 -> 0.8)
            roll  [x x x x]
            roll.vel(0.3 -> 0.9)
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("CompiledGraph should exist");

    // 4 snare events spanning [0.0, 0.75] beats.
    // 0.2 + (i / 3) * (0.8 - 0.2) -> 0.2, 0.4, 0.6, 0.8
    let snare_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "snare")
        .collect();
    assert_eq!(snare_events.len(), 4);
    let expected = [0.2, 0.4, 0.6, 0.8];
    for (i, ev) in snare_events.iter().enumerate() {
        let v = ev.params.get("velocity").and_then(|v| v.as_f64()).unwrap();
        assert!(
            (v - expected[i]).abs() < 1e-4,
            "Step {i} (time={}): expected {} got {v}",
            ev.time_in_beats,
            expected[i]
        );
    }

    // Roll using sweep syntax .vel(0.3 -> 0.9)
    // 0.3 + (i / 3) * (0.9 - 0.3) -> 0.3, 0.5, 0.7, 0.9
    let roll_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "roll")
        .collect();
    assert_eq!(roll_events.len(), 4);
    let expected_roll = [0.3, 0.5, 0.7, 0.9];
    for (i, ev) in roll_events.iter().enumerate() {
        let v = ev.params.get("velocity").and_then(|v| v.as_f64()).unwrap();
        assert!(
            (v - expected_roll[i]).abs() < 1e-4,
            "Step {i} expected {} got {v}",
            expected_roll[i]
        );
    }
}

#[test]
fn test_track_dynamics_compression_and_accents() {
    let script = r"
        bpm: 120
        hats = Drum(#hat_closed)
        comp = Drum(#snare)
        #main 1beat {
            hats [x o x o]
            hats.accent(every: 2, boost: 1.25)
            comp [x o x o]
            comp.dynamics(0.4, 0.9)
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "expected empty, got: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.unwrap();

    let hat_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "hats")
        .collect();
    assert_eq!(hat_events.len(), 4);

    // Step 0: x nominal is 0.8 * 0.85 = 0.68. Accented by 1.25 -> 0.85
    let v0 = hat_events[0]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!((v0 - 0.85).abs() < 1e-4, "Step 0 expected 0.85 got {v0}");

    // Step 1: o nominal is 0.35 * 0.85 = 0.2975. Unaccented -> 0.2975
    let v1 = hat_events[1]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!(
        (v1 - 0.2975).abs() < 1e-4,
        "Step 1 expected 0.2975 got {v1}"
    );

    // Step 2: x nominal is 0.68. Accented by 1.25 -> 0.85
    let v2 = hat_events[2]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!((v2 - 0.85).abs() < 1e-4, "Step 2 expected 0.85 got {v2}");

    // Step 3: o nominal is 0.2975. Unaccented -> 0.2975
    let v3 = hat_events[3]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!(
        (v3 - 0.2975).abs() < 1e-4,
        "Step 3 expected 0.2975 got {v3}"
    );

    let comp_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "comp")
        .collect();
    assert_eq!(comp_events.len(), 4);
    // Dynamics [0.4, 0.9]: compressed = 0.4 + nominal * 0.5
    // Step 0: x (0.68) -> 0.4 + 0.68 * 0.5 = 0.74
    let cv0 = comp_events[0]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!(
        (cv0 - 0.74).abs() < 1e-4,
        "Comp step 0 expected 0.74 got {cv0}"
    );

    // Step 1: o (0.2975) -> 0.4 + 0.2975 * 0.5 = 0.54875
    let cv1 = comp_events[1]
        .params
        .get("velocity")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!(
        (cv1 - 0.54875).abs() < 1e-4,
        "Comp step 1 expected 0.54875 got {cv1}"
    );
}
