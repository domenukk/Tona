//! Exhaustive unit and integration tests for Scala (.scl) and Keyboard Mapping (.kbm)
//! micro-tuning parsing, edge cases, ratio interpretation, inline annotations, whitespace,
//! and safe mapping indexing.

use tonband::tuning::{KeyboardMapping, ScalaLine, Tuning};

#[test]
fn test_scl_whole_number_ratios_various_values() {
    // SCL scale where whole numbers represent whole-number ratios (N/1)
    let scl = r"
! whole_numbers.scl
Scale with whole number ratios
4
!
9/8
5/4
3
2
";
    let tuning = Tuning::from_scl(scl, None).expect("Should parse valid whole number ratio scale");
    assert_eq!(tuning.notes.len(), 4);
    assert_eq!(tuning.notes[0], ScalaLine::Ratio(9, 8));
    assert_eq!(tuning.notes[1], ScalaLine::Ratio(5, 4));
    assert_eq!(tuning.notes[2], ScalaLine::Ratio(3, 1));
    assert_eq!(tuning.notes[3], ScalaLine::Ratio(2, 1));

    // 2/1 must equal 1200 cents (octave)
    let cents_2 = tuning.notes[3].to_cents();
    assert!(
        (cents_2 - 1200.0).abs() < 1.0,
        "Ratio 2/1 should be ~1200 cents, got {cents_2}"
    );

    // 3/1 is tritave (1200 * log2(3) ≈ 1901.955 cents)
    let cents_3 = tuning.notes[2].to_cents();
    assert!(
        (cents_3 - 1901.955).abs() < 10.0,
        "Ratio 3/1 should be ~1901.955 cents, got {cents_3}"
    );
}

#[test]
fn test_scl_inline_annotations_after_ratios_and_cents() {
    let scl = r"! annotations.scl
Pythagorean 7-tone scale with comments
7
  9/8 major second
  81/64 pythagorean major third
  4/3 perfect fourth
  3/2 perfect fifth (701.955 cents)
  27/16 pythagorean major sixth
  243/128 pythagorean major seventh
  2 octave ratio (1200 cents)
";
    let tuning = Tuning::from_scl(scl, None).expect("Should parse SCL with inline annotations");
    assert_eq!(tuning.notes.len(), 7);
    assert_eq!(tuning.notes[0], ScalaLine::Ratio(9, 8));
    assert_eq!(tuning.notes[1], ScalaLine::Ratio(81, 64));
    assert_eq!(tuning.notes[2], ScalaLine::Ratio(4, 3));
    assert_eq!(tuning.notes[3], ScalaLine::Ratio(3, 2));
    assert_eq!(tuning.notes[4], ScalaLine::Ratio(27, 16));
    assert_eq!(tuning.notes[5], ScalaLine::Ratio(243, 128));
    assert_eq!(tuning.notes[6], ScalaLine::Ratio(2, 1));
}

#[test]
fn test_scl_leading_and_trailing_whitespace_and_tabs() {
    let scl = "\t  ! leading whitespace comment\n\t  Whitespace Scale\n  \t  3  \t  \n  ! comment \n \t 9/8 \t 2nd note  \n \t 81/64 \t 3rd note \n \t 2 \t octave \n";
    let tuning =
        Tuning::from_scl(scl, None).expect("Should parse SCL with leading/trailing whitespace");
    assert_eq!(tuning.notes.len(), 3);
    assert_eq!(tuning.notes[0], ScalaLine::Ratio(9, 8));
    assert_eq!(tuning.notes[1], ScalaLine::Ratio(81, 64));
    assert_eq!(tuning.notes[2], ScalaLine::Ratio(2, 1));
}

#[test]
fn test_scl_cents_with_annotations_and_fractions() {
    let scl = "! quarter-comma meantone.scl\nMeantone\n4\n193.15686 meantone whole tone\n386.31371 pure major third\n503.42157 meantone fourth\n1200.00000 octave\n";
    let tuning = Tuning::from_scl(scl, None).expect("Should parse SCL with cents and annotations");
    assert_eq!(tuning.notes.len(), 4);
    assert_eq!(tuning.notes[0], ScalaLine::Cents(193.15686));
    assert_eq!(tuning.notes[1], ScalaLine::Cents(386.31371));
    assert_eq!(tuning.notes[2], ScalaLine::Cents(503.42157));
    assert_eq!(tuning.notes[3], ScalaLine::Cents(1200.0));
}

#[test]
fn test_scl_invalid_formats() {
    // Zero denominator
    let scl_zero_denom = "! bad.scl\nBad\n1\n3/0\n";
    assert!(
        Tuning::from_scl(scl_zero_denom, None).is_err(),
        "Zero denominator should return Err"
    );

    // Invalid non-numeric token
    let scl_invalid = "! bad.scl\nBad\n1\nabc\n";
    assert!(
        Tuning::from_scl(scl_invalid, None).is_err(),
        "Non-numeric line should return Err"
    );

    // Missing notes count
    let scl_missing = "! bad.scl\nBad\n";
    assert!(
        Tuning::from_scl(scl_missing, None).is_err(),
        "Missing note count should return Err"
    );

    // Empty scl data
    let scl_empty = "";
    assert!(
        Tuning::from_scl(scl_empty, None).is_err(),
        "Empty SCL should return Err"
    );
}

