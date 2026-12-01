//! Tests for scale-aware diatonic harmonization in `Tona`.

use tonalang::compile;

#[test]
fn test_tona_harmonize_c_major_scale_degrees() {
    let script = r"
        root: C4
        scale: #major
        lead = PolySynth()
        lead ([C4 D4 E4 F4]/8).harmonize(third: #above)
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("compile tona graph");
    let note_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();

    assert!(
        note_events.len() >= 8,
        "Expected at least 8 note events, got {}",
        note_events.len()
    );

    // Step 0: C4 (60) + E4 (64) [Major 3rd: 4 semitones]
    let step0_notes: Vec<f64> = note_events
        .iter()
        .filter(|e| (e.time_in_beats - 0.0).abs() < 1e-4)
        .map(|e| e.params["note"].as_f64().unwrap())
        .collect();
    assert!(
        step0_notes.contains(&60.0),
        "Step 0 missing C4 (60.0), got {step0_notes:?}"
    );
    assert!(
        step0_notes.contains(&64.0),
        "Step 0 missing E4 (64.0), got {step0_notes:?}"
    );

    // Step 1: D4 (62) + F4 (65) [Minor 3rd: 3 semitones]
    let step1_notes: Vec<f64> = note_events
        .iter()
        .filter(|e| (e.time_in_beats - 0.5).abs() < 1e-4)
        .map(|e| e.params["note"].as_f64().unwrap())
        .collect();
    assert!(
        step1_notes.contains(&62.0),
        "Step 1 missing D4 (62.0), got {step1_notes:?}"
    );
    assert!(
        step1_notes.contains(&65.0),
        "Step 1 missing F4 (65.0), got {step1_notes:?}"
    );

    // Step 2: E4 (64) + G4 (67) [Minor 3rd: 3 semitones]
    let step2_notes: Vec<f64> = note_events
        .iter()
        .filter(|e| (e.time_in_beats - 1.0).abs() < 1e-4)
        .map(|e| e.params["note"].as_f64().unwrap())
        .collect();
    assert!(
        step2_notes.contains(&64.0),
        "Step 2 missing E4 (64.0), got {step2_notes:?}"
    );
    assert!(
        step2_notes.contains(&67.0),
        "Step 2 missing G4 (67.0), got {step2_notes:?}"
    );

    // Step 3: F4 (65) + A4 (69) [Major 3rd: 4 semitones]
    let step3_notes: Vec<f64> = note_events
        .iter()
        .filter(|e| (e.time_in_beats - 1.5).abs() < 1e-4)
        .map(|e| e.params["note"].as_f64().unwrap())
        .collect();
    assert!(
        step3_notes.contains(&65.0),
        "Step 3 missing F4 (65.0), got {step3_notes:?}"
    );
    assert!(
        step3_notes.contains(&69.0),
        "Step 3 missing A4 (69.0), got {step3_notes:?}"
    );
}

#[test]
fn test_tona_harmonize_chained_on_melody() {
    let script = r"
        root: C4
        scale: #major
        lead = PolySynth()
        lead [C4 D4 E4 G4].harmonize(third: #above, fifth: #above, octave: #below)
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("compile tona graph");
    let note_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();

    // For C4 at beat 0: C4 (60), E4 (64, 3rd above), G4 (67, 5th above), C3 (48, 8ve below)
    let step0_notes: Vec<f64> = note_events
        .iter()
        .filter(|e| (e.time_in_beats - 0.0).abs() < 1e-4)
        .map(|e| e.params["note"].as_f64().unwrap())
        .collect();
    assert!(
        step0_notes.contains(&60.0),
        "Step 0 missing C4, got {step0_notes:?}"
    );
    assert!(
        step0_notes.contains(&64.0),
        "Step 0 missing E4, got {step0_notes:?}"
    );
    assert!(
        step0_notes.contains(&67.0),
        "Step 0 missing G4, got {step0_notes:?}"
    );
    assert!(
        step0_notes.contains(&48.0),
        "Step 0 missing C3, got {step0_notes:?}"
    );
}
