use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_op_xy_punch_in_fx_and_shorthands() {
    let script = r"
    bpm: 136
    root: F#2
    scale: #dorian

    kick  = Drum(#kick, punch: 0.95)
    snare = Drum(#snare, snap: 0.90)
    hats  = Drum(#hat_closed)
    synth = PolySynth(voices: 4, waveform: #saw, cutoff: 2.5khz)
    bass  = PolySynth(voices: 1, waveform: #square, cutoff: 600hz)
    space = Reverb(room: 0.8, mix: 0.3)

    snare > space > out
    synth > space > out

    motif = [F#2 A2 B2 C#3 E3 C#3 B2 A2]
    mutated = motif.mutate(0.5)
    drunk_riff = motif.drunk(2)

    #live_jam 8bars {
      kick.four()
      snare.on(2, 4)
      hats.every(1/16)

      bass (mutated + drunk_riff)
      synth [F#m9:1bar A7:1bar Bm7:1bar C#m7:1bar] * 2

      // Punch-in performance effects
      synth.stutter(1/16, dur: 2beats)
      synth.wash(dur: 4beats)
      synth.dj_filter(from: -0.7, to: 0.0, dur: 8beats)
      kick.tape_stop(dur: 1beat)
      bass.sub_drop(F#1, dur: 2beats)

      // Turnaround fillers
      snare.fill(every: 4bars)
      snare.fill_roll(every: 4bars, hits: 16)
      hats.hihat_fill(every: 2bars)
      bass.break(every: 8bars, dur: 1bar)
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Expected graph");
    assert_eq!(graph.bpm, 136.0);
    assert_eq!(graph.scale, "dorian");
    assert!(graph.events.len() > 20);

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(1.5);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());

    for s in &left {
        assert!(!s.is_nan());
        assert!(!s.is_infinite());
    }
}

#[test]
fn test_ko2_preset_filters_and_lofi_macros() {
    let script = r#"
    bpm: 90
    root: C3
    scale: #minor

    kick   = Drum(#kick)
    snare  = Drum(#snare)
    sample = PolySynth(voices: 4, waveform: #triangle)
        .telephone()
        .underwater()
        .radio()
        .lofi()
    sub = PolySynth(voices: 1, waveform: #sine).sub_boost()

    #lofi_boombap 4bars {
      kick.on([1.0 2.5 3.0])
      snare.on(2, 4)
      sample [Cm9:1bar Abmaj7:1bar Fm9:2bars]

      // Punch-in scratch, freeze, turnaround last() pickup, & kick fill
      sample.scratch("fast", dur: 1beat)
      sample.freeze(dur: 2beats)
      last(2beats) {
          sub [_ G2 Bb2 C3]/8
      }
      kick.kick_fill(every: 4bars)
    }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Expected graph");
    assert!(graph.events.len() > 10);

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(1.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
}

#[test]
fn test_auto_transitions_between_sections() {
    let script = r"
    bpm: 132
    root: D2
    scale: #minor

    kick  = Drum(#kick)
    snare = Drum(#snare)
    lead  = PolySynth(voices: 4, waveform: #saw, cutoff: 2khz)

    #intro 8bars {
      kick.four()
      lead [D3 F3 A3 C4]/8
    }

    #drop 8bars {
      kick.four()
      snare.on(2, 4)
      lead [D3 F3 G3 A3]
      last(1bar) {
          lead.wash(dur: 4beats)
      }
    }

    #breakdown 8bars {
      lead [Dm9:4bars Bbmaj7:4bars]
      last(2beats) {
          lead.tape_stop(dur: 2beats)
      }
    }

    song {
        #intro      morph: 1bar
        #drop       morph: 1bar
        #breakdown
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Expected graph");
    assert!(graph.events.len() > 30);

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
    for s in &left {
        assert!(!s.is_nan());
        assert!(!s.is_infinite());
    }
}

#[test]
fn test_section_gap_and_overlap_merging() {
    let script = r"
    bpm: 130
    root: F2
    scale: #dorian

    kick = Drum(#kick)
    pad  = PolySynth(voices: 4, waveform: #saw, cutoff: 1.8khz)
    lead = PolySynth(voices: 2, waveform: #square, cutoff: 2.4khz)

    // 1. First Section: 8 bars long (bars 1..9)
    #intro 8bars {
      pad [Fm9:4bars Abmaj7:4bars]
    }

    // 2. Build section: 4 bars long
    #build 4bars {
      kick.four()
      lead [F2 Ab2 Bb2 C3]/8
    }

    // 3. Drop section: 8 bars long
    #drop 8bars {
      kick.four()
      lead [F3 Ab3 C4 Eb4]
      last(2beats) {
          lead.tape_stop(dur: 2beats)
      }
    }

    // Timeline gap (bar 11 after 2-bar gap from #intro) & 2-bar overlap/morph into #drop (bar 13)
    song {
        #intro
        11 #build
        13 #drop  morph: 2bars
    }

    live {
        launch: 2bars
        #drop then #intro
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Expected graph");
    assert!(graph.events.len() > 20);

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
    for s in &left {
        assert!(!s.is_nan());
        assert!(!s.is_infinite());
    }
}
