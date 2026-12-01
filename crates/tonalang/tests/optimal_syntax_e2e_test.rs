use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_optimal_kit_block_syntax() {
    let source = "
        bpm: 128
        kit #techno {
            kick (punch: 0.99, decay: 420ms)
            clap (spread: 0.88, decay: 260ms)
            hat_c #hat_closed (brightness: 10.5khz, decay: 48ms)
        }
        #a 1bar {
            kick [X _ _ _  X _ _ _]
        }
    ";

    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should compile cleanly");

    // Verify kick node exists and is DrumMachine
    let kick = graph.nodes.get("kick").expect("kick node should exist");
    assert_eq!(kick.module_type, "DrumMachine");
    assert_eq!(kick.params.get("punch").unwrap().as_f64().unwrap(), 0.99);

    // Verify hat_c node exists with custom type tag hat_closed
    let hat_c = graph.nodes.get("hat_c").expect("hat_c node should exist");
    assert_eq!(
        hat_c.params.get("type").unwrap().as_str().unwrap(),
        "hat_closed"
    );
}

#[test]
fn test_optimal_instrument_archetypes_and_auto_filter() {
    let source = "
        bpm: 120
        sub_bass   = Bass(#sine, cutoff: 320hz, res: 0.35, drive: 2.2)
        mau5_pluck = Pluck(#saw, cutoff: 1.2khz, res: 0.65, adsr: [4ms 220ms 0.2 110ms])
        lead_synth = Lead(#supersaw, voices: 8, cutoff: 4.8khz)
        lush_pad   = Pad(#pad, voices: 8, cutoff: 2.2khz)

        #a 1bar {
            sub_bass   [C2:1bar]
            mau5_pluck [C4:1bar]
        }
    ";

    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should compile cleanly");

    // Verify Bass node
    let sub = graph.nodes.get("sub_bass").expect("sub_bass should exist");
    assert_eq!(sub.module_type, "PolySynth");
    assert_eq!(sub.params.get("voices").unwrap().as_u64().unwrap(), 2);

    // Verify automatic filter created for sub_bass
    let sub_filter = graph
        .nodes
        .get("sub_bass_filter")
        .expect("sub_bass_filter should be automatically created");
    assert_eq!(sub_filter.module_type, "LadderFilter");
    assert_eq!(
        sub_filter.params.get("cutoff").unwrap().as_f64().unwrap(),
        320.0
    );

    // Verify Pluck node ADSR shorthand expansion
    let pluck = graph
        .nodes
        .get("mau5_pluck")
        .expect("mau5_pluck should exist");
    assert_eq!(pluck.params.get("attack").unwrap().as_f64().unwrap(), 0.004);
    assert_eq!(pluck.params.get("decay").unwrap().as_f64().unwrap(), 0.22);
    assert_eq!(pluck.params.get("sustain").unwrap().as_f64().unwrap(), 0.2);
    assert_eq!(pluck.params.get("release").unwrap().as_f64().unwrap(), 0.11);
}

#[test]
fn test_optimal_structural_cloning_with() {
    let source = "
        bpm: 128
        lead      = Lead(#saw, cutoff: 2.4khz, voices: 8)
        lead_high = lead.with(cutoff: 7.2khz, pitch: 12semitones)
        #a 1bar {
            lead_high [E4:1bar]
        }
    ";

    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should compile cleanly");

    let lead_high = graph
        .nodes
        .get("lead_high")
        .expect("lead_high clone should exist");
    assert_eq!(lead_high.module_type, "PolySynth");
    assert_eq!(
        lead_high.params.get("cutoff").unwrap().as_f64().unwrap(),
        7200.0
    );
}

#[test]
fn test_optimal_audio_render_e2e() {
    let source = "
        bpm: 128
        kit #punchy_dance {
            kick (punch: 0.99, decay: 420ms)
            clap (spread: 0.88, decay: 260ms)
        }
        pluck = Pluck(#saw, cutoff: 1.4khz, res: 0.55)
        #a 1bar {
            kick  [X _ _ _  X _ _ _]
            pluck [C4@0.9 Eb4@0.8 G4@0.85 Bb4@0.9]
        }
    ";

    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(res.graph.unwrap(), false);
    let (l, r) = rt.render_offline(2.0);
    assert!(!l.is_empty() && !r.is_empty());
    for &sample in l.iter().chain(r.iter()) {
        assert!(
            !sample.is_nan() && !sample.is_infinite(),
            "Audio buffer must not contain NaN or Inf samples"
        );
    }
}
