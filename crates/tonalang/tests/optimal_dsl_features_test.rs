use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_optimal_dsl_features() {
    let script = r"
bpm: 130
root: D2
scale: #phrygian

// 1. Direct Module Declarations with '#' symbol tags
kick  = Drum(#kick, punch: 0.95, decay: 300ms)
clap  = Drum(#clap, spread: 0.8)
hat_c = Drum(#hat_closed, brightness: 8khz)

sub_bass = Synth(waveform: #sine, cutoff: 250hz)
acid_303 = PolySynth(voices: 1, waveform: #saw, cutoff: 1.4khz, res: 0.8)
pad      = PolySynth(voices: 8, waveform: #saw, attack: 400ms, release: 800ms)

moog = LadderFilter(cutoff: 500hz, res: 0.75)
dist = Distortion(mode: #overdrive, drive: 0.3)

// 2. Clean Audio Routing Graph using '>'
kick > out
clap > out
hat_c > out
sub_bass > out
acid_303 > moog > dist > out
pad > out

// 3. Melodies as First-Class Variables and Transformations
main_theme = [D3 F3 A3 C4 Bb3 A3 F3 E3]
bass_line  = main_theme.octave(-2)
transposed = main_theme.transpose(5)
variation  = main_theme[0..4] + [G3 Bb3 C4 D4]

// 4. Multi-Track Section with First-Class Chords and Notes
#drop 4bars {
  kick.four()
  clap.on(2, 4)
  hat_c.every(1/16)

  sub_bass (bass_line + transposed)
  acid_303 variation
  pad      [Dm9:1bar Bbmaj7:1bar Gm9:1bar A7alt:1bar]@0.6
}
";

    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        compile_res.diagnostics
    );

    let graph = compile_res.graph.expect("Compiled graph must be generated");
    assert_eq!(graph.bpm, 130.0);
    assert_eq!(graph.root, "D2");
    assert_eq!(graph.scale, "phrygian");

    // Check provisioned nodes
    assert!(graph.nodes.contains_key("kick"), "kick node must exist");
    assert!(graph.nodes.contains_key("clap"), "clap node must exist");
    assert!(graph.nodes.contains_key("hat_c"), "hat_c node must exist");
    assert!(
        graph.nodes.contains_key("sub_bass"),
        "sub_bass node must exist"
    );
    assert!(
        graph.nodes.contains_key("acid_303"),
        "acid_303 node must exist"
    );
    assert!(graph.nodes.contains_key("pad"), "pad node must exist");
    assert!(graph.nodes.contains_key("moog"), "moog node must exist");
    assert!(graph.nodes.contains_key("dist"), "dist node must exist");

    // Check audio connections
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "acid_303" && c.target_id == "moog"),
        "acid_303 > moog connection must exist"
    );
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "moog" && c.target_id == "dist"),
        "moog > dist connection must exist"
    );

    assert!(
        graph.events.len() > 50,
        "Events count must be > 50, got {}",
        graph.events.len()
    );

    // Offline render test
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);

    assert!(!left.is_empty(), "Rendered left audio must not be empty");
    assert_eq!(left.len(), right.len(), "Stereo buffer channels must match");

    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must have audio energy (got {peak})"
    );
}
