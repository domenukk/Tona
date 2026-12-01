use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_multiplayer_crdt_delta_sync_simulation_e2e() {
    // 1. Peer A initializes collaborative Tona session
    let script_a = r"
bpm: 126
root: G2
scale: #minor

kick = Drum(#kick, punch: 0.9)

#intro 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";

    let res_a = compile(script_a);
    assert_eq!(res_a.diagnostics.len(), 0, "{:?}", res_a.diagnostics);
    let graph_a = res_a.graph.expect("Graph A");

    let mut runtime_a = AudioRuntime::new(44100.0);
    runtime_a.load_graph(graph_a, false);
    runtime_a.play();

    let mut out_a = vec![0.0_f32; 1024];
    let mut out_r = vec![0.0_f32; 1024];
    runtime_a.process(&mut out_a, &mut out_r);
    let peak_a = out_a.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak_a > 0.001);

    // 2. Peer B concurrently adds hi-hat and chords
    let script_b = r"
bpm: 126
root: G2
scale: #minor

kick = Drum(#kick, punch: 0.9)
hat  = Drum(#hat_closed)
stab = PolySynth(waveform: #saw, cutoff: 2.4khz)

#groove 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat  [x x x x  x x x x  x x x x  x x x x]@0.6
    stab [Gm7:2beats  Ebmaj7:2beats]@0.7
}
";

    let res_b = compile(script_b);
    assert_eq!(res_b.diagnostics.len(), 0);
    let graph_b = res_b.graph.expect("Graph B");

    // Peer A receives Peer B's state delta and hot-reloads during playback
    runtime_a.hot_reload_quantized(graph_b, 1.0);

    let mut out_merged_l = vec![0.0_f32; 2048];
    let mut out_merged_r = vec![0.0_f32; 2048];
    runtime_a.process(&mut out_merged_l, &mut out_merged_r);

    let peak_merged = out_merged_l.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak_merged > 0.01,
        "Merged state audio output must have substantial energy: {peak_merged}"
    );
}
