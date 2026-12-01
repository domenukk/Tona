#[test]
fn test_missing_sample_diagnostic() {
    let res = tonalang::compile(r#"brk = Sample("nonexistent_break_12345.wav")"#);
    assert!(
        !res.diagnostics.is_empty(),
        "Should emit diagnostic for missing sample"
    );
    let missing_diag = res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(tonalang::DiagnosticCode::MissingSampleFile));
    assert!(
        missing_diag.is_some(),
        "Expected DiagnosticCode::MissingSampleFile, got: {:?}",
        res.diagnostics
    );
    let diag = missing_diag.unwrap();
    assert_eq!(diag.severity.as_str(), "error");
    assert!(diag.message.contains("nonexistent_break_12345.wav"));
    assert!(diag.message.contains("Searched paths:"));
}

#[test]
fn test_bundled_sample_resolution() {
    let res = tonalang::compile(r#"brk = Sample("breaks/think.wav")"#);
    assert!(
        res.diagnostics.is_empty(),
        "Bundled sample 'breaks/think.wav' should resolve without diagnostics, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_spec_example_2_compiles() {
    let code = r#"
// Dust and Vinyl — boom bap, 88 BPM, F minor
bpm: 88
root: F1
scale: #minor
swing: 0.22
brk   = Sample("breaks/think.wav").slice(16, choke: true).saturate(0.3)
sub   = Sine(decay: 400ms)
keys  = PolySynth(waveform: #tine_piano, voices: 6).tremolo(rate: 1/8).lofi()
vinyl = Audio().hpf(200hz)
vox   = Audio(warp: #complex).compress(ratio: 3).reverb(mix: 0.15)
brk.duck(sub, amount: 0.5, release: 60ms)

mix {
    brk    -3db
    sub    -6db
    keys   -9db   pan: -0.2
    vinyl  -18db
    vox    -4db
}
#intro 4bars {
    vinyl "vinyl_crackle.wav"
    keys  [Fm9:2bars  Db9:2bars]
}
#verse 16bars {
    brk  [0 _ 2 _  4 _ 2 3  0 _ 2 _  4 _ 6.rev 7]
    sub  [1 ~ ~ _  _ _ _ _  b6 ~ ~ _  b7 ~ _ _]
    keys [Fm9:2bars  Db9:2bars] * 4
    every(4bars) { brk [0 _ 2 _  4 _ 2 3  12 13 14 15  12(pitch: +5semitones) 13 14 15] }
}
#hook 8bars < #verse {
    vinyl "vinyl_crackle.wav"
    keys.tremolo.depth 0.2 -> 0.6 over 8bars
}
song {
    #intro
    #verse
    #hook
    #verse
    #hook x2
    vox    5   "verse1_take2.wav"  bpm: 90  fade_in: 20ms  fade_out: 200ms
    vox    21  "hook_take5.wav"    loop: 4bars  dur: 8bars
    vox    45  "hook_take5.wav"    loop: 4bars  dur: 16bars  gain: -1db
    vinyl  21  _
}
"#;
    let res = tonalang::compile(code);
    println!("Example 2 Diagnostics: {:#?}", res.diagnostics);
    assert!(
        res.diagnostics.is_empty(),
        "Failed with diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_looper_compilation_and_record() {
    let code = r"
drums = Drum(#kick)
loop = Looper(bars: 2)
drums > loop.record()
";
    let res = tonalang::compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Failed with diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should exist");
    let loop_node = graph
        .nodes
        .get("loop")
        .expect("Looper node 'loop' should exist");
    assert_eq!(loop_node.module_type, "Looper");
    let has_conn = graph
        .connections
        .iter()
        .any(|c| c.source_id == "drums" && c.target_id == "loop");
    assert!(
        has_conn,
        "Expected audio connection from drums to loop, found: {:?}",
        graph.connections
    );
}

#[test]
fn test_resample_compilation_and_slicing() {
    let code = r"
lead = Saw(cutoff: 800hz)
lead [A4:1bar C5:1bar]
glitch = Sample(resample(lead, dur: 2bars)).slice(16)
";
    let res = tonalang::compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Failed with diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should exist");
    assert!(
        !graph.sample_buffers.is_empty(),
        "Sample buffers should contain the resampled buffer"
    );
    for (name, buf) in &graph.sample_buffers {
        println!(
            "Sample buffer: {name}, frames={}",
            buf.data.len() / buf.channels
        );
        assert!(
            !buf.data.is_empty(),
            "Buffer {name} should contain rendered samples"
        );
    }
    let glitch_node = graph.nodes.get("glitch").expect("Glitch node should exist");
    assert_eq!(
        glitch_node
            .params
            .get("slice_count")
            .and_then(|v| v.as_u64()),
        Some(16)
    );
}

#[test]
fn test_resample_direct_slice() {
    let code = r"
lead = Saw()
lead [E4:1bar]
glitch = resample(lead, dur: 2bars).slice(8)
";
    let res = tonalang::compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Failed with diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should exist");
    assert!(
        !graph.sample_buffers.is_empty(),
        "Sample buffers should contain the resampled buffer"
    );
    let glitch_node = graph.nodes.get("glitch").expect("Glitch node should exist");
    assert_eq!(
        glitch_node
            .params
            .get("slice_count")
            .and_then(|v| v.as_u64()),
        Some(8)
    );
}

#[test]
fn test_resample_with_section() {
    let code = r"
lead = Saw()
#solo 4bars {
    lead [A4:1bar B4:1bar C5:1bar D5:1bar]
}
bounced = Sample(resample(lead, dur: 4bars, section: #solo))
";
    let res = tonalang::compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Failed with diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should exist");
    assert!(
        !graph.sample_buffers.is_empty(),
        "Sample buffers should contain the resampled section"
    );
}
