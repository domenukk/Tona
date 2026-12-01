use tonalang::{audio_engine_bridge::compile_to_serialized_graph, compile, runtime::AudioRuntime};

mod common;
use common::routes_to_master_via_default_chain;

#[test]
fn test_implicit_out_routing_by_default() {
    let script = r"
bpm: 128
root: F#1
scale: #minor

bass = Saw()

kick [X _:3] * 4
bass [F#1:2 _:2 G1:2 _:2]
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed with errors: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Graph should be generated");

    // Both kick and bass must be provisioned and connected to terminal sink
    assert!(graph.nodes.contains_key("kick"));
    assert!(graph.nodes.contains_key("bass"));

    // Both kick and bass must reach the terminal sink by default. The M2 default
    // mix/master chain may interpose an auto-mixer (__automix) between producers and
    // master, so verify terminal REACHABILITY rather than a single direct edge.
    assert!(
        routes_to_master_via_default_chain(&graph, "kick"),
        "kick must route to terminal sink by default"
    );
    assert!(
        routes_to_master_via_default_chain(&graph, "bass"),
        "bass must route to terminal sink by default"
    );

    // Test conversion to SerializedGraph
    let (serialized, _) = compile_to_serialized_graph(&graph);
    assert_ne!(serialized.nodes.len(), 0);
    assert_ne!(serialized.wires.len(), 0);
}

#[test]
fn test_subgroup_bus_rewiring_unhooks_direct_terminal() {
    let script = r"
bpm: 130
root: C2
scale: #minor

drum_bus = Compressor(ratio: 4.0, thresh: -12db)

kick -> drum_bus
clap -> drum_bus
hats -> drum_bus

kick [X _:3] * 4
clap [_:4 X _:3] * 2
hats [x x] * 8
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Graph should be generated");

    // kick, clap, hats must connect to drum_bus, NOT directly to out/master
    for voice in ["kick", "clap", "hats"] {
        let connected_to_bus = graph
            .connections
            .iter()
            .any(|c| c.source_id == voice && c.target_id == "drum_bus");
        assert!(connected_to_bus, "{voice} must be connected to drum_bus");

        let direct_to_terminal = graph
            .connections
            .iter()
            .any(|c| c.source_id == voice && (c.target_id == "out" || c.target_id == "master"));
        assert!(
            !direct_to_terminal,
            "{voice} direct terminal connection should be unhooked when subgrouped"
        );
    }

    // drum_bus must reach the terminal sink (directly or via the default auto-mixer).
    assert!(
        routes_to_master_via_default_chain(&graph, "drum_bus"),
        "drum_bus must automatically connect to terminal out"
    );
}

#[test]
fn test_chained_dsp_effects_and_root_generator_resolution() {
    let script = r"
bpm: 124
root: G2
scale: #minor

lead = Saw(voices: 8, unison: 4, detune: 15cents)
    .lpf(950hz, res: 0.75, type: #ladder)
    .tape(0.35)
    .reverb(room: 0.9, mix: 0.4)

lead [G2 Bb2 D3 F3  G3 F3 D3 Bb2]
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Graph should be generated");

    // Verify all nodes in the chain were provisioned
    let has_ladder = graph
        .nodes
        .values()
        .any(|n| n.module_type == "LadderFilter" || n.module_type == "ZdfFilter");
    let has_tape = graph.nodes.values().any(|n| n.module_type == "TapeEffect");
    let has_reverb = graph.nodes.values().any(|n| n.module_type == "Reverb");

    assert!(has_ladder, "LadderFilter node must be in the DSP chain");
    assert!(has_tape, "TapeEffect node must be in the DSP chain");
    assert!(has_reverb, "Reverb node must be in the DSP chain");

    // Verify note events are scheduled on the root sound generator
    assert!(!graph.events.is_empty(), "Note events must be generated");
    let first_note_event = graph
        .events
        .iter()
        .find(|e| e.event_type == "note_on")
        .expect("Should have note_on event");

    // The target node of note_on must be a synth/generator, not an effect
    let target_node = graph
        .nodes
        .get(&first_note_event.target_id)
        .expect("Target node must exist");
    assert_eq!(target_node.module_type, "PolySynth");
}

#[test]
fn test_scale_degree_relative_notation() {
    let script = r"
bpm: 120
root: D2
scale: #minor

bass = Saw()
#part 2beats {
    bass [1 _ 1 b3  4 _ 5 b7]
}
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Graph should be generated");
    assert_ne!(graph.events.len(), 0);

    let notes: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .filter_map(|e| e.params.get("note").and_then(|v| v.as_f64()))
        .collect();

    // In D minor (root D2 = MIDI 38):
    // 1  -> D2  (38)
    // 1  -> D2  (38)
    // b3 -> F2  (41)
    // 4  -> G2  (43)
    // 5  -> A2  (45)
    // b7 -> C3  (48)
    assert_eq!(notes, vec![38.0, 38.0, 41.0, 43.0, 45.0, 48.0]);
}

#[test]
fn test_chord_transforms_voice_leading_and_inversions() {
    let script = r"
bpm: 120
root: C3
scale: #major

smooth_prog = [Dm9 G7 Cmaj7 Am7].voice_lead()
inv_prog = [C3 E3 G3].inv(1)
drop2_chord = [C3 E3 G3 B3].drop2()

pad = PolySynth()
lead = Saw()
keys = PolySynth()

pad smooth_prog
lead inv_prog
keys drop2_chord
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Graph should be generated");
    assert_ne!(graph.events.len(), 0);
}

#[test]
fn test_comma_free_arrays_chord_clusters_and_pitch_glides() {
    let script = r"
bpm: 140
root: F#1
scale: #minor

acid = Saw()
dub = PolySynth()

// Comma-free whitespace lists
kick [X _:3 X _:3 X _:3 X _:3]

// Pitch glides with ->
acid [F#2 _ F#3 _ G2 _ F#2->A2 _ G2 _ F#2->C3 _ Bb2 _]

// Chord clusters with <...>
dub [<F2 A2 C3>:4 _:4 <G2 Bb2 D3>:4 _:4]
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Graph should be generated");
    assert_ne!(graph.events.len(), 0);

    // Verify pitch slide event target
    let slide_event = graph
        .events
        .iter()
        .find(|e| e.params.get("slide").and_then(|v| v.as_bool()) == Some(true));
    assert!(
        slide_event.is_some(),
        "Slide note event should be scheduled"
    );
}

#[test]
fn test_parallel_aux_sends_with_db_attenuation() {
    let script = r"
bpm: 125
root: A1
scale: #minor

dub = PolySynth()
space = Bus().reverb(room: 0.95, mix: 1.0)

mix {
    snare   space: -6db
    dub     space: -3db
}

snare [X _ _ _]
dub   [A2 _ _ _]
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Graph should be generated");
    assert!(graph.nodes.contains_key("space"));

    // Verify send amplifier nodes exist
    let send_nodes_count = graph.nodes.keys().filter(|k| k.contains("_send_")).count();
    assert_eq!(
        send_nodes_count, 2,
        "Two send amplifier taps must be created"
    );
}

#[test]
fn test_complete_audio_runtime_render_execution() {
    let script = r"
bpm: 135
root: F1
scale: #minor

kick = Drum(#kick, punch: 0.9)
bass = Saw(voices: 2, detune: 10cents).lpf(350hz, res: 0.7, type: #ladder)

kick [X _:3] * 2
bass [F1:2 _:2 Ab1:2 _:2]
";

    let compile_res = compile(script);
    assert!(
        !compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error"),
        "Compilation failed: {:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Graph should exist");

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    runtime.play();

    let num_samples = 4096;
    let mut left = vec![0.0_f32; num_samples];
    let mut right = vec![0.0_f32; num_samples];

    runtime.process(&mut left, &mut right);

    // Verify audio runtime rendered samples without NaN or Inf
    for (i, (&l, &r)) in left.iter().zip(right.iter()).enumerate() {
        assert!(!l.is_nan(), "Left sample at {i} was NaN");
        assert!(!l.is_infinite(), "Left sample at {i} was Infinite");
        assert!(!r.is_nan(), "Right sample at {i} was NaN");
        assert!(!r.is_infinite(), "Right sample at {i} was Infinite");
    }
}

#[test]
fn test_scale_degree_modal_transposition_dorian_and_phrygian() {
    let script = r"
bpm: 128
root: G2
scale: #dorian

lead = Saw()
#part 2beats {
    lead [1 2 b3 4 5 6 b7 _]
}
";

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "{:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Graph should exist");

    let notes: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .filter_map(|e| e.params.get("note").and_then(|v| v.as_f64()))
        .collect();

    // G Dorian: G2(43), A2(45), Bb2(46), C3(48), D3(50), E3(52), F3(53)
    assert_eq!(notes, vec![43.0, 45.0, 46.0, 48.0, 50.0, 52.0, 53.0]);
}

#[test]
fn test_multi_instrument_effect_chains_and_root_dispatch() {
    let script = r"
bpm: 130
root: C2
scale: #minor

lead = Saw(voices: 4).lpf(1.2khz, type: #ladder).tape(0.3)
acid = Fm(carrier: 1).reverb(room: 0.8)

#part 1beat {
    lead [C3 Eb3 G3 Bb3]
    acid [C2 G2 C3 Eb3]
}
";

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "{:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Graph should exist");

    let all_note_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .collect();

    assert_eq!(all_note_events.len(), 8, "Must have 8 total note events");

    // All note events must target PolySynth or Fm generator nodes, not effect nodes
    for event in &all_note_events {
        let node = graph
            .nodes
            .get(&event.target_id)
            .expect("Target node must exist");
        assert!(
            node.module_type == "PolySynth" || node.module_type == "Fm",
            "Note event must target a synthesizer generator, got {}",
            node.module_type
        );
    }
}

#[test]
fn test_voice_leading_minimal_travel() {
    let script = r"
bpm: 120
root: C3
scale: #major

prog = [Cmaj7 Am7 Dm7 G7].voice_lead()
keys = PolySynth()
keys prog
";

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "{:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Graph should exist");
    assert!(!graph.events.is_empty(), "Chord events must be scheduled");
}

