use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_strudel_parity_and_beyond() {
    let script = r"
bpm: 126
root: D2
scale: #dorian

// 1. Direct Module Declarations with 1:1 audio_engine Node Mapping
kick      = Drum(#kick, punch: 0.96, decay: 350ms)
clap      = Drum(#clap, spread: 0.8)
hat       = Drum(#hat_closed, brightness: 8.5khz)
acid      = PolySynth(voices: 1, waveform: #saw, cutoff: 1.6khz, res: 0.82)
pad       = PolySynth(voices: 8, waveform: #saw, attack: 500ms, release: 1.2s)
filter    = LadderFilter(cutoff: 800hz, res: 0.7)
dist      = Distortion(#overdrive, drive: 0.3)
sidechain = Compressor(ratio: 4.0, attack: 5ms, release: 120ms)

// 2. High-Performance Audio Routing Piping
kick -> out
clap -> out
hat -> out
acid -> filter -> dist -> sidechain -> out
pad -> sidechain -> out

// 3. Mini-Notation & Pattern Expressiveness
#groove 4bars {
    kick [x x x x  _ x x _  x x x x  _ x x _]
    clap [_ x _ x]/4
    hat  [x x x x  x x x x  x x x _  x x x x].vel(0.75)
    acid [D2 F2 G2 D2  Bb2 C3 D2 F2].vel(0.9)
    pad  [Dm9:1bar  Gm9:1bar  Bbmaj7:1bar  A7:1bar].vel(0.65)
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Expected compiled audio graph");
    assert_eq!(graph.bpm, 126.0);
    assert_eq!(graph.root, "D2");

    assert!(graph.nodes.contains_key("kick"));
    assert!(graph.nodes.contains_key("acid"));
    assert!(graph.nodes.contains_key("filter"));
    assert!(graph.nodes.contains_key("dist"));
    assert!(graph.nodes.contains_key("pad"));

    assert!(
        graph.events.len() > 40,
        "Expected >40 events from mini-notation, got {}",
        graph.events.len()
    );

    // Offline audio rendering test
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);

    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak > 0.001, "Expected non-silent peak audio (got {peak})");
}
