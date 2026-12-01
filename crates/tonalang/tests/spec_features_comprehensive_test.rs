use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_user_defined_functions_and_synthdefs() {
    let script = r"
bpm: 128
root: C2
scale: #minor

fn add_octave(note) {
    note + 1octave
}

synthdef AcidVoice(cutoff: 800hz, res: 0.85, drive: 0.4) {
    Saw(decay: 240ms)
        .lpf(cutoff, res: res, drive: drive, type: #ladder)
        .distortion(#tube, drive: drive * 0.5)
}

acid1 = AcidVoice(cutoff: 1.2khz, drive: 0.6)
#part 1beat {
    acid1 [C2 add_octave(C2) Eb2 G2]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "{:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should exist");
    assert!(graph.nodes.contains_key("acid1"));
    let acid_notes: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "acid1")
        .collect();
    assert_eq!(acid_notes.len(), 4);
    assert_eq!(
        acid_notes[0].params.get("note").unwrap(),
        &serde_json::json!(36.0)
    );
    assert_eq!(
        acid_notes[1].params.get("note").unwrap(),
        &serde_json::json!(48.0)
    ); // Octave shifted
}

#[test]
fn test_stochastic_and_generative_combinators() {
    let script = r"
bpm: 120
root: F1
scale: #phrygian

theme = [F2 Ab2 C3 Eb3]
mapped = theme.map((note, i) => note + 7semitones)
filtered = theme.filter(note => note > F2)
probabilistic = theme.sometimes(note => note + 1octave)
oft = theme.often(note => note + 2octaves)
rar = theme.rarely(note => note - 1octave)

ch = choose([C3, Eb3, G3], [0.8, 0.1, 0.1])
r = rand(200hz, 800hz)
p = prob(0.5, C4, C2)

lead = Saw()
#part 1beat {
    lead mapped
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "{:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should exist");
    let lead_notes: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();
    assert_eq!(lead_notes.len(), 4);
    // `map` passes (element, index): F2 (41) + 7 semitones = 48
    assert_eq!(
        lead_notes[0].params.get("note").unwrap(),
        &serde_json::json!(48.0)
    );
}

#[test]
fn test_multisample_soundfont_sfz_node_creation() {
    let script = r#"
bpm: 120
root: C2

piano = Sample({
    "C1..B2 @ 0..64": "@piano/c1_pp.wav",
    "C1..B2 @ 65..127": "@piano/c1_ff.wav",
    "C3..B4 @ 0..64": "@piano/c3_pp.wav",
    "C3..B4 @ 65..127": "@piano/c3_ff.wav"
})

strings = Sample("@user/orchestra.sf2")
vintage_kit = Sample("@user/vintage_kit.sfz")

#part 1beat {
    piano [C2 E2 G2 B2]
}
"#;

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph should exist");
    assert!(graph.nodes.contains_key("piano"));
    assert!(graph.nodes.contains_key("strings"));
    assert!(graph.nodes.contains_key("vintage_kit"));
    assert_eq!(graph.nodes.get("piano").unwrap().module_type, "Sampler");
    assert_eq!(graph.nodes.get("strings").unwrap().module_type, "Sampler");
    assert_eq!(
        graph.nodes.get("vintage_kit").unwrap().module_type,
        "Sampler"
    );
}

#[test]
fn test_microtiming_offsets_and_grooves() {
    let script = r"
bpm: 120
#part 1bar {
    snare [_:4 x _:3 x _:7].nudge(+14ms)
    hats [x x x x _:12].nudge(-8ms)
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph should exist");
    let snare_hits: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "snare")
        .collect();
    assert_eq!(snare_hits.len(), 2);
    // In 120 BPM, 1 beat = 500ms. 14ms = 14 / 500 = 0.028 beats. Step 4 (beat 1.0) -> 1.028
    assert!(
        (snare_hits[0].time_in_beats - 1.028).abs() < 0.005,
        "Time was {}",
        snare_hits[0].time_in_beats
    );
}

