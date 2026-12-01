use super::*;

#[test]
fn extract_sections_ignores_song_mix_perform_blocks_and_loop_ranges() {
    let src = "bpm: 174\nloop: 4.bars\nreese = PolySynth(cutoff: 240.hz)\n#intro 4.bars {\n    reese[F1 _ _ _ C1 _ Eb1 _]\n}\nmix {\n    reese: -2.db\n}\nperform {\n    reese.cutoff = 400.hz\n}\nsong {\n    loop 1..5\n    1..5 #intro\n}\n";
    let tokens = Lexer::new(src).tokenize().expect("tokenize");
    let (sections, _) = extract_sections_and_routing(src, &tokens);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].name, "intro");
}

#[test]
fn extract_sections_and_routing_recognizes_voice_and_multiline_pipe_chains() {
    let src = include_str!("../../../../../examples/midnight_signal_vocal_anthem.tona");
    let lens = crate::lens::extract_document_lens(src);
    let inst_ids: Vec<&str> = lens
        .instruments
        .iter()
        .map(|i| i.instrument_id.as_str())
        .collect();
    assert!(
        inst_ids.contains(&"lead_vox"),
        "expected lead_vox in instruments, got: {inst_ids:?}"
    );
    assert!(
        inst_ids.contains(&"choir_harm"),
        "expected choir_harm in instruments, got: {inst_ids:?}"
    );
    assert!(
        inst_ids.contains(&"vox_chop"),
        "expected vox_chop in instruments, got: {inst_ids:?}"
    );

    let exploded = crate::workspace::lanes::explode_into_lane_files(src)
        .expect("explode_into_lane_files should succeed on midnight_signal_vocal_anthem.tona");
    let ws_files = crate::lens::workspace_files_from_lane_workspace(&exploded);
    assert!(
        ws_files.contains_key("tracks/lead_vox.tona"),
        "expected tracks/lead_vox.tona in workspace_files, keys: {:?}",
        ws_files.keys().collect::<Vec<_>>()
    );
    assert!(
        ws_files.contains_key("tracks/choir_harm.tona"),
        "expected tracks/choir_harm.tona in workspace_files"
    );
    assert!(
        ws_files.contains_key("tracks/vox_chop.tona"),
        "expected tracks/vox_chop.tona in workspace_files"
    );
}

#[test]
fn test_vst3_bare_decl_in_lens() {
    let src = "bpm: 120\nlead = Vst3()\nmix {\n    lead 0.db\n    master 0.db\n}\n";
    let lens = crate::lens::extract_document_lens(src);
    let inst_ids: Vec<&str> = lens
        .instruments
        .iter()
        .map(|i| i.instrument_id.as_str())
        .collect();
    assert!(inst_ids.contains(&"lead"), "got: {inst_ids:?}");
}
