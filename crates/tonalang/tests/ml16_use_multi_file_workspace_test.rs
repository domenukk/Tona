//! ML.16: `use "path.tona"` multi-file workspace composition (`SPEC.md` §17).
//!
//! Tests multi-file workspace imports, per-section block merging, duplicate section length
//! diagnostics, and duplicate track binding diagnostics across workspace files.

use std::collections::BTreeMap;

use tonalang::{
    CompileResult,
    types::{
        DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::TonaWorkspace,
};

#[test]
fn test_workspace_merges_per_section_blocks_across_use_files() {
    let master_src = r#"
bpm: 128
root: C3
scale: #minor

use "tracks/bass.tona"
use "tracks/drums.tona"

#drop 8bars {
}
"#;

    // SPEC §17.1: lane files hold length-less `#section { }` parts; `main.tona` declares the length.
    let bass_src = r"
bass = Synth(#saw)

#drop {
    bass [C1 C1 C2 C1]
}
";

    let drums_src = r"
drums = Drum()

#drop {
    drums [x _ x _]
}
";

    let mut track_files = BTreeMap::new();
    track_files.insert(String::from("tracks/bass.tona"), String::from(bass_src));
    track_files.insert(String::from("tracks/drums.tona"), String::from(drums_src));

    let ws = TonaWorkspace::from_bare_sources(String::from(master_src), track_files);
    let res: CompileResult = ws.compile_full_workspace();

    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity.as_str() == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Compilation errors: {errors:?}");

    let graph = res.graph.expect("Graph should compile successfully");

    // Both tracks must exist in the compiled graph
    assert!(
        graph.nodes.iter().any(|(k, _)| k.contains("bass")),
        "bass track should exist in graph nodes: {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        graph.nodes.iter().any(|(k, _)| k.contains("drums")),
        "drums track should exist in graph nodes: {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );

    // Events in #drop should have been merged from both files
    let has_bass_event = graph
        .events
        .iter()
        .any(|ev| ev.target_id.contains("bass") && ev.time_in_beats < 32.0);
    let has_drums_event = graph
        .events
        .iter()
        .any(|ev| ev.target_id.contains("drums") && ev.time_in_beats < 32.0);

    assert!(
        has_bass_event,
        "Expected events from bass in merged #drop section: {:?}",
        graph.events
    );
    assert!(
        has_drums_event,
        "Expected events from drums in merged #drop section: {:?}",
        graph.events
    );
}

#[test]
fn test_workspace_emits_duplicate_section_length_diagnostic() {
    let master_src = r#"
bpm: 120
root: C3
scale: #minor

use "tracks/bass.tona"
use "tracks/drums.tona"
"#;

    let bass_src = r"
bass = Synth(#saw)

#drop 8bars {
    bass [C1 C1 C2 C1]
}
";

    // Conflicting length: 16bars vs 8bars
    let drums_src = r"
drums = Drum()

#drop 16bars {
    drums [x _ x _]
}
";

    let mut track_files = BTreeMap::new();
    track_files.insert(String::from("tracks/bass.tona"), String::from(bass_src));
    track_files.insert(String::from("tracks/drums.tona"), String::from(drums_src));

    let ws = TonaWorkspace::from_bare_sources(String::from(master_src), track_files);
    let res = ws.compile_full_workspace();

    let dup_len_diag = res.diagnostics.iter().find(|d| {
        d.code == Some(DiagnosticCode::DuplicateSectionLength)
            && d.severity.as_str() == SEVERITY_ERROR
    });

    assert!(
        dup_len_diag.is_some(),
        "Expected DuplicateSectionLength diagnostic error for conflicting 8bars vs 16bars on #drop. Got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_workspace_emits_duplicate_track_binding_diagnostic() {
    let master_src = r#"
bpm: 120
root: C3
scale: #minor

use "tracks/bass_a.tona"
use "tracks/bass_b.tona"
"#;

    let bass_a_src = r"
bass = Synth(#saw)
";

    // Both files bind track name 'bass'
    let bass_b_src = r"
bass = Synth(#square)
";

    let mut track_files = BTreeMap::new();
    track_files.insert(String::from("tracks/bass_a.tona"), String::from(bass_a_src));
    track_files.insert(String::from("tracks/bass_b.tona"), String::from(bass_b_src));

    let ws = TonaWorkspace::from_bare_sources(String::from(master_src), track_files);
    let res = ws.compile_full_workspace();

    let dup_track_diag = res.diagnostics.iter().find(|d| {
        d.code == Some(DiagnosticCode::DuplicateTrackBinding)
            && d.severity.as_str() == SEVERITY_ERROR
    });

    assert!(
        dup_track_diag.is_some(),
        "Expected DuplicateTrackBinding diagnostic error for duplicate binding 'bass'. Got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_workspace_non_conflicting_section_lengths_merge_cleanly() {
    let master_src = r#"
bpm: 120
root: C3
scale: #minor

use "tracks/lead.tona"
use "tracks/pad.tona"
"#;

    // Explicit length on lead
    let lead_src = r"
lead = Synth(#saw)

#chorus 8bars {
    lead [C3 E3 G3 B3]
}
";

    // Omitted length on pad (joins #chorus without conflicting)
    let pad_src = r"
pad = PolySynth(#saw)

#chorus {
    pad [C3]
}
";

    let mut track_files = BTreeMap::new();
    track_files.insert(String::from("tracks/lead.tona"), String::from(lead_src));
    track_files.insert(String::from("tracks/pad.tona"), String::from(pad_src));

    let ws = TonaWorkspace::from_bare_sources(String::from(master_src), track_files);
    let res = ws.compile_full_workspace();

    let dup_len_diag = res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::DuplicateSectionLength));
    assert!(
        dup_len_diag.is_none(),
        "Should not emit DuplicateSectionLength when one file omits section length: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Graph should compile successfully");
    assert!(
        graph.events.iter().any(|ev| ev.target_id.contains("lead")),
        "lead events must be scheduled"
    );
    assert!(
        graph.events.iter().any(|ev| ev.target_id.contains("pad")),
        "pad events must be scheduled"
    );
}

#[test]
fn test_parser_use_syntax_and_legacy_import_deprecation() {
    // 1. Canonical `use "tracks/bass.tona"` emits zero deprecation warnings
    let canonical_tokens = tonalang::lexer::Lexer::new(r#"use "tracks/bass.tona""#)
        .tokenize()
        .expect("Tokenize canonical use");
    let mut canonical_parser = tonalang::parser::Parser::new(canonical_tokens);
    let _prog = canonical_parser.parse();
    let has_deprecation = canonical_parser
        .diagnostics
        .iter()
        .any(|d| d.message.to_string().contains("deprecated"));
    assert!(
        !has_deprecation,
        "Canonical use should not emit deprecation warnings"
    );

    // 2. Legacy `import "tracks/bass.tona"` emits deprecation warning
    let legacy_tokens = tonalang::lexer::Lexer::new(r#"import "tracks/bass.tona""#)
        .tokenize()
        .expect("Tokenize legacy import");
    let mut legacy_parser = tonalang::parser::Parser::new(legacy_tokens);
    let _legacy_prog = legacy_parser.parse();
    let import_dep = legacy_parser.diagnostics.iter().find(|d| {
        d.severity.as_str() == SEVERITY_WARNING && d.message.to_string().contains("deprecated")
    });
    assert!(
        import_dep.is_some(),
        "Legacy import must emit deprecation warning: {:?}",
        legacy_parser.diagnostics
    );
}
