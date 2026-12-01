use tonalang::{
    compile,
    completion::{get_completions, get_hover_info, get_semantic_tokens},
    runtime::AudioRuntime,
};

#[test]
fn test_live_coding_editor_features_and_hotswap() {
    let initial_code = r"
bpm: 128
root: D2
scale: #phrygian

kick = Drum(#kick, punch: 0.95)
pad = PolySynth(voices: 8, waveform: #saw, attack: 400ms)

kick -> out
pad -> out

#intro 4bars {
    kick.four()
    pad [Dm9:2bars Bbmaj7:2bars].vel(0.6)
}
";

    // 1. Test Semantic Tokens / Syntax Highlighting
    let tokens = get_semantic_tokens(initial_code);
    assert!(!tokens.is_empty(), "Semantic tokens should be generated");
    assert!(
        tokens.iter().any(|t| t.token_type == "keyword"),
        "Keywords should be highlighted"
    );
    assert!(
        tokens.iter().any(|t| t.token_type == "type"),
        "Module types should be highlighted"
    );
    assert!(
        tokens.iter().any(|t| t.token_type == "chord"),
        "Chords should be highlighted"
    );

    // 2. Test Hover Information
    let note_hover = get_hover_info("D3", 1, 1).expect("Hover on note D3");
    assert!(
        note_hover.contents.contains("Hz"),
        "Hover note should display frequency"
    );

    let chord_hover = get_hover_info("Dm9", 1, 1).expect("Hover on chord Dm9");
    assert!(
        chord_hover.contents.contains("Dm9"),
        "Hover chord should display chord info"
    );

    let module_hover = get_hover_info("LadderFilter", 1, 1).expect("Hover on LadderFilter");
    assert!(
        module_hover
            .contents
            .to_ascii_lowercase()
            .contains("ladder")
            && module_hover.contents.contains("cutoff"),
        "Hover module should display filter details, got: {}",
        module_hover.contents
    );

    let method_hover = get_hover_info("four", 1, 1).expect("Hover on four");
    assert!(
        method_hover.contents.contains("kick"),
        "Hover method should display method details"
    );

    // 3. Test Autocompletion
    let completions = get_completions("voi");
    assert!(
        completions
            .iter()
            .any(|c| c.label == "voice_lead" || c.kind == "function" || c.kind == "method")
    );

    // 4. Test Live Mid-Song Code Mutation & Hot-Swapping
    let mut runtime = AudioRuntime::new(44100.0);
    let initial_res = compile(initial_code);
    assert!(
        initial_res.diagnostics.is_empty(),
        "Initial code must compile cleanly: {:?}",
        initial_res.diagnostics
    );
    let initial_graph = initial_res.graph.expect("Initial graph");
    runtime.load_graph(initial_graph, false);

    // Render first half (0 to 8 beats = 3.75s @ 128 BPM)
    let (left1, right1) = runtime.render_offline(2.0);
    assert_ne!(left1.len(), 0);
    assert_eq!(left1.len(), right1.len());

    // Live Hot-Swap: Mutate code half-way through to a peak-time Acid Drop
    let mutated_code = r"
bpm: 128
root: D2
scale: #phrygian

kick = Drum(#kick, punch: 0.98)
acid_303 = PolySynth(voices: 1, waveform: #saw, cutoff: 1.8khz, res: 0.85)
filter = LadderFilter(cutoff: 600hz, res: 0.8)

kick -> out
acid_303 -> filter -> out

#peak_drop 4bars {
    kick [x x x x  _ x x x  x _ _ _  _ _ _ _]
    acid_303 [D2 F2 G2 D2  Bb2 C3 D2 F2].vel(0.95)
}
";

    let mutated_res = compile(mutated_code);
    assert!(
        mutated_res.diagnostics.is_empty(),
        "Mutated code must compile cleanly: {:?}",
        mutated_res.diagnostics
    );
    let mutated_graph = mutated_res.graph.expect("Mutated graph");

    // Seamless live load with smooth voice crossfading (live_mode: true)
    runtime.load_graph(mutated_graph, true);

    // Render second half after hot-swap
    let (left2, right2) = runtime.render_offline(2.0);
    assert_ne!(left2.len(), 0);
    assert_eq!(left2.len(), right2.len());

    let peak2 = left2.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak2 > 0.001,
        "Audio after hot-reload must produce sound energy (peak: {peak2})"
    );
}