#[test]
fn test_tempo_ramp_and_section_metric_modulation() {
    let script = r"
bpm: 120
#build 8bars {
    bpm 120 -> 144 over 8bars
    kick.four()
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph should exist");
    let tempo_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| {
            e.event_type == "automate"
                && (e.target_id == "transport"
                    || e.params.get("parameter").and_then(|v| v.as_str()) == Some("bpm"))
        })
        .collect();
    assert_eq!(tempo_events.len(), 1);
    assert_eq!(
        tempo_events[0].params.get("from").unwrap(),
        &serde_json::json!(120.0)
    );
    assert_eq!(
        tempo_events[0].params.get("to").unwrap(),
        &serde_json::json!(144.0)
    );
}

#[test]
fn test_full_audio_engine_render_with_new_spec_features() {
    let script = r#"
bpm: 135
root: F#1
scale: #phrygian

preset LeadVoice(cutoff: 1.4khz) = Saw(decay: 200ms).lpf(cutoff, res: 0.75, type: #ladder).tape(0.2)

my_lead = LeadVoice(cutoff: 1.8khz)
piano = Sample({ "C1..B4": "@piano/c3.wav" })

#part 1beat {
    my_lead [F#2 A2 C#3 E3]
    piano [F#1 C#2 F#2 A2]
}
"#;

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "{:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should exist");

    let mut runtime = AudioRuntime::new(48000.0);
    runtime.load_graph(graph, false);

    let mut out_l = vec![0.0f32; 128];
    let mut out_r = vec![0.0f32; 128];
    for _ in 0..10 {
        runtime.process(&mut out_l, &mut out_r);
    }
}

#[test]
fn test_degrees_unquoted_accidentals_ties_and_param_locks() {
    let script = r"
bpm: 120
root: C2
scale: #minor

bass = Synth(waveform: #saw)
bass2 = Synth(waveform: #saw)
#part 1bar {
    bass [1 _ 1 b3  4 ~ 5 b7:2@0.8 _:7]
    bass2 [1 _ 1 b3  4 ~ 5 b7:2@0.8 _:7] vel: 0.8
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph should exist");
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "bass")
        .collect();

    // 6 active notes: 1 (C2=36), 1 (C2=36), b3 (Eb2=39), 4 tied (F2=41), 5 (G2=43), b7 (Bb2=46)
    assert_eq!(
        events.len(),
        6,
        "Expected 6 degree note_on events, got {events:?}"
    );
    let pitches: Vec<f64> = events
        .iter()
        .map(|e| {
            e.params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap()
        })
        .collect();
    assert_eq!(pitches, vec![36.0, 36.0, 39.0, 41.0, 43.0, 46.0]);

    // Degree 4 (event index 3) is followed by `~`, so its duration (0.25 * 0.90 = 0.225) is extended by +0.25 beats = 0.475
    let deg4_dur = events[3]
        .params
        .get("duration_beats")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    assert!(
        (deg4_dur - 0.475).abs() < 1e-6,
        "Expected tied degree 4 duration 0.475 beats, got {deg4_dur}"
    );

    // Without explicit `vel:`, unlocked steps play at DEFAULT_VELOCITY (0.85) while b7:2@0.8 plays at 0.80
    let deg1_vel = events[0]
        .params
        .get("velocity")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    assert!(
        (deg1_vel - 0.85).abs() < 1e-6,
        "Expected unlocked degree 1 velocity 0.85, got {deg1_vel}"
    );
    let b7_vel = events[5]
        .params
        .get("velocity")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    assert!(
        (b7_vel - 0.80).abs() < 1e-6,
        "Expected b7@0.8 velocity 0.80, got {b7_vel}"
    );

    // With explicit `vel: 0.8`, SPEC §5.2 locked_step_velocity multiplies `0.8 * 0.8 = 0.64`
    let scaled_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "bass2")
        .collect();
    let scaled_b7_vel = scaled_events[5]
        .params
        .get("velocity")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    assert!(
        (scaled_b7_vel - 0.64).abs() < 1e-6,
        "Expected b7@0.8 with vel: 0.8 velocity 0.64 (0.8 * 0.8), got {scaled_b7_vel}"
    );
}

#[test]
fn test_play_chord_cluster_ties_and_cycling_articulation_arrays() {
    let script = r"
bpm: 120
pad = PolySynth(waveform: #saw)
#part 1bar, speed: 0.25 {
    pad [<C3 E3 G3>(cutoff: 1.2khz) ~ C4(cutoff: 3.2khz) ~].gate([0.5 0.5 0.5 0.5]).vel([0.9 0.9 0.6 0.6])
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph should exist");
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "pad")
        .collect();

    // 3 chord cluster notes at t=0.0 + 1 single note C4 at t=2.0 = 4 note_on events
    assert_eq!(events.len(), 4, "Expected 4 note_on events, got {events:?}");
    for ev in &events[0..3] {
        assert!((ev.time_in_beats - 0.0).abs() < 1e-6);
        let dur = ev
            .params
            .get("duration_beats")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        // 1.0 beat * 0.5 gate + 1.0 beat tie = 1.5 beats
        assert!(
            (dur - 1.5).abs() < 1e-6,
            "All 3 notes of <C3 E3 G3> must be extended to 1.5 beats by '~', got {dur} (events: {events:?})"
        );
        assert!(
            ev.params.contains_key("cutoff"),
            "Step cutoff lock must be applied to chord cluster notes"
        );
    }

    let c4_ev = events[3];
    assert!((c4_ev.time_in_beats - 2.0).abs() < 1e-6);
    let c4_dur = c4_ev
        .params
        .get("duration_beats")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    assert!(
        (c4_dur - 1.5).abs() < 1e-6,
        "C4 must be extended to 1.5 beats by trailing '~', got {c4_dur}"
    );
}

#[test]
fn test_melody_unquoted_ties_with_gates_vels_and_cutoffs() {
    let script = r"
bpm: 120
lead = Synth(waveform: #saw)
#part 1bar, speed: 0.25 {
    lead [F3(cutoff: 1.2khz) ~ Ab3(cutoff: 2.4khz) ~].gate([0.5 0.5 0.8 0.8]).vel([1.0 1.0 0.5 0.5])
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph should exist");
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead")
        .collect();

    assert_eq!(
        events.len(),
        2,
        "Unquoted '~' ties must not spawn extra notes when cutoffs/gates/vels are passed"
    );
    let dur0 = events[0]
        .params
        .get("duration_beats")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    let dur1 = events[1]
        .params
        .get("duration_beats")
        .and_then(serde_json::Value::as_f64)
        .unwrap();
    assert!(
        (dur0 - 1.5).abs() < 1e-6,
        "F3 duration should be 0.5 + 1.0 = 1.5, got {dur0}"
    );
    assert!(
        (dur1 - 1.8).abs() < 1e-6,
        "Ab3 duration should be 0.8 + 1.0 = 1.8, got {dur1}"
    );
}

#[test]
fn test_arp_unquoted_chord_notes_and_diverge_mode() {
    let script = r"
bpm: 120
root: C3
scale: #minor

lead1 = Synth(waveform: #saw)
lead2 = Synth(waveform: #saw)

#part 1beat {
    lead1.arp(Cm7, 1/16, mode: #diverge, octaves: 1, dur: 1beat)
    lead2.arp([C3, Eb3, G3, Bb3], 1/16, mode: #converge, octaves: 1, dur: 1beat)
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph should exist");

    let diverge_pitches: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead1")
        .map(|e| {
            e.params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap()
        })
        .collect();
    // Cm7 = [60, 63, 67, 70] -> #diverge starts from middle (63, 67) then outer (60, 70)
    assert_eq!(diverge_pitches, vec![63.0, 67.0, 60.0, 70.0]);

    let converge_pitches: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead2")
        .map(|e| {
            e.params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap()
        })
        .collect();
    // [C3, Eb3, G3, Bb3] = [48, 51, 55, 58] -> #converge starts from outer (48, 58) then middle (51, 55)
    assert_eq!(converge_pitches, vec![48.0, 58.0, 51.0, 55.0]);
}
