use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_wasm_compilation_and_offline_render_e2e() {
    let source = r"
bpm: 130
root: D2
scale: #phrygian

kick = Drum(#kick, punch: 0.95)
sub  = PolySynth(waveform: #sine)

kick > out
sub  > out

#beat 1bar {
    kick.four()
    sub [D2:1beat D2:1beat D2:1beat D2:1beat]
}
";

    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics must be empty: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should be generated");
    assert_eq!(graph.bpm, 130.0);
    assert_eq!(graph.root, "D2");
    assert!(graph.scale == "phrygian" || graph.scale == "#phrygian");

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(1.0);
    assert_eq!(left.len(), 44100);
    assert_eq!(right.len(), 44100);

    let peak = left.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak > 0.01,
        "Rendered audio must produce substantial signal energy: {peak}"
    );

    for sample in &left {
        assert!(!sample.is_nan());
        assert!(!sample.is_infinite());
    }
}

#[test]
fn test_wasm_live_code_hotswap_during_playback_e2e() {
    let initial_code = r"
bpm: 128
root: D2
scale: #phrygian

kick = Drum(#kick, punch: 0.9)
kick > out

#intro 2bars {
    kick.four()
}
";

    let mut runtime = AudioRuntime::new(44100.0);
    let initial_res = compile(initial_code);
    let initial_graph = initial_res.graph.expect("Initial graph");
    runtime.load_graph(initial_graph, false);

    // Play and render first 1.0 second (0.0 to 1.0s @ 128 BPM = ~2.13 beats)
    runtime.play();
    let mut left_part1 = vec![0.0_f32; 44100];
    let mut right_part1 = vec![0.0_f32; 44100];
    runtime.process(&mut left_part1, &mut right_part1);

    let peak1 = left_part1.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak1 > 0.01,
        "First segment must have audio energy: {peak1}"
    );

    // Live Hot-Swap to Acid Drop mid-playback
    let mutated_code = r"
bpm: 128
root: D2
scale: #phrygian

kick = Drum(#kick, punch: 0.98)
acid = PolySynth(waveform: #saw, cutoff: 2.2khz, res: 0.8)

kick > out
acid > out

#drop 2bars {
    kick.four()
    acid [D2 F2 G2 Bb2 C3].vel(0.95)
}
";

    let mutated_res = compile(mutated_code);
    assert_eq!(mutated_res.diagnostics.len(), 0);
    let mutated_graph = mutated_res.graph.expect("Mutated graph");

    // Perform quantized hot-reload at 1 bar boundary
    runtime.hot_reload_quantized(mutated_graph, 1.0);

    // Continue processing seamlessly without stopping the transport
    let mut left_part2 = vec![0.0_f32; 44100];
    let mut right_part2 = vec![0.0_f32; 44100];
    runtime.process(&mut left_part2, &mut right_part2);

    let peak2 = left_part2.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak2 > 0.005,
        "Audio after live hot-swap must produce valid signal energy: {peak2}"
    );

    // Verify boundary continuity
    let last_sample = left_part1[left_part1.len() - 1];
    let first_sample = left_part2[0];
    let discontinuity = (first_sample - last_sample).abs();
    assert!(
        discontinuity < 0.8,
        "Boundary discontinuity must be smooth and click-free: {discontinuity}"
    );
}
