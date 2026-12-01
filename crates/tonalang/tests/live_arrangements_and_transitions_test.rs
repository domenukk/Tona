use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_live_arrangements_and_multi_section_focus() {
    let script = r"
bpm: 140
root: F#1
scale: #phrygian

kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
bass  = Saw(cutoff: 320hz)
acid  = Saw(cutoff: 900hz, res: 0.7)
pad   = PolySynth(waveform: #pad)
dub   = PolySynth(waveform: #saw)

#intro 8bars {
    kick [X _:3] * 4
    hats [X o x o] * 4
    acid [F#2 _ F#3 _  G2 _ F#2->A2 _]
}

#drop 16bars {
    kick  [X _:3] * 4
    snare [_:4 X _:3] * 2
    hats  [X o x o] * 4
    bass  [F#1:2 _:2 F#1 G1 _:2  F#1:2 _:2 A1 G1]
    acid  [F#2 _ F#3 _  G2 _ F#2->A2 _  G2 _ F#2->C3 _  Bb2 _ _ _]
}

#breakdown 8bars {
    pad [F#m9:2bars Gmaj7:2bars] * 2
    dub [F#2:1bar _:1bar  G2:1bar _:1bar] * 2
}

// Test multi-section layering in song timeline
song {
    #intro
    pad  1  #breakdown
    dub  1  #breakdown
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph must be compiled");
    assert_eq!(graph.bpm, 140.0);
    assert_eq!(graph.root, "F#1");
    assert_eq!(graph.scale, "phrygian");

    // Must have events from intro and breakdown (normalized start beat = 0.0)
    assert_ne!(graph.events.as_slice(), &[]);
    assert!(graph.events.iter().any(|e| e.target_id == "kick"));
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.target_id == "pad" || e.target_id == "dub")
    );
    // Must NOT have drop-exclusive events (like bass)
    assert!(!graph.events.iter().any(|e| e.target_id == "bass"));

    // Audio Runtime offline render test
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    assert!(!left.is_empty(), "Rendered audio must not be empty");
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must have energy (got {peak})"
    );
}

#[test]
fn test_song_arrangement_timeline_macro() {
    let script = r"
bpm: 130
root: D1
scale: #minor

kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
bass  = Saw(cutoff: 320hz)
lead  = Saw(cutoff: 1.8khz)

#intro 4bars {
    kick.four()
    hats.off()
}

#verse 8bars {
    kick.four()
    snare.on(2, 4)
    bass [D1:2 _:2 F1:2 _:2  G1:2 _:2 A1:2 _:2]
}

#drop 8bars {
    kick.four()
    snare.on(2, 4)
    hats.16ths()
    bass [D1:2 _:2 F1:2 _:2  G1:2 _:2 A1:2 _:2]
    lead [D3 F3 A3 C4  D4 C4 A3 F3]
}

// Assemble full arrangement order with repetitions
song {
    #intro x2
    #verse
    #drop x2
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph must be compiled");
    // Expected duration: intro * 2 (8 bars = 32 beats) + verse (8 bars = 32 beats) + drop * 2 (16 bars = 64 beats) = 128 beats
    assert_eq!(graph.loop_length_beats, 128.0);
    assert!(
        graph.events.len() > 100,
        "Arranged events must be > 100, got {}",
        graph.events.len()
    );

    // Audio runtime test
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.as_slice(), &[] as &[f32]);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must have energy (got {peak})"
    );
}

#[test]
fn test_generative_auto_transitions_and_punch_in() {
    let script = r"
bpm: 135
root: C2
scale: #minor

kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
acid  = Saw().lpf(cutoff: 600hz, res: 0.8, type: #ladder)
bass  = Saw(cutoff: 320hz)
pad   = PolySynth(waveform: #pad).delay(time: 3/16, mix: 0.3)

#build 8bars, transition: #riser {
    kick.four()
    every(4bars) {
        snare.roll(16, dur: 1bar)
    }
    acid [C2 _ Eb2 _  F2 _ G2 _]
    acid.lpf.cutoff 400hz -> 3.2khz over 8bars
}

#drop 16bars, transition: #wash_out {
    kick.four()
    snare.backbeat()
    hats.16ths()
    bass [C1:2 _:2 Eb1:2 _:2  F1:2 _:2 G1:2 _:2]
}

#breakdown 8bars, transition: #tape_stop {
    pad [Cm9:4bars Fm9:4bars]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph must be compiled");
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.event_type == "automate" || e.event_type == "note_on")
    );

    // Audio runtime test
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.as_slice(), &[] as &[f32]);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must have energy (got {peak})"
    );
}

