use tonalang::compile;

#[test]
fn test_rest_token_and_array_multipliers() {
    let script = r"
bpm: 120
kick_4x4 = [X _:3] * 4
clap_2_4 = [_:4 x@0.9 _:3] * 2
hats = [x@0.7 o@0.2 o@0.2 o@0.2] * 4

kick = Drum(#kick)
clap = Drum(#clap)
hat = Drum(#hat_closed)

kick -> out
clap -> out
hat -> out

#groove 1bar {
    kick kick_4x4
    clap clap_2_4
    hat (hats.swing(0.25))
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("graph expected");

    // Kick should have exactly 4 hits (beats 0, 1, 2, 3)
    let kick_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .collect();
    assert_eq!(kick_events.len(), 4, "Kick must have exactly 4 events");
    assert!((kick_events[0].time_in_beats - 0.0).abs() < 0.001);
    assert!((kick_events[1].time_in_beats - 1.0).abs() < 0.001);
    assert!((kick_events[2].time_in_beats - 2.0).abs() < 0.001);
    assert!((kick_events[3].time_in_beats - 3.0).abs() < 0.001);

    // Clap should have exactly 2 hits (beats 1 and 3 in 0-indexed = beats 2 and 4 in 1-indexed)
    let clap_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "clap")
        .collect();
    assert_eq!(clap_events.len(), 2, "Clap must have exactly 2 events");
    assert!((clap_events[0].time_in_beats - 1.0).abs() < 0.001);
    assert!((clap_events[1].time_in_beats - 3.0).abs() < 0.001);

    // Hats should have exactly 16 events across 1 bar (4 beats)
    let hat_events_count = graph.events.iter().filter(|e| e.target_id == "hat").count();
    assert_eq!(hat_events_count, 16, "Hats must have exactly 16 events");
}

#[test]
fn test_nested_triplet_subdivisions() {
    let script = r"
bpm: 120
snare = Drum(#snare)
snare -> out

// Beat 1: Hit, Beat 2: Rest, Beat 3: Triplet [x x x]:4, Beat 4: Hit
roll_pattern = [X:4 _:4 [x x x]:4 x@0.9:4]

#snare_roll 1bar {
    snare roll_pattern
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("graph expected");

    // Total events: 1 (beat 0) + 0 (beat 1) + 3 (triplet on beat 2) + 1 (beat 3) = 5 events
    let snare_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "snare")
        .collect();
    assert_eq!(
        snare_events.len(),
        5,
        "Snare roll must have 5 events (1 + 0 + 3 + 1)"
    );

    // Beat 0
    assert!((snare_events[0].time_in_beats - 0.0).abs() < 0.001);
    // Triplet on Beat 2: beat 2.0, 2.0 + 1/3, 2.0 + 2/3
    assert!((snare_events[1].time_in_beats - 2.0).abs() < 0.001);
    assert!((snare_events[2].time_in_beats - (2.0 + 1.0 / 3.0)).abs() < 0.001);
    assert!((snare_events[3].time_in_beats - (2.0 + 2.0 / 3.0)).abs() < 0.001);
    // Beat 3
    assert!((snare_events[4].time_in_beats - 3.0).abs() < 0.001);
}
