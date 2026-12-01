//! Comprehensive test suite for ML.14:
//! Performance macro declaration and evaluation (`SPEC.md` §11).
//!
//! Syntax: `macro <name> = <init> -> { <target_path>: <min>..<max>, ... }`

use tonalang::{
    ast::{Expression, MacroDef, Statement},
    compile,
    lexer::Lexer,
    parser::Parser,
    types::constants::SEVERITY_WARNING,
};

#[test]
fn test_parse_ml14_macro_def_syntax() {
    let script = r"
macro energy = 0.5 {
    lead.lpf.cutoff: 400hz..6khz,
    space.reverb.mix: 0.15..0.55,
}
";
    let mut lexer = Lexer::new(script);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    let non_warning_diagnostics: Vec<_> = parser
        .diagnostics
        .iter()
        .filter(|d| d.severity != SEVERITY_WARNING)
        .collect();
    assert!(
        non_warning_diagnostics.is_empty(),
        "Expected clean parse, got diagnostics: {non_warning_diagnostics:?}"
    );

    assert_eq!(program.body.len(), 1);
    match &program.body[0] {
        Statement::MacroDef(MacroDef {
            name,
            initial_value,
            targets,
            ..
        }) => {
            assert_eq!(name, "energy");
            match initial_value {
                Expression::NumberLiteral { value, .. } => {
                    assert!((value - 0.5).abs() < 1e-6);
                }
                _ => panic!("Expected NumberLiteral for initial_value, got {initial_value:?}"),
            }
            assert_eq!(targets.len(), 2);
            assert_eq!(targets[0].path, "lead.lpf.cutoff");
            assert_eq!(targets[1].path, "space.reverb.mix");
        }
        other => panic!("Expected Statement::MacroDef, got {other:?}"),
    }
}

#[test]
fn test_legacy_macro_deprecation_diagnostic() {
    let script = r"
macro legacy_pattern = [1, 2, 3]
";
    let mut lexer = Lexer::new(script);
    let tokens = lexer.tokenize().expect("Lexing failed");
    let mut parser = Parser::new(tokens);
    let program = parser.parse();

    assert_eq!(program.body.len(), 1);
    match &program.body[0] {
        Statement::LegacyMacroDef { name, .. } => {
            assert_eq!(name, "legacy_pattern");
        }
        other => panic!("Expected Statement::LegacyMacroDef, got {other:?}"),
    }

    let removed_diag = parser.diagnostics.iter().find(|d| {
        d.code == Some(tonalang::types::DiagnosticCode::RemovedSpelling)
            && d.message.contains("RemovedSpelling")
    });
    let diags = &parser.diagnostics;
    assert!(
        removed_diag.is_some(),
        "Expected RemovedSpelling diagnostic for legacy macro, got: {diags:?}"
    );
}

#[test]
fn test_evaluate_macro_initial_value_half() {
    let script = r"
lead = Saw().lpf(400hz)
space = Bus().reverb(room: 0.9)
macro energy = 0.5 {
    lead.lpf.cutoff: 400hz..6khz,
    space.reverb.mix: 0.15..0.55,
}
";
    let res = compile(script);
    let non_warning: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity != SEVERITY_WARNING)
        .collect();
    assert!(non_warning.is_empty(), "Diagnostics: {non_warning:?}");

    let graph = res.graph.expect("Expected compiled graph");

    // Frequency target at initial knob value 0.5:
    // log-Hz scaling: 400 * (6000 / 400)^0.5 = 400 * sqrt(15) ≈ 1549.1933 Hz
    let cutoff = graph
        .param_at_beat("lead.lpf", "cutoff", 0.0)
        .or_else(|| graph.param_at_beat("lead", "cutoff", 0.0))
        .expect("cutoff should be defined");
    assert!(
        (cutoff - 1549.2).abs() < 2.0,
        "Expected cutoff ~1549.2 Hz at knob 0.5, got {cutoff}"
    );

    // Unitless mix target at initial knob value 0.5:
    // linear scaling: 0.15 + (0.55 - 0.15) * 0.5 = 0.35
    let mix = graph
        .param_at_beat("space.reverb", "mix", 0.0)
        .or_else(|| graph.param_at_beat("space", "mix", 0.0))
        .expect("mix should be defined");
    assert!(
        (mix - 0.35).abs() < 0.01,
        "Expected mix ~0.35 at knob 0.5, got {mix}"
    );
}

