use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_mixer_channel_automation_and_panning() {
    let script = r"
bpm: 128
root: F1
scale: #minor

// 1. Explicit Mixer Console & Effects
desk = Mixer(master_gain: 0.95)
verb = Reverb(room: 0.85, mix: 0.5)
kick = Drum(#kick)
hat = Drum(#hat_closed)
synth = PolySynth(voices: 2, waveform: #saw, cutoff: 1000hz)

// 2. Routing to Mixer Channels
kick > desk
hat > desk
synth > desk

// Aux return routing from desk
desk > verb > out

// 3. Automation of Volume, Pan, and Effect Sends
#intro 16beats {
  kick.four()
  hat [x _ x x] * 4
  synth ([F2 Ab2 C3 Eb3]/4) * 4

  // Automate Synth Channel Volume Fader (fade in)
  desk.gain2 0.0 -> 0.9 over 16beats #exp

  // Automate Hi-Hat Stereo Pan (sweeping across stereo field)
  desk.pan1 -0.75 -> 0.75 over 16beats

  // Automate Reverb Send level before drop
  desk.aux1_send2 0.1 -> 0.8 over 16beats
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    assert!(graph.nodes.contains_key("desk"));
    assert!(graph.nodes.contains_key("verb"));

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(4.0);

    assert_eq!(left.len(), right.len());
    assert_ne!(left.len(), 0);
    let peak = left.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak > 0.001, "Audio must render with automated mixer");
}
