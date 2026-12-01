use crate::compile;

#[test]
fn test_chords_and_melody_sequencing_generates_events() {
    let res = compile(
        "bpm: 138\npad = PolySynth()\nacid = Synth()\n#main 1bar {\n    pad [Fm:2beats Db:2beats]\n    acid [F2 Gb2 C3 F2]\n}\n",
    );
    let g = res.graph.expect("compiled graph");
    assert!(
        g.events
            .iter()
            .any(|e| e.target_id == "pad"
                && matches!(e.event_type.as_str(), "play_chord" | "note_on"))
    );
    assert!(
        g.events
            .iter()
            .any(|e| e.target_id == "acid" && e.event_type == "note_on")
    );
}

#[test]
fn test_expressive_melody_degrees_arp_and_chords_articulation() {
    let res = compile(
        r"
            bpm: 112
            root: F3
            scale: #minor
            groove: #outrun
            arp_s = PolySynth()
            bass_s = Synth()
            pad_s = PolySynth()
            arp_pat = [F3 C4 F4 Ab4]
                .gate([0.40 0.80])
                .vel([1.0 0.50 0.85 0.55])
                .cutoff([1200 2800])
            bass_pat = [1 5 8 1]
                .gate([0.50 0.90])
                .vel([1.0 0.60])
            pad_pat = [Fm9:2beats Dbmaj7:2beats]
                .gate([0.55 0.92])
                .vel([1.0 0.72])
            #arp_sec 1beat {
                arp_s arp_pat
                bass_s bass_pat
            }
            #pad_sec 1bar {
                pad_s pad_pat
            }
            ",
    );
    assert!(
        res.diagnostics.is_empty(),
        "diagnostics: {:?}",
        res.diagnostics
    );
    let g = res.graph.expect("compiled graph");
    let arp_notes: alloc::vec::Vec<_> = g
        .events
        .iter()
        .filter(|e| e.target_id == "arp_s" && e.event_type == "note_on")
        .collect();
    assert_eq!(arp_notes.len(), 4);
    let d0 = arp_notes[0].params["duration_beats"].as_f64().unwrap();
    let d1 = arp_notes[1].params["duration_beats"].as_f64().unwrap();
    assert!(
        (d0 - 0.10).abs() < 1e-6,
        "expected d0=0.10, got d0={d0}, d1={d1}, arp_notes={arp_notes:?}"
    );
    assert!(
        (d1 - 0.20).abs() < 1e-6,
        "expected d1=0.20, got d1={d1}, arp_notes={arp_notes:?}"
    );
    let v0 = arp_notes[0].params["velocity"].as_f64().unwrap();
    let v1 = arp_notes[1].params["velocity"].as_f64().unwrap();
    assert!(
        v0 > v1,
        "expected downbeat velocity ({v0}) > upbeat velocity ({v1})"
    );
    assert!(
        arp_notes[0].params.contains_key("cutoff")
            && (arp_notes[0].params["cutoff"].as_f64().unwrap() - 1200.0).abs() < 1e-6
            && (arp_notes[1].params["cutoff"].as_f64().unwrap() - 2800.0).abs() < 1e-6,
        "expected per-step cutoff lock on arp_s note_on events"
    );
}

#[test]
fn test_chainable_array_vel_gate_cutoff_transforms_in_melody() {
    let res = compile(
        r"
            bpm: 112
            lead = PolySynth()
            riff = [F4 Ab4 C5 G4]
                .vel([1.0 0.55 0.90 0.60])
                .gate([0.35 0.85])
                .cutoff([1500 3200])
            #main 1beat {
                lead riff
            }
            ",
    );
    assert!(
        res.diagnostics.is_empty(),
        "diagnostics: {:?}",
        res.diagnostics
    );
    let g = res.graph.expect("compiled graph");
    let notes: alloc::vec::Vec<_> = g
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .collect();
    assert_eq!(notes.len(), 4);
    let d0 = notes[0].params["duration_beats"].as_f64().unwrap();
    let d1 = notes[1].params["duration_beats"].as_f64().unwrap();
    assert!((d0 - 0.25 * 0.35).abs() < 1e-6);
    assert!((d1 - 0.25 * 0.85).abs() < 1e-6);
    assert!(
        notes[0].params.contains_key("cutoff")
            && (notes[0].params["cutoff"].as_f64().unwrap() - 1500.0).abs() < 1e-6
            && (notes[1].params["cutoff"].as_f64().unwrap() - 3200.0).abs() < 1e-6
    );
}
