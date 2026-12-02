//! ML.5: Strict Compile Diagnostics verification test suite (SPEC §20).
//!
//! Verifies that unknown methods, constructors, parameters, scale names,
//! and section inheritance tags emit strict compile errors (`SEVERITY_ERROR`)
//! with line:column spans and closest-match suggestions.
//! Also verifies deprecation warnings for tempo:, key:, arrangement { },
//! perform { }, and legacy '.' rests.

use tonalang::{DiagnosticCode, compile};

#[test]
fn test_unknown_method_emits_error_with_span_and_suggestion() {
    let script = r"
bpm: 120
kick = Drum(#kick)
kick.totally_fake()
";
    let res = compile(script);
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity.as_str() == "error"),
        "Compile should fail with error diagnostics: {:?}",
        res.diagnostics
    );
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("totally_fake"))
        .expect("Diagnostic for totally_fake should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert!(diag.line > 0, "Line should be > 0: {}", diag.line);
    assert!(diag.column > 0, "Column should be > 0: {}", diag.column);
    assert!(
        diag.suggestion.is_some(),
        "Suggestion should be provided for unknown method"
    );
    assert!(
        diag.help.is_some(),
        "Help text should be provided for unknown method"
    );
    assert!(
        diag.message.contains("did you mean"),
        "Message should include 'did you mean': {}",
        diag.message
    );
}

#[test]
fn test_unknown_constructor_emits_error() {
    let script = r"
bpm: 120
foo = NotAModule()
";
    let res = compile(script);
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity.as_str() == "error"),
        "Compile should fail with error diagnostics: {:?}",
        res.diagnostics
    );
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("NotAModule"))
        .expect("Diagnostic for NotAModule should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert!(
        diag.suggestion.is_some(),
        "Suggestion should be populated for unknown module"
    );
    assert!(
        diag.help.is_some(),
        "Help should be populated for unknown module"
    );
}

#[test]
fn test_unknown_parameter_emits_error() {
    let script = r"
bpm: 120
s = Saw(bogus_param: 1)
";
    let res = compile(script);
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity.as_str() == "error"),
        "Compile should fail with error diagnostics: {:?}",
        res.diagnostics
    );
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("bogus_param"))
        .expect("Diagnostic for bogus_param should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert!(
        diag.suggestion.is_some(),
        "Suggestion should be populated for unknown parameter"
    );
}

#[test]
fn test_tempo_deprecation_warning() {
    let script = r"
tempo: 140
kick = Drum(#kick)
";
    let res = compile(script);
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("'tempo:' is removed"))
        .expect("Diagnostic for tempo: RemovedSpelling should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert_eq!(diag.code, Some(DiagnosticCode::RemovedSpelling));
    assert!(
        diag.help.as_ref().unwrap().contains("use 'bpm:'"),
        "Help must mention 'use bpm:'"
    );
    assert_eq!(
        diag.suggestion.as_deref(),
        Some("bpm:"),
        "Suggestion should be 'bpm:'"
    );
    assert!(
        res.graph.is_none(),
        "RemovedSpelling error must withhold compiled graph"
    );

    let clean = compile(
        r#"bpm: 140
kick = Drum(#kick)
#a 1bar { kick [x _ _ _] }
"#,
    );
    let graph = clean.graph.expect("Canonical bpm: script should compile");
    assert_eq!(graph.bpm, 140.0, "Canonical bpm: setting should set BPM");
}

#[test]
fn test_key_deprecation_warning() {
    let script = r"
bpm: 120
key: #minor
";
    let res = compile(script);
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("'key:' is removed"))
        .expect("Diagnostic for key: RemovedSpelling should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert_eq!(diag.code, Some(DiagnosticCode::RemovedSpelling));
    assert!(
        diag.help
            .as_ref()
            .unwrap()
            .contains("use 'root:' and 'scale:'"),
        "Help must mention 'use root: and scale:'"
    );
}

#[test]
fn test_unknown_scale_emits_error() {
    let script = r"
bpm: 120
scale: #nope
";
    let res = compile(script);
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity.as_str() == "error"),
        "Compile should fail with error diagnostics: {:?}",
        res.diagnostics
    );
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("nope"))
        .expect("Diagnostic for unknown scale should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert!(
        diag.suggestion.is_some(),
        "Suggestion should be populated for unknown scale"
    );
    assert!(
        diag.help.is_some(),
        "Help should be populated for unknown scale"
    );
}

