use tonalang::lens::sidechain::{
    extract_sidechain_source, list_available_sidechain_sources, set_sidechain_source,
};

#[test]
fn test_extract_sidechain_source_pipe_style() {
    let script = r#"
kick = Drum()
bass = Synth().compress(thresh: -20db)
kick > bass.compress.sidechain
bass [C2]
"#;
    let source = extract_sidechain_source(script, "bass", "compress");
    assert_eq!(source, Some("kick".to_string()));

    let script_dotted = r#"
drums = Drum()
bass = Synth().compress(thresh: -20db)
drums.kick > bass.compress.sidechain
"#;
    let source_dotted = extract_sidechain_source(script_dotted, "bass", "compress");
    assert_eq!(source_dotted, Some("drums.kick".to_string()));

    let script_sc = r#"
kick = Drum()
bass = Synth().gate(rate: 1/8)
kick > bass.gate.sc
"#;
    let source_sc = extract_sidechain_source(script_sc, "bass", "gate");
    assert_eq!(source_sc, Some("kick".to_string()));

    let not_found = extract_sidechain_source(script, "lead", "compress");
    assert_eq!(not_found, None);
}

#[test]
fn test_extract_sidechain_source_argument_style() {
    let script_arg = r#"
kick = Drum()
bass = Synth().compress(thresh: -20db, sidechain: kick)
"#;
    let source = extract_sidechain_source(script_arg, "bass", "compress");
    assert_eq!(source, Some("kick".to_string()));

    let script_quoted = r#"
kick = Drum()
bass = Synth().compress(thresh: -20db, sidechain: "kick")
"#;
    let source_quoted = extract_sidechain_source(script_quoted, "bass", "compress");
    assert_eq!(source_quoted, Some("kick".to_string()));

    let script_gate = r#"
kick = Drum()
bass = Synth().gate(rate: 1/8, sidechain: kick)
"#;
    let source_gate = extract_sidechain_source(script_gate, "bass", "gate");
    assert_eq!(source_gate, Some("kick".to_string()));
}

#[test]
fn test_list_available_sidechain_sources() {
    let script = r#"
kick = Drum()
snare = Drum()
bass = Synth().compress()
lead = PolySynth()
"#;
    let available = list_available_sidechain_sources(script, "bass");
    assert_eq!(available, vec!["kick", "snare", "lead"]);

    let available_kick = list_available_sidechain_sources(script, "kick");
    assert_eq!(available_kick, vec!["snare", "bass", "lead"]);
}

#[test]
fn test_set_sidechain_source_insert_fresh() {
    let script = "kick = Drum()\nbass = Synth().compress(thresh: -20db)\nbass [C2]\n";
    let edit_res = set_sidechain_source(script, "bass", "compress", Some("kick"))
        .expect("Inserting sidechain routing should succeed");

    assert!(
        edit_res.new_source.contains("sidechain: kick"),
        "Updated chained `.compress(...)` source must contain canonical `sidechain: kick`: {}",
        edit_res.new_source
    );
    let extracted = extract_sidechain_source(&edit_res.new_source, "bass", "compress");
    assert_eq!(extracted, Some("kick".to_string()));
    assert!(
        edit_res.diagnostics.is_empty(),
        "New source should compile without diagnostics: {:?}",
        edit_res.diagnostics
    );
}

#[test]
fn test_set_sidechain_source_update_from_kick_to_snare() {
    let script = "kick = Drum()\nsnare = Drum()\nbass = Synth().compress(thresh: -20db)\nkick > bass.compress.sidechain\nbass [C2]\n";
    let edit_res = set_sidechain_source(script, "bass", "compress", Some("snare"))
        .expect("Updating sidechain routing should succeed");

    assert!(
        edit_res
            .new_source
            .contains("snare -> bass.compress.sidechain"),
        "Updated source must contain canonical `->` updated routing: {}",
        edit_res.new_source
    );
    assert!(
        !edit_res
            .new_source
            .contains("kick > bass.compress.sidechain"),
        "Prior routing must be replaced: {}",
        edit_res.new_source
    );
    let extracted = extract_sidechain_source(&edit_res.new_source, "bass", "compress");
    assert_eq!(extracted, Some("snare".to_string()));
    assert!(
        edit_res.diagnostics.is_empty(),
        "New source should compile without diagnostics: {:?}",
        edit_res.diagnostics
    );
}

#[test]
fn test_set_sidechain_source_clear() {
    let script = "kick = Drum()\nbass = Synth().compress(thresh: -20db)\nkick > bass.compress.sidechain\nbass [C2]\n";
    let edit_res = set_sidechain_source(script, "bass", "compress", None)
        .expect("Clearing sidechain routing should succeed");

    assert!(
        !edit_res
            .new_source
            .contains("kick > bass.compress.sidechain"),
        "Routing line should be removed: {}",
        edit_res.new_source
    );
    let extracted = extract_sidechain_source(&edit_res.new_source, "bass", "compress");
    assert_eq!(extracted, None);
    assert!(
        edit_res.diagnostics.is_empty(),
        "New source should compile without diagnostics: {:?}",
        edit_res.diagnostics
    );
}

#[test]
fn test_set_sidechain_source_argument_style_update_and_clear() {
    let script =
        "kick = Drum()\nsnare = Drum()\nbass = Synth().compress(thresh: -20db, sidechain: kick)\n";
    let edit_update = set_sidechain_source(script, "bass", "compress", Some("snare"))
        .expect("Updating argument sidechain routing should succeed");

    assert!(
        edit_update.new_source.contains("sidechain: snare"),
        "Updated source must contain sidechain: snare: {}",
        edit_update.new_source
    );
    let extracted = extract_sidechain_source(&edit_update.new_source, "bass", "compress");
    assert_eq!(extracted, Some("snare".to_string()));

    let edit_clear = set_sidechain_source(&edit_update.new_source, "bass", "compress", None)
        .expect("Clearing argument sidechain routing should succeed");

    assert!(
        !edit_clear.new_source.contains("sidechain:"),
        "sidechain parameter should be removed: {}",
        edit_clear.new_source
    );
    let extracted_cleared = extract_sidechain_source(&edit_clear.new_source, "bass", "compress");
    assert_eq!(extracted_cleared, None);
    assert!(
        edit_clear.diagnostics.is_empty(),
        "New source should compile without diagnostics: {:?}",
        edit_clear.diagnostics
    );
}
