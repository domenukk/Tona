//! Test suite for M5.1: Drum Matrix Lens Editor
//! (`_`-rest canonical grid, multi-voice rows, velocity, probability, ratchets, and Euclidean controls).

use tonalang::{
    lens::drums::{
        DrumStepState, add_drum_voice, convert_drum_euclidean_to_steps, extract_drum_patterns,
        set_drum_euclidean, set_drum_euclidean_with_rotation, set_drum_step_cell,
        update_drum_step_cell,
    },
    lexer::Lexer,
};

#[test]
fn test_step_cell_mutations_emit_underscore_rests_and_two_spaces() {
    let source = r#"bpm: 128
section #drop 8.bars {
    kick [x . . . x . . . x . . . x . . .]
}
"#;

    let res = set_drum_step_cell(source, 0, 1, DrumStepState::Accent, 1.0)
        .expect("set_drum_step_cell should succeed");

    assert!(
        res.new_source
            .contains("[x X _ _  x _ _ _  x _ _ _  x _ _ _]"),
        "Must emit canonical _ rests and two spaces between 4-step beat groups:\n{}",
        res.new_source
    );
    assert!(
        !res.replacement_text.contains('.'),
        "Must never contain dot rests in drum brackets:\n{}",
        res.new_source
    );
}

#[test]
fn test_euclidean_conversion_in_place_bare_and_method() {
    let bare_source = r#"bpm: 124
section #groove 4.bars {
    kick [X _ _ _  x _ _ _  X _ _ _  x _ _ _]
}
"#;

    // Convert bare bracket to Euclidean x(5, 16)
    let res1 = set_drum_euclidean(bare_source, 0, 5, 16)
        .expect("set_drum_euclidean should succeed on bare bracket");
    assert!(
        res1.new_source.contains("kick [x(5, 16)]"),
        "Bare bracket should convert to [x(5, 16)] in place:\n{}",
        res1.new_source
    );

    // Convert bare bracket with rotation x(5, 16, 2)
    let res_rot = set_drum_euclidean_with_rotation(bare_source, 0, 5, 16, 2)
        .expect("set_drum_euclidean_with_rotation should succeed");
    assert!(
        res_rot.new_source.contains("kick [x(5, 16, 2)]"),
        "Bare bracket should convert to [x(5, 16, 2)] in place:\n{}",
        res_rot.new_source
    );

    // Convert method call .step([...]) to the canonical bracket Euclidean step `[x(5, 16)]`
    // (SPEC §5.2; `.step` and `euclid(k, n)` are removed spellings in Appendix B).
    let method_source = r#"bpm: 124
section #groove 4.bars {
    snare.step([_ _ _ _  X _ _ _  _ _ _ _  X _ _ _])
}
"#;
    let res2 = set_drum_euclidean(method_source, 0, 5, 16)
        .expect("set_drum_euclidean should succeed on .step");
    assert!(
        res2.new_source.contains("snare [x(5, 16)]"),
        ".step should convert to [x(5, 16)] in place:\n{}",
        res2.new_source
    );

    // Convert Euclidean back to step brackets in place
    let euclid_bare = r#"bpm: 124
section #groove 4.bars {
    perc [x(3, 8)]
}
"#;
    let res3 = convert_drum_euclidean_to_steps(euclid_bare, 0)
        .expect("convert_drum_euclidean_to_steps should expand to brackets");
    assert!(
        res3.new_source.contains("perc [x _ _ x  _ _ x _]"),
        "Euclid should expand to canonical brackets:\n{}",
        res3.new_source
    );

    // Editing a cell in a Euclidean pattern converts to explicit brackets
    let res4 = set_drum_step_cell(euclid_bare, 0, 1, DrumStepState::Hit, 0.8)
        .expect("set_drum_step_cell on euclidean should succeed");
    assert!(
        res4.new_source.contains("perc [x x _ x  _ _ x _]"),
        "Step edit on euclidean should expand to step brackets:\n{}",
        res4.new_source
    );
}

#[test]
fn test_velocity_probability_ratchet_parsing_and_emission() {
    let source = r#"bpm: 130
section #verse 8.bars {
    snare [X*2@0.8?0.5  _  _  _   x*4@0.9  _  _  _]
}
"#;

    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenize");
    let patterns = extract_drum_patterns(source, &tokens);
    assert_eq!(patterns.len(), 1);
    let pat = &patterns[0];
    assert_eq!(pat.cells.len(), 8);

    // Step 0: Accent + Ratchet 2 + Velocity 0.8 + Probability 0.5
    assert_eq!(pat.cells[0].state, DrumStepState::Accent);
    assert_eq!(pat.cells[0].subdivision, 2);
    assert!((pat.cells[0].velocity - 0.8).abs() < 0.05);
    assert!((pat.cells[0].probability - 0.5).abs() < 0.05);

    // Step 4: Hit + Ratchet 4 + Velocity 0.9
    assert_eq!(pat.cells[4].subdivision, 4);
    assert!((pat.cells[4].velocity - 0.9).abs() < 0.05);

    // Mutate step 2 to ghost roll with probability
    let res = update_drum_step_cell(source, 0, 2, DrumStepState::Ghost, 0.5, 0.75, 2)
        .expect("update_drum_step_cell should succeed");

    assert!(
        res.new_source.contains("o@0.5*2?0.75"),
        "Emitted cell should contain velocity, ratchet, and chance in canonical order:\n{}",
        res.new_source
    );
}

#[test]
fn test_multi_voice_rows_in_section() {
    let source = r#"bpm: 128
section #verse 16.bars {
    kick  [X _ _ _  x _ _ _  X _ _ _  x _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x x x x  x x x x  x x x x  x x x x]
    clap  [_ _ _ _  _ _ _ _  _ _ _ _  x _ _ _]
    perc  [x(3, 8, 2)]
}
"#;

    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize().expect("tokenize");
    let patterns = extract_drum_patterns(source, &tokens);

    assert_eq!(patterns.len(), 5, "Must parse all 5 drum voice rows");
    assert_eq!(patterns[0].instrument_id, "kick");
    assert_eq!(
        &source[patterns[0].call_span.start_byte..patterns[0].call_span.end_byte],
        "[X _ _ _  x _ _ _  X _ _ _  x _ _ _]"
    );
    assert_eq!(patterns[1].instrument_id, "snare");
    assert_eq!(patterns[2].instrument_id, "hats");
    assert_eq!(patterns[3].instrument_id, "clap");
    assert_eq!(patterns[4].instrument_id, "perc");
    assert_eq!(patterns[4].euclidean_hits, Some(3));
    assert_eq!(patterns[4].euclidean_steps, Some(8));
    assert_eq!(patterns[4].euclidean_rotation, Some(2));

    // Test adding a voice to the section
    let res = add_drum_voice(source, Some("verse"), "ride").expect("add_drum_voice should succeed");
    assert!(
        res.new_source
            .contains("ride [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]"),
        "Added voice must emit 16 canonical _ rests with 2-space beat groups:\n{}",
        res.new_source
    );

    let mut lexer2 = Lexer::new(&res.new_source);
    let tokens2 = lexer2.tokenize().expect("tokenize");
    let patterns2 = extract_drum_patterns(&res.new_source, &tokens2);
    assert_eq!(patterns2.len(), 6, "Must now have 6 drum voice rows");
    assert_eq!(patterns2[5].instrument_id, "ride");
}