#[test]
fn test_elektron_step_components_and_param_locks() {
    let script = r"
bpm: 128
root: A1
scale: #minor

kick = Drum(#kick)
acid = Saw(decay: 200ms).lpf(cutoff: 800hz, res: 0.85, type: #ladder)

// Per-step parameter locks and probability triggers
acid [
    A1(cutoff: 400hz)
    _
    C2(cutoff: 1.8khz, res: 0.9)
    _
    E2(cutoff: 2.8khz, decay: 450ms)
    _
    G2
    _
]

kick [X _:3 X?0.8 _:3]
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph must be compiled");
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.target_id.contains("saw") || e.target_id == "acid")
    );
    assert!(graph.events.iter().any(|e| e.params.contains_key("cutoff")));

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(1.5);
    assert_ne!(left.as_slice(), &[] as &[f32]);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must have energy (got {peak})"
    );
}

#[test]
fn test_encoder_parameter_sequencing_and_modulation() {
    let script = r"
bpm: 130
root: C2
scale: #minor

lead = Saw(voices: 4, attack: 10ms, decay: 250ms, sustain: 0.4, release: 400ms)
    .lpf(cutoff: 800hz, res: 0.8, type: #ladder)
    .delay(time: 3/16, feedback: 0.5)
fb_lfo = Lfo(rate: 0.5hz)
fb_lfo * 0.3 -> lead.delay.feedback

#main 1bar {
    lead [C2 _ Eb2 _  G2 _ Bb2 _]
    lead.cutoff = [400hz 800hz 1.6khz 3.2khz]
    lead.pan = [-0.8 0.8 -0.4 0.4]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph must be compiled");
    // Verify scheduled automation events for cutoff and pan
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.event_type == "automate" && e.params.contains_key("cutoff"))
    );
    assert!(
        graph
            .events
            .iter()
            .any(|e| e.event_type == "automate" && e.params.contains_key("pan"))
    );

    // Verify audio rendering
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.as_slice(), &[] as &[f32]);
    assert_eq!(left.len(), right.len());
    let peak = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.001,
        "Rendered peak audio must have energy (got {peak})"
    );
}

#[test]
fn test_transition_parameters_restore_at_next_section_downbeat() {
    let script = r"
bpm: 120
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 10khz, attack: 5ms, decay: 200ms, sustain: 0.8, release: 100ms)
kick = Drum(#kick, punch: 0.95)

lead -> out
kick -> out

#buildup 4bars {
    lead [C4:4@0.9] * 4
    last(2beats) {
        lead.tape_stop(dur: 2beats)
    }
}

#drop 4bars, transition: #tape_stop {
    kick [X _:3 _:12]
    lead [G4:4@0.95] * 4
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph must be compiled");
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    // Render all 8 bars = 16 seconds (at 120 BPM, 4 beats = 2s, 8 bars = 16s)
    let (left, right) = runtime.render_offline(16.0);
    assert_eq!(left.len(), 44100 * 16);
    assert_eq!(right.len(), 44100 * 16);

    // Check audio energy during the Drop (bars 4-8, seconds 8.0 to 16.0)
    let drop_start_sample = 44100 * 8;
    let drop_samples = &left[drop_start_sample + 4410..drop_start_sample + 44100 * 4];
    let drop_peak = drop_samples
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    let drop_rms =
        (drop_samples.iter().map(|&s| s * s).sum::<f32>() / drop_samples.len() as f32).sqrt();

    assert!(
        drop_peak > 0.1,
        "Drop must have high peak energy after tape stop transition (got peak = {drop_peak})"
    );
    assert!(
        drop_rms > 0.02,
        "Drop must have substantial RMS energy and NOT be muted (got rms = {drop_rms})"
    );
}