#[test]
fn test_evaluate_macro_initial_value_one() {
    let script = r"
lead = Saw().lpf(400hz)
space = Bus().reverb(room: 0.9)
macro energy = 1.0 {
    lead.lpf.cutoff: 400hz..6khz,
    space.reverb.mix: 0.15..0.55,
}
";
    let res = compile(script);
    let non_warning: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity != SEVERITY_WARNING)
        .collect();
    assert!(non_warning.is_empty(), "Diagnostics: {non_warning:?}");

    let graph = res.graph.expect("Expected compiled graph");

    // Frequency at knob value 1.0: 6000 Hz
    let cutoff = graph
        .param_at_beat("lead.lpf", "cutoff", 0.0)
        .or_else(|| graph.param_at_beat("lead", "cutoff", 0.0))
        .expect("cutoff should be defined");
    assert!(
        (cutoff - 6000.0).abs() < 1e-3,
        "Expected cutoff 6000.0 Hz at knob 1.0, got {cutoff}"
    );

    // Mix at knob value 1.0: 0.55
    let mix = graph
        .param_at_beat("space.reverb", "mix", 0.0)
        .or_else(|| graph.param_at_beat("space", "mix", 0.0))
        .expect("mix should be defined");
    assert!(
        (mix - 0.55).abs() < 1e-3,
        "Expected mix 0.55 at knob 1.0, got {mix}"
    );
}

#[test]
fn test_evaluate_macro_song_automation_lane() {
    let script = r"
bpm: 120
lead = Saw().lpf(400hz)
space = Bus().reverb(room: 0.9)
macro energy = 0.5 {
    lead.lpf.cutoff: 400hz..6khz,
    space.reverb.mix: 0.15..0.55,
}
#intro 32bars {
    lead [1]
}
song {
    #intro
    energy 1: 0.2 25: 1.0 #smooth
}
";
    let res = compile(script);
    let non_warning: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity != SEVERITY_WARNING)
        .collect();
    assert!(non_warning.is_empty(), "Diagnostics: {non_warning:?}");

    let graph = res.graph.expect("Expected compiled graph");

    // 1. At bar 1 (beat 0.0), energy = 0.2:
    // Frequency: 400 * (6000 / 400)^0.2 = 400 * 15^0.2 ≈ 687.51 Hz
    let cutoff_0 = graph
        .param_at_beat("lead.lpf", "cutoff", 0.0)
        .or_else(|| graph.param_at_beat("lead", "cutoff", 0.0))
        .expect("cutoff at beat 0");
    assert!(
        (cutoff_0 - 687.51).abs() < 2.0,
        "Expected cutoff ~687.51 Hz at bar 1 (beat 0), got {cutoff_0}"
    );

    // Unitless mix: 0.15 + (0.55 - 0.15) * 0.2 = 0.23
    let mix_0 = graph
        .param_at_beat("space.reverb", "mix", 0.0)
        .or_else(|| graph.param_at_beat("space", "mix", 0.0))
        .expect("mix at beat 0");
    assert!(
        (mix_0 - 0.23).abs() < 0.01,
        "Expected mix ~0.23 at bar 1 (beat 0), got {mix_0}"
    );

    // 2. At bar 25 (beat 96.0), energy = 1.0:
    let cutoff_96 = graph
        .param_at_beat("lead.lpf", "cutoff", 96.0)
        .or_else(|| graph.param_at_beat("lead", "cutoff", 96.0))
        .expect("cutoff at beat 96");
    assert!(
        (cutoff_96 - 6000.0).abs() < 1e-3,
        "Expected cutoff 6000 Hz at bar 25 (beat 96), got {cutoff_96}"
    );

    let mix_96 = graph
        .param_at_beat("space.reverb", "mix", 96.0)
        .or_else(|| graph.param_at_beat("space", "mix", 96.0))
        .expect("mix at beat 96");
    assert!(
        (mix_96 - 0.55).abs() < 1e-3,
        "Expected mix 0.55 at bar 25 (beat 96), got {mix_96}"
    );

    // 3. At midpoint beat 48.0 (bar 13, t = 0.5):
    // Smooth easing at t = 0.5 gives progress u(0.5) = 0.5.
    // energy = 0.2 + (1.0 - 0.2) * 0.5 = 0.6.
    // Cutoff: 400 * 15^0.6 ≈ 2031.02 Hz
    let cutoff_48 = graph
        .param_at_beat("lead.lpf", "cutoff", 48.0)
        .or_else(|| graph.param_at_beat("lead", "cutoff", 48.0))
        .expect("cutoff at beat 48");
    assert!(
        (cutoff_48 - 2031.02).abs() < 2.0,
        "Expected cutoff ~2031.02 Hz at midpoint beat 48, got {cutoff_48}"
    );

    // Mix: 0.15 + (0.55 - 0.15) * 0.6 = 0.39
    let mix_48 = graph
        .param_at_beat("space.reverb", "mix", 48.0)
        .or_else(|| graph.param_at_beat("space", "mix", 48.0))
        .expect("mix at beat 48");
    assert!(
        (mix_48 - 0.39).abs() < 0.01,
        "Expected mix ~0.39 at midpoint beat 48, got {mix_48}"
    );
}

