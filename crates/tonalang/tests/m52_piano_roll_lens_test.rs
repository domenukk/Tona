//! M5.2: Piano Roll Editor lens verification tests.
//!
//! Validates `_` rest emission, full C0–C8 pitch range computation,
//! duration resizing, and per-step parameter locks with velocity preservation.

extern crate alloc;

use tonalang::{
    lens::piano_roll::{
        compute_piano_roll_pitch_rows, extract_melodic_sequences, extract_script_root_and_scale,
        update_piano_roll_step,
    },
    lexer::Lexer,
};

#[test]
fn test_m52_rest_emission_uses_underscore_never_dot() {
    let source = "track [C3 D3 E3 F3]";
    // Update step 1 to a rest
    let edit = update_piano_roll_step(source, 0, 1, vec!["_".to_string()], 0.8, 1.0, 1.0)
        .expect("update_piano_roll_step to rest should succeed");

    assert!(
        !edit.new_source.contains('.'),
        "Rests must use '_' and never '.', got: {}",
        edit.new_source
    );
    assert!(
        edit.new_source.contains('_'),
        "Expected '_' in new source: {}",
        edit.new_source
    );

    // Verify parsing preserves is_rest
    let mut lexer = Lexer::new(&edit.new_source);
    let tokens = lexer.tokenize().expect("tokenize");
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let sequences = extract_melodic_sequences(&edit.new_source, &tokens, &root, &scale);
    assert_eq!(sequences.len(), 1);
    assert!(sequences[0].steps[1].is_rest);
}

#[test]
fn test_m52_full_c0_to_c8_pitch_range() {
    let (scale_pitches, chromatic_pitches) = compute_piano_roll_pitch_rows("C3", "minor");

    // Chromatic range must span full C0 (MIDI 12) through C8 (MIDI 108)
    assert!(
        !chromatic_pitches.is_empty(),
        "Chromatic pitches should not be empty"
    );
    let top_chromatic = chromatic_pitches
        .first()
        .expect("top chromatic pitch exists");
    let bottom_chromatic = chromatic_pitches
        .last()
        .expect("bottom chromatic pitch exists");

    assert_eq!(
        top_chromatic.note_name, "C8",
        "Top pitch should be C8 (MIDI 108), got {} (MIDI {})",
        top_chromatic.note_name, top_chromatic.midi
    );
    assert_eq!(top_chromatic.midi, 108);

    assert_eq!(
        bottom_chromatic.note_name, "C0",
        "Bottom pitch should be C0 (MIDI 12), got {} (MIDI {})",
        bottom_chromatic.note_name, bottom_chromatic.midi
    );
    assert_eq!(bottom_chromatic.midi, 12);
    assert_eq!(chromatic_pitches.len(), 97); // 108 - 12 + 1 = 97

    // Scale pitches must also cover down to C0 and up to C8
    let top_scale = scale_pitches.first().expect("top scale pitch exists");
    let bottom_scale = scale_pitches.last().expect("bottom scale pitch exists");
    assert_eq!(top_scale.note_name, "C8");
    assert_eq!(top_scale.midi, 108);
    assert_eq!(bottom_scale.note_name, "C0");
    assert_eq!(bottom_scale.midi, 12);

    // Test updating a step to C0 and C8
    let source = "track [C3 D3]";
    let edit_c0 = update_piano_roll_step(source, 0, 0, vec!["C0".to_string()], 0.8, 1.0, 1.0)
        .expect("update to C0 should succeed");
    assert!(edit_c0.new_source.contains("C0"));

    let edit_c8 = update_piano_roll_step(source, 0, 1, vec!["C8".to_string()], 0.8, 1.0, 1.0)
        .expect("update to C8 should succeed");
    assert!(edit_c8.new_source.contains("C8"));
}

#[test]
fn test_m52_per_step_parameter_locks_and_velocity_preservation() {
    let source = "track [C3@0.85 D3@0.7]";

    // Update step 0 with a per-step parameter lock `(cutoff: 1.8.khz)`
    // Velocity 0.85 must be preserved!
    let edit1 = update_piano_roll_step(
        source,
        0,
        0,
        vec!["C3(cutoff: 1.8.khz)".to_string()],
        0.85,
        1.0,
        1.0,
    )
    .expect("lock edit should succeed");

    assert!(
        edit1.new_source.contains("cutoff: 1.8.khz"),
        "Expected cutoff param lock in: {}",
        edit1.new_source
    );
    assert!(
        edit1.new_source.contains("@0.85"),
        "Velocity 0.85 must be preserved in: {}",
        edit1.new_source
    );

    // Now update step 0 with another parameter lock `(pan: -0.3)`
    // Both cutoff and pan should be present and velocity preserved
    let edit2 = update_piano_roll_step(
        &edit1.new_source,
        0,
        0,
        vec!["C3(pan: -0.3)".to_string()],
        0.85,
        1.0,
        1.0,
    )
    .expect("second lock edit should succeed");

    assert!(
        edit2.new_source.contains("cutoff: 1.8.khz"),
        "Existing cutoff lock should not be clobbered: {}",
        edit2.new_source
    );
    assert!(
        edit2.new_source.contains("pan: -0.3"),
        "New pan lock should be added: {}",
        edit2.new_source
    );
    assert!(
        edit2.new_source.contains("@0.85"),
        "Velocity must remain preserved: {}",
        edit2.new_source
    );

    // Now update step 0 duration to 2.0 without passing param locks; existing locks must stay
    let edit3 = update_piano_roll_step(
        &edit2.new_source,
        0,
        0,
        vec!["C3".to_string()],
        0.85,
        2.0,
        1.0,
    )
    .expect("duration edit should succeed");

    assert!(
        edit3.new_source.contains(":2"),
        "Duration :2 should be formatted: {}",
        edit3.new_source
    );
    assert!(
        edit3.new_source.contains("cutoff: 1.8.khz"),
        "Param locks must stay when duration updated: {}",
        edit3.new_source
    );
    assert!(
        edit3.new_source.contains("@0.85"),
        "Velocity must stay when duration updated: {}",
        edit3.new_source
    );
}

#[test]
fn test_m52_duration_resize_via_colon_notation() {
    let source = "track [C3 D3]";

    // Update step 0 with duration :4 via note_names
    let edit1 = update_piano_roll_step(source, 0, 0, vec!["C3:4".to_string()], 0.8, 1.0, 1.0)
        .expect("update :4 should succeed");

    assert!(
        edit1.new_source.contains("C3:4"),
        "Expected C3:4 in: {}",
        edit1.new_source
    );

    // Verify extraction parses duration_steps == 4.0
    let mut lexer = Lexer::new(&edit1.new_source);
    let tokens = lexer.tokenize().expect("tokenize");
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let sequences = extract_melodic_sequences(&edit1.new_source, &tokens, &root, &scale);
    assert_eq!(sequences[0].steps[0].duration_steps, 4.0);
}
