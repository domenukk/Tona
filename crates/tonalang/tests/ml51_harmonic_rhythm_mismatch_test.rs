//! Integration tests for `M15.3` (`ML.51`):
//! `HarmonicRhythmMismatch` in both compiler diagnostics (`DiagnosticCode::HarmonicRhythmMismatch`)
//! and `tona-render --listen` (`FindingKind::HarmonicRhythmMismatch`), verifying:
//! 1. The pre-fix `midnight_signal_pre_fix_mismatch.tona` fixture reports `HarmonicRhythmMismatch`
//!    for `sub_bass`, `mid_bass`, and `pluck_arp` vs `warm_pad`.
//! 2. Parts reading `harmony` (`pad harmony`, `bass.follow(harmony, ...)`, `arp.arp(harmony, ...)`)
//!    are exempt and emit 0 `HarmonicRhythmMismatch` warnings.
//! 3. All 42 musically consistent `examples/*.tona` emit 0 false-positive `HarmonicRhythmMismatch`
//!    warnings.

use std::{fs, path::PathBuf};

use tonalang::{
    analysis::listening::{
        ListeningInputs,
        findings::{FindingKind, Severity},
        meter::silent_track,
        notes::extract_parts,
        report::build_listening_report,
    },
    compile,
    stem_export::BEATS_PER_BAR,
    types::{DiagnosticCode, constants::SEVERITY_WARNING},
};

#[test]
fn test_ml51_midnight_signal_pre_fix_fixture_reports_harmonic_rhythm_mismatch() {
    let fixture = include_str!("fixtures/midnight_signal_pre_fix_mismatch.tona");
    let compiled = compile(fixture);

    let mismatch_diags: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| {
            d.code == Some(DiagnosticCode::HarmonicRhythmMismatch) && d.severity == SEVERITY_WARNING
        })
        .collect();
    assert!(
        mismatch_diags.len() >= 3,
        "Expected HarmonicRhythmMismatch compiler warnings for sub_bass, mid_bass, and pluck_arp vs warm_pad, got: {:?}",
        compiled.diagnostics
    );
    for expected_part in ["sub_bass", "mid_bass", "pluck_arp"] {
        assert!(
            mismatch_diags
                .iter()
                .any(|d| d.message.contains(expected_part) && d.message.contains("warm_pad")),
            "Expected compiler warning naming '{expected_part}' and 'warm_pad', got: {mismatch_diags:?}"
        );
    }

    let graph = compiled.graph.expect("fixture compiles to graph");
    let parts = extract_parts(&graph);
    let total_bars = (graph.loop_length_beats / BEATS_PER_BAR).round() as usize;
    let mix = silent_track(0, total_bars.max(1));
    let rests = vec![None; parts.len()];
    let report = build_listening_report(&ListeningInputs {
        graph: &graph,
        parts: &parts,
        mix: &mix,
        rests: &rests,
        solos: &[],
    });

    let listen_mismatches: Vec<_> = report
        .findings
        .iter()
        .filter(|f| {
            f.kind == FindingKind::HarmonicRhythmMismatch && f.severity == Severity::Warning
        })
        .collect();
    assert!(
        listen_mismatches.len() >= 3,
        "Expected >= 3 HarmonicRhythmMismatch findings in ListeningReport, got: {listen_mismatches:?}"
    );
    for expected_part in ["sub_bass", "mid_bass", "pluck_arp"] {
        assert!(
            listen_mismatches.iter().any(|f| {
                f.parts.iter().any(|p| p == expected_part)
                    && f.parts.iter().any(|p| p == "warm_pad")
            }),
            "Expected ListeningReport finding for '{expected_part}' vs 'warm_pad', got: {listen_mismatches:?}"
        );
    }
}

#[test]
fn test_ml51_harmony_ssot_consumers_emit_zero_mismatches() {
    let fixed_script = r#"
bpm: 124
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]

sub_bass  = Sine(cutoff: 155hz)
mid_bass  = Saw(cutoff: 1350hz)
warm_pad  = Pad(cutoff: 3800hz)
pluck_arp = Pluck(cutoff: 5400hz)

#chorus 4bars {
    warm_pad  harmony
    sub_bass.follow(harmony, [_ 1 1 _  _ 1 1 _  _ 1 1 _  _ 1 1 _])
    mid_bass.follow(harmony, [1 5 3 1  1 5 3 1  1 5 3 1  1 5 3 1])
    pluck_arp.arp(harmony, 1/16, mode: #up, octaves: 2)
}
"#;
    let compiled = compile(fixed_script);
    let mismatch_diags: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(DiagnosticCode::HarmonicRhythmMismatch))
        .collect();
    assert!(
        mismatch_diags.is_empty(),
        "Expected 0 HarmonicRhythmMismatch warnings when parts read `harmony`, got: {mismatch_diags:?}"
    );
}

#[test]
fn test_ml51_all_42_consistent_examples_emit_zero_harmonic_rhythm_mismatches() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let examples_dir = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("examples");

    let mut entries: Vec<PathBuf> = fs::read_dir(&examples_dir)
        .expect("read examples dir")
        .map(|e| e.expect("read examples dir entry").path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("tona"))
        .collect();
    entries.sort();

    let mut checked_count = 0usize;
    for path in entries {
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .expect("example .tona path must have UTF-8 file name");
        let source = fs::read_to_string(&path).expect("read example .tona");
        let compiled = compile(&source);
        let mismatch_diags: Vec<_> = compiled
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(DiagnosticCode::HarmonicRhythmMismatch))
            .collect();
        assert!(
            mismatch_diags.is_empty(),
            "Example {file_name} emitted unexpected HarmonicRhythmMismatch compiler warnings: {mismatch_diags:?}"
        );

        if let Some(graph) = compiled.graph {
            let parts = extract_parts(&graph);
            let total_bars = (graph.loop_length_beats / BEATS_PER_BAR).round() as usize;
            let mix = silent_track(0, total_bars.max(1));
            let rests = vec![None; parts.len()];
            let report = build_listening_report(&ListeningInputs {
                graph: &graph,
                parts: &parts,
                mix: &mix,
                rests: &rests,
                solos: &[],
            });
            let listen_mismatches: Vec<_> = report
                .findings
                .iter()
                .filter(|f| f.kind == FindingKind::HarmonicRhythmMismatch)
                .collect();
            assert!(
                listen_mismatches.is_empty(),
                "Example {file_name} emitted unexpected HarmonicRhythmMismatch listening findings: {listen_mismatches:?}"
            );
        }
        checked_count += 1;
    }
    assert!(
        checked_count >= 42,
        "Expected at least 42 consistent examples, checked {checked_count}"
    );
}
