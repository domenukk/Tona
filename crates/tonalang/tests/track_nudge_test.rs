//! Integration test suite for `Tona` Track Time-Nudge Directives (Track N.4).
//!
//! Validates:
//! - `.nudge(+15.ms)` applies micro-timing behind-the-beat laid-back drag.
//! - `.nudge(-10.ms)` applies rushed pushed beat offsets.
//! - `.nudge(0.1.beats)` applies exact beat-unit displacement.
//! - Composes cleanly with chained methods and multi-voice rhythms.

use tonalang::compile;

#[test]
fn test_track_time_nudge_drag_and_push() {
    let script = r"
        bpm: 120
        snare = Drum(#snare)
        hats  = Drum(#hat_closed)
        snare [_ x _ x].nudge(15ms)
        hats  [x x x x].nudge(-10ms)
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Nudge script should compile without diagnostics: {:?}",
        res.diagnostics
    );

    let compiled = res.graph.expect("CompiledGraph should exist");

    // 120 BPM: 1 beat = 0.5s = 500ms
    // +15ms = +0.03 beats
    // Nominal snare hits at step 1 (0.25 beats) and step 3 (0.75 beats)
    let snare_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "snare")
        .collect();
    assert_eq!(snare_events.len(), 2, "Expected 2 snare events");
    assert!(
        (snare_events[0].time_in_beats - 0.28).abs() < 1e-4,
        "Snare hit 1 should be nudged from 0.25 to 0.28 beats, got: {}",
        snare_events[0].time_in_beats
    );
    assert!(
        (snare_events[1].time_in_beats - 0.78).abs() < 1e-4,
        "Snare hit 2 should be nudged from 0.75 to 0.78 beats, got: {}",
        snare_events[1].time_in_beats
    );

    // -10ms = -0.02 beats
    // Hats at step 0 (0.0), step 1 (0.25), step 2 (0.50), step 3 (0.75)
    let hat_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "hats")
        .collect();
    assert_eq!(hat_events.len(), 4, "Expected 4 hat events");
    // Step 0 clamped to 0.0 (cannot schedule negative time)
    assert!(
        (hat_events[0].time_in_beats - 0.0).abs() < 1e-4,
        "Hat 0 clamped to 0.0, got: {}",
        hat_events[0].time_in_beats
    );
    // Step 1: 0.25 - 0.02 = 0.23
    assert!(
        (hat_events[1].time_in_beats - 0.23).abs() < 1e-4,
        "Hat 1 should be rushed from 0.25 to 0.23 beats, got: {}",
        hat_events[1].time_in_beats
    );
    // Step 2: 0.50 - 0.02 = 0.48
    assert!(
        (hat_events[2].time_in_beats - 0.48).abs() < 1e-4,
        "Hat 2 should be rushed from 0.50 to 0.48 beats, got: {}",
        hat_events[2].time_in_beats
    );
}

#[test]
fn test_track_time_nudge_in_beats() {
    let script = r"
        bpm: 120
        lead = PolySynth(waveform: #saw)
        lead [C4 Eb4].nudge(0.1beats)
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "expected empty");
    let compiled = res.graph.expect("CompiledGraph should exist");

    let lead_events: Vec<_> = compiled
        .events
        .iter()
        .filter(|e| e.target_id == "lead")
        .collect();
    assert_eq!(lead_events.len(), 2);
    // Nominal: step 0 (0.0 beats) + 0.1 = 0.1 beats
    assert!((lead_events[0].time_in_beats - 0.1).abs() < 1e-4);
    // Nominal: step 1 (0.25 beats) + 0.1 = 0.35 beats
    assert!((lead_events[1].time_in_beats - 0.35).abs() < 1e-4);
}