#[test]
fn test_kbm_safe_indexing_short_mapping() {
    // Size = 12, but mapping only defines 4 entries: 0, 2, 4, 5.
    // Entries 4..11 are missing and must safely return -1 (unmapped) without out-of-bounds panic.
    let kbm_data = r"! short_mapping.kbm
12 ! size
0 ! first midi note
127 ! last midi note
60 ! middle note
69 ! ref note
440.0 ! ref freq
12 ! formal octave
0
2
4
5
";
    let kbm = KeyboardMapping::from_kbm(kbm_data).expect("Should parse KBM with short mapping");
    assert_eq!(kbm.size, 12);
    assert_eq!(kbm.mapping.len(), 4);

    // Key index 0 -> 0
    assert_eq!(kbm.map_note(60), (0, 0));
    // Key index 1 -> 2
    assert_eq!(kbm.map_note(61), (2, 0));
    // Key index 2 -> 4
    assert_eq!(kbm.map_note(62), (4, 0));
    // Key index 3 -> 5
    assert_eq!(kbm.map_note(63), (5, 0));

    // Key indices 4 through 11 are missing from mapping -> should return (-1, 0) safely
    for note in 64..=71 {
        assert_eq!(
            kbm.map_note(note),
            (-1, 0),
            "Unmapped key index for note {note} should return degree -1"
        );
    }

    // Octave 1: note 72 -> key index 0, octave 1 -> (0, 1)
    assert_eq!(kbm.map_note(72), (0, 1));
}

#[test]
fn test_kbm_unmapped_keys_case_insensitive_x() {
    let kbm_data = r"! unmapped_keys.kbm
5 ! size
0 ! first midi note
127 ! last midi note
60 ! middle note
60 ! ref note
261.625 ! ref freq
5 ! formal octave
0
x
2
X
4
";
    let kbm = KeyboardMapping::from_kbm(kbm_data).expect("Should parse KBM with x and X");
    assert_eq!(kbm.mapping, vec![0, -1, 2, -1, 4]);

    assert_eq!(kbm.map_note(60), (0, 0));
    assert_eq!(kbm.map_note(61), (-1, 0));
    assert_eq!(kbm.map_note(62), (2, 0));
    assert_eq!(kbm.map_note(63), (-1, 0));
    assert_eq!(kbm.map_note(64), (4, 0));
}

#[test]
fn test_kbm_empty_mapping_linear_fallback() {
    let kbm_data = r"! empty_mapping.kbm
7 ! size
0 ! first midi note
127 ! last midi note
60 ! middle note
69 ! ref note
440.0 ! ref freq
7 ! formal octave
";
    let kbm = KeyboardMapping::from_kbm(kbm_data).expect("Should parse KBM without mapping lines");
    assert_eq!(kbm.mapping.len(), 0);

    // Linear mapping fallback when mapping is empty: degree = key_idx
    for key in 0..7 {
        assert_eq!(kbm.map_note(60 + key), (key as i32, 0));
    }
    assert_eq!(kbm.map_note(67), (0, 1));
}

#[test]
fn test_kbm_out_of_midi_bounds() {
    let kbm_data = r"! bounded_kbm.kbm
12
36 ! first midi note = C2
84 ! last midi note = C6
60 ! middle note = C4
69 ! ref note = A4
440.0 ! ref freq
12 ! formal octave
0
1
2
3
4
5
6
7
8
9
10
11
";
    let kbm = KeyboardMapping::from_kbm(kbm_data).expect("Should parse bounded KBM");
    // Notes below 36 should be unmapped (-1, 0)
    assert_eq!(kbm.map_note(35), (-1, 0));
    assert_eq!(kbm.map_note(0), (-1, 0));

    // Notes above 84 should be unmapped (-1, 0)
    assert_eq!(kbm.map_note(85), (-1, 0));
    assert_eq!(kbm.map_note(127), (-1, 0));

    // Notes in bounds
    assert_eq!(kbm.map_note(36), (0, -2));
    assert_eq!(kbm.map_note(60), (0, 0));
    assert_eq!(kbm.map_note(84), (0, 2));
}

#[test]
fn test_tuning_frequency_generation_whole_number_ratio_and_kbm() {
    let scl = "! 7-tone just.scl\nJust Intonation\n7\n9/8\n5/4\n4/3\n3/2\n5/3\n15/8\n2\n";
    let kbm = "7\n0\n127\n60\n60\n261.625565\n7\n";

    let tuning = Tuning::from_scl(scl, Some(kbm)).expect("Should construct tuning with 7-tone scl");

    // Middle C (60) is ref note -> 261.625 Hz
    let f_c4 = tuning.note_to_freq(60);
    assert!(
        (f_c4 - 261.625_58).abs() < 0.2,
        "Middle C frequency should match ref freq, got {f_c4}"
    );

    // Note 67 is formal octave (degree 0, octave 1) -> 2 * f_c4 ≈ 523.25 Hz
    let f_c5 = tuning.note_to_freq(67);
    assert!(
        (f_c5 - 2.0 * f_c4).abs() < 0.5,
        "Octave note frequency should be double ref freq, got {f_c5}"
    );

    // Note 53 is octave below (degree 0, octave -1) -> 0.5 * f_c4 ≈ 130.81 Hz
    let f_c3 = tuning.note_to_freq(53);
    assert!(
        (f_c3 - 0.5 * f_c4).abs() < 0.5,
        "Octave below frequency should be half ref freq, got {f_c3}"
    );
}
