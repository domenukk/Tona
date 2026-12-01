use tonband::{
    fast_math::FastMathExt,
    graph::{GraphMessage, GraphNode},
    modules::synth::SynthNode,
    tuning::*,
};

#[test]
fn test_scala_line_to_cents() {
    let cents = ScalaLine::Cents(1200.0);
    assert!((cents.to_cents() - 1200.0).abs() < f32::EPSILON);

    let ratio = ScalaLine::Ratio(2, 1);
    // 2/1 is an octave, should be 1200 cents.
    // Allow 1.0 cent tolerance for fast_log2 approximation error.
    assert!((ratio.to_cents() - 1200.0).abs() < 1.0);

    let perfect_fifth = ScalaLine::Ratio(3, 2);
    let expected_fifth = 1200.0 * (3.0_f32 / 2.0_f32).fast_log2();
    assert!((perfect_fifth.to_cents() - expected_fifth).abs() < 0.1);
}

#[test]
fn test_keyboard_mapping_from_kbm() {
    let kbm_data =
        "! Default KBM\n12\n0\n127\n60\n69\n440.0\n12\n0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n";
    let kbm = KeyboardMapping::from_kbm(kbm_data).unwrap();

    assert_eq!(kbm.size, 12);
    assert_eq!(kbm.first_midi_note, 0);
    assert_eq!(kbm.last_midi_note, 127);
    assert_eq!(kbm.middle_note, 60);
    assert_eq!(kbm.ref_note, 69);
    assert!((kbm.ref_freq - 440.0).abs() < f32::EPSILON);
    assert_eq!(kbm.formal_octave, 12);
    assert_eq!(kbm.mapping, vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
}

#[test]
fn test_keyboard_mapping_from_kbm_with_holes() {
    let kbm_data = "5\n60\n80\n60\n60\n261.625\n5\n0\nx\n2\nx\n4\n";
    let kbm = KeyboardMapping::from_kbm(kbm_data).unwrap();

    assert_eq!(kbm.size, 5);
    assert_eq!(kbm.mapping, vec![0, -1, 2, -1, 4]);
}

#[test]
fn test_keyboard_mapping_from_kbm_invalid() {
    let kbm_data = "invalid\n";
    let result = KeyboardMapping::from_kbm(kbm_data);
    assert!(result.is_err());
}

#[test]
fn test_keyboard_mapping_map_note() {
    let kbm = KeyboardMapping::default();

    // Middle note is 60, size is 12
    // Note 60 should be degree 0, octave 0
    assert_eq!(kbm.map_note(60), (0, 0));

    // Note 72 should be degree 0, octave 1
    assert_eq!(kbm.map_note(72), (0, 1));

    // Note 48 should be degree 0, octave -1
    assert_eq!(kbm.map_note(48), (0, -1));

    // Note 61 should be degree 1, octave 0
    assert_eq!(kbm.map_note(61), (1, 0));
}

#[test]
fn test_keyboard_mapping_map_note_out_of_range() {
    let kbm = KeyboardMapping {
        first_midi_note: 60,
        last_midi_note: 72,
        ..KeyboardMapping::default()
    };

    assert_eq!(kbm.map_note(59), (-1, 0));
    assert_eq!(kbm.map_note(73), (-1, 0));
}

#[test]
fn test_tuning_from_scl_invalid() {
    let scl = "invalid\nnotes\n";
    let result = Tuning::from_scl(scl, None);
    assert!(result.is_err());
}

#[test]
fn test_tuning_note_to_freq_default() {
    // 12-TET
    let scl = "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";
    let tuning = Tuning::from_scl(scl, None).unwrap();

    // A4 = 69 -> 440 Hz.  Allow 0.5 Hz tolerance for table lookup
    // and fast_exp2 approximation.
    assert!((tuning.note_to_freq(69) - 440.0).abs() < 0.5);

    // A3 = 57 -> 220 Hz.  0.1 Hz tolerance = 0.045%, well within
    // audible tuning precision.
    assert!((tuning.note_to_freq(57) - 220.0).abs() < 0.1);

    // E5 = 76 -> 440 * 2^(7/12) = 659.25 Hz.  0.5 Hz tolerance.
    assert!((tuning.note_to_freq(76) - 659.25).abs() < 0.5);
}

#[test]
fn test_tuning_note_to_freq_with_kbm() {
    let scl = "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";
    // KBM setting ref note to 60 (Middle C) at 261.625 Hz
    let kbm = "12\n0\n127\n60\n60\n261.625\n12\n0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n";

    let tuning = Tuning::from_scl(scl, Some(kbm)).unwrap();

    assert!((tuning.note_to_freq(60) - 261.625).abs() < 0.1);
}

#[test]
fn test_tuning_note_to_freq_f32_interpolation() {
    let scl = "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";
    let tuning = Tuning::from_scl(scl, None).unwrap();

    let f60 = tuning.note_to_freq(60);
    let f61 = tuning.note_to_freq(61);
    let f60_5 = tuning.note_to_freq_f32(60.5);

    // Linear interpolation should be roughly in the middle
    let expected = f60 + (f61 - f60) * 0.5;
    assert!((f60_5 - expected).abs() < 0.1);
}

#[test]
fn test_synth_node_tuning() {
    let mut synth = SynthNode::new(8);
    let scl = "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";
    synth.handle_message(GraphMessage::LoadScl {
        data: scl.as_bytes().to_vec(),
    });

    assert!(synth.tuning_table.is_some());
}

#[cfg(feature = "super-nodes")]
#[test]
fn test_sampler_node_tuning() {
    use tonband::modules::sampler::SamplerNode;
    let mut sampler = SamplerNode::new(8);
    let scl = "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";
    sampler.handle_message(GraphMessage::LoadScl {
        data: scl.as_bytes().to_vec(),
    });

    assert!(sampler.tuning_table.is_some());
}