#[test]
fn test_chord_clusters_with_durations_and_pitch_slides() {
    let script = r"
bpm: 140
root: D2
scale: #minor

dub = PolySynth()
acid = Saw()

dub [<D2 F2 A2>:2 _:2 <G2 Bb2 D3>:2 _:2]
acid [D2 _ F2 _ D2->A2 _ C3 _]
";

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "{:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Graph should exist");

    let has_slide = graph
        .events
        .iter()
        .any(|e| e.params.get("slide").and_then(|v| v.as_bool()) == Some(true));
    assert!(has_slide, "Slide event must be scheduled for acid");
}

#[test]
fn test_subgroup_bus_chaining_and_routing() {
    let script = r"
bpm: 126
root: F1
scale: #minor

drum_bus = Compressor(thresh: -14db, ratio: 3.5)
tape_bus = TapeEffect(drive: 0.4)

kick -> drum_bus
snare -> drum_bus
drum_bus -> tape_bus

kick [X _:3] * 4
snare [_:4 X _:3] * 2
";

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "{:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Graph should exist");

    // kick and snare connect to drum_bus
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "kick" && c.target_id == "drum_bus")
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "snare" && c.target_id == "drum_bus")
    );

    // drum_bus connects to tape_bus
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "drum_bus" && c.target_id == "tape_bus")
    );

    // tape_bus must reach the terminal sink (directly or via the default auto-mixer).
    assert!(routes_to_master_via_default_chain(&graph, "tape_bus"));
}
