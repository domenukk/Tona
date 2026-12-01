use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_phase_continuous_live_hotswap_and_transport_persistence() {
    let code_v1 = r"
bpm: 120
root: C2
scale: #minor

lead = Saw(voices: 4).lpf(800hz, res: 0.7, type: #ladder).delay(time: 3/16, feedback: 0.4)
#a 8bars {
    lead [C2 _ Eb2 _  G2 _ Bb2 _]/8
    lead.cutoff 400hz -> 3.2khz over 8bars
}
";

    let res1 = compile(code_v1);
    assert!(
        res1.diagnostics.is_empty(),
        "Code V1 errors: {:?}",
        res1.diagnostics
    );
    let graph1 = res1.graph.expect("Graph 1 compiled");

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph1, false);

    // 1. Render first 2 seconds (4 beats at 120 BPM)
    let (l1, r1) = runtime.render_offline(2.0);
    assert_ne!(l1.len(), 0);
    assert_eq!(l1.len(), r1.len());
    let peak1 = l1.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(peak1 > 0.001, "First render must contain active audio");

    let mid_beat = runtime.current_beat;
    assert!(
        mid_beat > 3.9,
        "Current beat should be at ~4 beats after 2.0s @ 120 BPM"
    );

    // 2. Hot-swap to V2 during playback (smooth = true)
    let code_v2 = r"
bpm: 120
root: C2
scale: #minor

lead = Saw(voices: 4).lpf(1.6khz, res: 0.85, type: #ladder).delay(time: 3/16, feedback: 0.6)
sub  = Sine(decay: 200ms)

#a 8bars {
    lead [C2 Eb2 G2 Bb2  C3 Bb2 G2 Eb2]/8
    sub  [C1 _ _ _  C1 _ _ _]/8
}
";

    let res2 = compile(code_v2);
    assert!(
        res2.diagnostics.is_empty(),
        "Code V2 errors: {:?}",
        res2.diagnostics
    );
    let graph2 = res2.graph.expect("Graph 2 compiled");

    // Seamless hot-reload: must preserve current_beat and continuous node state
    runtime.load_graph(graph2, true);

    // Transport beat must NOT reset to 0.0 on hot-swap
    assert_eq!(
        runtime.current_beat, mid_beat,
        "Transport position must be preserved across smooth hot-swap"
    );

    // 3. Render next 2 seconds after hot-swap
    let (l2, r2) = runtime.render_offline(2.0);
    assert_ne!(l2.len(), 0);
    assert_eq!(l2.len(), r2.len());
    let peak2 = l2.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak2 > 0.001,
        "Second render after hot-swap must contain continuous audio"
    );
    assert!(
        runtime.current_beat > mid_beat + 3.9,
        "Transport beat must progress continuously"
    );
}

#[test]
fn test_nested_tuplet_subdivision_and_parameter_locks() {
    let script = r"
bpm: 120
root: F1
scale: #phrygian

lead = Saw(voices: 2)

// Step 1: C2, Step 2: [D2 E2 F2] triplet, Step 3: G2, Step 4: [A2 Bb2] doublet
#a 2bars {
    lead [
        C2:2beats
        [D2(cutoff: 1.2khz, res: 0.8) E2 F2(cutoff: 2.4khz)]:2beats
        G2:2beats
        [A2 Bb2(glide: 50ms)]:2beats
    ]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph compiled");
    // Verify scheduled events contain sub-step triplet timings
    let note_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .collect();
    assert!(
        note_events.len() >= 7,
        "Should contain at least 7 notes (1 + 3 + 1 + 2)"
    );

    // Step 2 triplet starts at beat 2.0 (step 1 is 2.0 beats); notes are at ~2.0, ~2.666, ~3.333
    let triplet_notes: Vec<_> = note_events
        .iter()
        .filter(|e| e.time_in_beats >= 1.99 && e.time_in_beats < 3.99)
        .collect();
    assert_eq!(
        triplet_notes.len(),
        3,
        "Step 2 should contain 3 triplet notes"
    );
    assert!(
        triplet_notes[0].params.contains_key("cutoff"),
        "First triplet note must contain P-locked cutoff"
    );
    assert!(
        triplet_notes[2].params.contains_key("cutoff"),
        "Third triplet note must contain P-locked cutoff"
    );

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must be non-zero (got {peak})"
    );
}

#[test]
fn test_multiline_conflict_free_calling_and_lambdas() {
    let script = r"
bpm: 128
root: G1
scale: #minor

theme = [G1 _ Bb1 _ C2 _ D2 _].map_velocity((i, v) => v * 0.9)

fn build_riff(pat, shift) {
    return (pat + shift)
        .filter(n => n >= G1)
        .every(2, +1octave)
}

acid    = Saw(voices: 1).lpf(800hz, res: 0.8, type: #ladder)
pan_lfo = Lfo(rate: 0.5hz, depth: 0.6)
pan_lfo -> acid.pan

#a 2bars {
    acid (build_riff(theme, 7semitones))
    acid.lpf.cutoff [400hz 900hz 1.8khz 600hz]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph compiled");
    assert!(graph.events.iter().any(|e| e.event_type == "note_on"));
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.event_type == "automate" && e.params.contains_key("cutoff"))
    );

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must have energy (got {peak})"
    );
}
