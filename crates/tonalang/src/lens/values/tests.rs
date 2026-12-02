use super::*;
use crate::lexer::Lexer;

#[test]
fn infer_parameter_bounds_and_in_code_values_use_lfo_rate_range() {
    let (min_v, max_v, def_v, unit, is_log) = infer_parameter_bounds("Chorus", "rate", Some("hz"));
    assert!((min_v - 0.05).abs() < 1e-6);
    assert!((max_v - 20.0).abs() < 1e-6);
    assert!((def_v - 1.0).abs() < 1e-6);
    assert_eq!(unit, "hz");
    assert!(!is_log);

    let src = "let sub = PolySynth(cutoff: 160.hz, resonance: 0.25).chorus(rate: 0.8.hz, depth: 0.50, mix: 0.35).phaser(rate: 0.25.hz, depth: 0.65, feedback: 0.40)";
    let tokens = Lexer::new(src).tokenize().expect("tokenize");
    let vals = extract_in_code_values(src, &tokens);
    let rate_vals: Vec<_> = vals.iter().filter(|v| v.param_name == "rate").collect();
    assert_eq!(rate_vals.len(), 2);
    for rv in rate_vals {
        assert!((rv.min_value - 0.05).abs() < 1e-6);
        assert!((rv.max_value - 20.0).abs() < 1e-6);
    }
}

#[test]
fn extract_in_code_values_extracts_drum_machine_kit_tags_and_skips_stage_selectors() {
    let src = r#"let kick = DrumMachine(kit: #techno, punch: 0.85)
keys.eq#1.low_gain = 2.db"#;
    let tokens = Lexer::new(src).tokenize().expect("tokenize");
    let vals = extract_in_code_values(src, &tokens);
    let kit_val = vals
        .iter()
        .find(|v| v.param_name == "kit")
        .expect("kit #techno extracted");
    assert_eq!(kit_val.owner_id, "kick");
    assert_eq!(kit_val.kind, InCodeTokenKind::SymbolTag);
    assert_eq!(kit_val.raw_text, "#techno");
    assert_eq!(
        &kit_val.allowed_tags[..6],
        &[
            "#default",
            "#acoustic",
            "#boom_bap",
            "#punchy_dance",
            "#sub_boom",
            "#techno"
        ]
    );
    assert!(!vals.iter().any(|v| v.raw_text == "#1"));
}

#[test]
fn extract_in_code_values_skips_song_bar_ranges_and_section_placement_refs() {
    let src = r#"let sub = PolySynth(cutoff: 160.hz, resonance: 0.25).autopan(rate: 2.0.hz, depth: 0.75)
#drop 4.bars { sub[C2 _ C2 Eb2] }
song { 1..5 #drop }"#;
    let tokens = Lexer::new(src).tokenize().expect("tokenize");
    let vals = extract_in_code_values(src, &tokens);
    let names: Vec<&str> = vals.iter().map(|v| v.param_name.as_str()).collect();
    assert_eq!(
        names,
        vec!["cutoff", "resonance", "rate", "depth", "duration"]
    );
    assert!(
        !vals
            .iter()
            .any(|v| v.raw_text == "1" || v.raw_text == "5" || v.raw_text == "#drop")
    );
}
