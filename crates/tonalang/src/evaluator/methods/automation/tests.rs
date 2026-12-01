use crate::compile;

fn collect_cutoff_ramps(
    g: &crate::types::CompiledGraph,
    target: &str,
) -> Vec<(f64, f64, f64, f64)> {
    g.events
        .iter()
        .filter(|e| e.event_type == "automate" && e.target_id == target)
        .filter(|e| {
            e.params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                == Some("cutoff")
        })
        .map(|e| {
            let f = |k| e.params[k].as_f64().unwrap_or(0.0);
            (f("from"), f("to"), f("start_beat"), f("end_beat"))
        })
        .collect()
}

#[test]
fn test_ml39_a_target_only_and_multi_segment_ramps_continue_across_sections() {
    let src = "bpm: 120\nlead = PolySynth(cutoff: 800hz)\n#a 4bars {\n    lead.cutoff -> 2khz\n    lead [C4 _ _ _]\n}\n#b 8bars {\n    lead.cutoff -> 600hz over 4bars -> 3khz over 4bars\n    lead [C4 _ _ _]\n}\n";
    let g = compile(src).graph.expect("compiled graph");
    assert_eq!(
        collect_cutoff_ramps(&g, "lead"),
        alloc::vec![
            (800.0, 2000.0, 0.0, 16.0),
            (2000.0, 600.0, 16.0, 32.0),
            (600.0, 3000.0, 32.0, 48.0)
        ]
    );
}

#[test]
fn test_ml39_b_open_and_close_continue_from_previous_section_cutoff() {
    let src = "bpm: 120\nchords = PolySynth()\nchords_filter = LowPass(cutoff: 620hz)\nchords > chords_filter > out\n#intro 4bars {\n    chords [C4 _ _ _]\n    chords_filter.cutoff -> 1400hz\n}\n#groove 4bars {\n    chords [C4 _ _ _]\n    chords_filter.cutoff -> 800hz\n}\n";
    let g = compile(src).graph.expect("compiled graph");
    assert_eq!(
        collect_cutoff_ramps(&g, "chords_filter"),
        alloc::vec![(620.0, 1400.0, 0.0, 16.0), (1400.0, 800.0, 16.0, 32.0)]
    );
}

#[test]
fn test_ml39_c_step_preserves_16th_grid_on_multi_bar_dur_window() {
    let src = "bpm: 120\nkick = Drum(#kick)\n#intro 4bars {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n";
    let g = compile(src).graph.expect("compiled graph");
    let beats: Vec<f64> = g
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "kick")
        .map(|e| e.time_in_beats)
        .collect();
    assert_eq!(beats, (0..16).map(f64::from).collect::<Vec<f64>>());
}

#[test]
fn test_ml39_d_preset_and_sequential_fx_preserve_chain_tail() {
    let src = "bpm: 120\npreset Rhodes = PolySynth(osc: #sine).chorus(0.5hz).reverb(0.3)\nkeys = Rhodes()\ncomp = Compressor()\nkeys > comp > out\nlead = Saw()\nlead.lpf(1.2khz)\nlead.chorus(0.5hz)\n#intro 4bars {\n    keys [C4 _ _ _]\n    lead [G4 _ _ _]\n}\n";
    let g = compile(src).graph.expect("compiled graph");
    let next = |from: &str| {
        g.connections
            .iter()
            .find(|c| c.source_id == from && !c.is_modulation)
            .map(|c| c.target_id.clone())
    };
    let keys_reverb = next(&next("keys").expect("chorus")).expect("reverb");
    assert!(
        g.connections
            .iter()
            .any(|c| c.source_id == keys_reverb && c.target_id == "comp" && !c.is_modulation)
    );
    let lead_chorus = next(&next("lead").expect("lpf")).expect("chorus");
    assert!(
        g.connections
            .iter()
            .any(|c| c.source_id == lead_chorus && !c.is_modulation)
    );
}