#[test]
fn test_unknown_section_tag_inheritance_emits_error() {
    let script = r"
bpm: 120
#a 4bars < #missing {}
";
    let res = compile(script);
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity.as_str() == "error"),
        "Compile should fail with error diagnostics: {:?}",
        res.diagnostics
    );
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("missing"))
        .expect("Diagnostic for unknown section tag should exist");
    assert_eq!(diag.severity.as_str(), "error");
}

#[test]
fn test_arrangement_deprecation_warning() {
    let script = r"
bpm: 120
kick = Drum(#kick)
#intro 1bar { kick [x _ _ _] }
arrangement {
  #intro
}
";
    let res = compile(script);
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("'arrangement { }' is removed"))
        .expect("Diagnostic for arrangement RemovedSpelling should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert_eq!(diag.code, Some(DiagnosticCode::RemovedSpelling));
    assert!(
        diag.help.as_ref().unwrap().contains("use 'song { }'"),
        "Help must mention 'use song {{ }}'"
    );
}

#[test]
fn test_perform_deprecation_warning() {
    let script = r"
bpm: 120
kick = Drum(#kick)
#live_jam 1bar { kick [x _ _ _] }
perform {
  #live_jam then stop
}
";
    let res = compile(script);
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("'perform { }' is removed"))
        .expect("Diagnostic for perform RemovedSpelling should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert_eq!(diag.code, Some(DiagnosticCode::RemovedSpelling));
    assert!(
        diag.help.as_ref().unwrap().contains("use 'live { }'"),
        "Help must mention 'use live {{ }}'"
    );
}

#[test]
fn test_legacy_dot_rest_deprecation_warning() {
    let script = r#"
bpm: 120
bass = Saw()
bass [C3 . Eb3 _]
"#;
    let res = compile(script);
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.message.contains("'.' rest is removed"))
        .expect("Diagnostic for legacy dot rest should exist");
    assert_eq!(diag.severity.as_str(), "error");
    assert_eq!(diag.code, Some(DiagnosticCode::RemovedSpelling));
    assert!(
        diag.help.as_deref().is_some_and(|h| h.contains("use '_'")),
        "Help must mention \"use '_'\", got: {:?}",
        diag.help
    );
    assert_eq!(diag.suggestion.as_deref(), Some("_"));
}

#[test]
fn test_clean_valid_script_produces_zero_diagnostics() {
    let script = r"
bpm: 128
root: C3
scale: #minor
bass = Saw(cutoff: 500hz)
#verse 4bars {
  bass [C3 _ Eb3 _]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Valid script must have zero diagnostics: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some(), "Valid script must compile a graph");
}

#[test]
fn test_chiptune_with_wave_produces_zero_diagnostics() {
    let script = r"
bpm: 130
root: C1
s = Chiptune(wave: #pulse)
#test 2bars { s [C4 E4 G4 B4] }
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Chiptune script should produce zero diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph should compile successfully");
    assert!(
        graph.nodes.contains_key("s"),
        "Graph nodes must contain node for 's': {:?}",
        graph.nodes
    );
    let node = &graph.nodes["s"];
    assert_eq!(node.module_type, "PolySynth");
    assert!(
        node.params.get("waveform") == Some(&serde_json::json!("#pulse"))
            || node.params.get("waveform") == Some(&serde_json::json!("pulse")),
        "Chiptune node should have waveform: #pulse configured: {:?}",
        node.params
    );
}

#[test]
fn test_legacy_declaration_and_constructor_deprecation_warnings() {
    let script = r#"
bpm: 120
let a = Saw()
d = DrumMachine(decay: 80ms)
smp = Sampler("breaks/amen.wav")
osc = Oscillator(freq: 220hz)
cv = CvGate(channel: 1)
#s 1bar {
    a [C3 _ _ _]
    d [x _ _ _]
    smp [0 _ _ _]
    osc [A3 _ _ _]
    cv [C2 _ _ _]
}
"#;
    let res = compile(script);
    for expected in [
        "'let' declaration prefix is removed",
        "'DrumMachine' is removed",
        "'Sampler' is removed",
        "'Oscillator' is removed",
        "'CvGate' is removed",
    ] {
        assert!(
            res.diagnostics.iter().any(|d| {
                d.severity.as_str() == "error"
                    && d.code == Some(DiagnosticCode::RemovedSpelling)
                    && d.message.contains(expected)
            }),
            "Expected RemovedSpelling error containing '{expected}', got: {:?}",
            res.diagnostics
        );
    }
}