#[test]
fn test_decibel_macro_target_scaling() {
    let script = r"
lead = Saw()
macro drive = 0.5 {
    lead.gain: -12db..0db,
}
";
    let res = compile(script);
    let non_warning: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity != SEVERITY_WARNING)
        .collect();
    assert!(non_warning.is_empty(), "Diagnostics: {non_warning:?}");

    let graph = res.graph.expect("Expected compiled graph");

    // Decibel target at knob 0.5:
    // linear-in-dB scaling: -12 + (0 - (-12)) * 0.5 = -6 dB (~0.501187 linear amplitude)
    let gain = graph
        .param_at_beat("lead", "gain", 0.0)
        .expect("lead gain should be defined");
    let gain_db = 20.0 * gain.log10();
    assert!(
        (gain_db - (-6.0)).abs() < 1e-3,
        "Expected gain -6.0 dB (~0.5012 linear) at knob 0.5, got {gain} ({gain_db} dB)"
    );
}

#[test]
fn test_evaluate_macro_initial_value_zero_and_negative_db_range() {
    let script = r"
lead = Saw().lpf(400hz)
space = Bus().reverb(room: 0.9)
macro energy = 0.0 {
    lead.lpf.cutoff: 400hz..6khz,
    space.reverb.mix: 0.15..0.55,
}
macro sub_trim = 0.5 {
    lead.gain: -24db..-6db,
}
";
    let res = compile(script);
    let non_warning: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity != SEVERITY_WARNING)
        .collect();
    assert!(non_warning.is_empty(), "Diagnostics: {non_warning:?}");

    let graph = res.graph.expect("Expected compiled graph");

    // At knob 0.0: cutoff is exactly min (400 Hz)
    let cutoff = graph
        .param_at_beat("lead.lpf", "cutoff", 0.0)
        .or_else(|| graph.param_at_beat("lead", "cutoff", 0.0))
        .expect("cutoff should be defined");
    assert!(
        (cutoff - 400.0).abs() < 1e-3,
        "Expected cutoff 400.0 Hz at knob 0.0, got {cutoff}"
    );

    // At knob 0.5: -24db..-6db is -24 + 18 * 0.5 = -15.0 dB (~0.177828 linear amplitude)
    let gain = graph
        .param_at_beat("lead", "gain", 0.0)
        .expect("lead gain should be defined");
    let gain_db = 20.0 * gain.log10();
    assert!(
        (gain_db - (-15.0)).abs() < 1e-3,
        "Expected gain -15.0 dB (~0.1778 linear) at knob 0.5, got {gain} ({gain_db} dB)"
    );
}
