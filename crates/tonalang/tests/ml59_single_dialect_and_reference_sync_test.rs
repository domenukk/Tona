//! Integration tests for `ML.59`:
//! - Single-dialect starter script parity between Rust (`DEFAULT_INITIAL_SCRIPT`) and
//!   Flutter (`AppConstants.defaultStarterScript`), canonical `format_script` idempotence,
//!   zero-diagnostic compilation, and `"PASSED (Studio Grade)"` audio rendering.
//! - All 13 built-in presets in `tonalang::presets::get_presets()` compile with zero
//!   diagnostics and are `format_script` idempotent.
//! - `GRAMMAR.md` and `SPEC.md` have zero `next-tona` fences, `lib.rs` / `presets.rs` /
//!   `presets/showcase.rs` obey the `< 1,199`-line cap with zero `allow(dead_code)`, and all
//!   four `docs/reference/*.md` files are fresh against `gen_reference_docs --check`.

use std::{fs, path::PathBuf, process::Command};

use tonalang::{
    AudioAnalyzer, DEFAULT_INITIAL_SCRIPT, compile, format_script, formatter::tona_fmt_fix,
    presets::get_presets, runtime::AudioRuntime,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("tonalang manifest must sit two levels below repo root")
        .to_path_buf()
}

fn extract_dart_default_starter_script(dart_src: &str) -> &str {
    const MARKER: &str = "static const String defaultStarterScript = '''\n";
    let start_idx = dart_src
        .find(MARKER)
        .expect("app_constants.dart must define defaultStarterScript")
        + MARKER.len();
    let tail = &dart_src[start_idx..];
    let end_idx = tail
        .find("''';")
        .expect("defaultStarterScript triple-quoted literal must close with ''';");
    &tail[..end_idx]
}

#[test]
fn test_ml59_starter_script_parity_canonical_format_and_studio_grade() {
    let root = repo_root();
    let dart_path = root.join("tona/lib/src/core/constants/app_constants.dart");
    let dart_src =
        fs::read_to_string(&dart_path).expect("must read tona app_constants.dart from disk");
    let dart_starter = extract_dart_default_starter_script(&dart_src);

    assert_eq!(
        dart_starter, DEFAULT_INITIAL_SCRIPT,
        "AppConstants.defaultStarterScript in app_constants.dart must match tonalang::DEFAULT_INITIAL_SCRIPT byte-for-byte"
    );

    let formatted = format_script(DEFAULT_INITIAL_SCRIPT);
    assert_eq!(
        formatted, DEFAULT_INITIAL_SCRIPT,
        "DEFAULT_INITIAL_SCRIPT must be canonically formatted (format_script idempotent)"
    );

    let compiled = compile(DEFAULT_INITIAL_SCRIPT);
    assert!(
        compiled.diagnostics.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must compile with 0 diagnostics, got: {:?}",
        compiled.diagnostics
    );

    let graph = compiled
        .graph
        .expect("DEFAULT_INITIAL_SCRIPT must produce a compiled graph");
    let bpm = graph.bpm;
    let analyzer = AudioAnalyzer::new(44_100.0);
    let lint_findings = analyzer.lint_graph(&graph);
    assert!(
        lint_findings.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must have 0 mix lint findings, got: {lint_findings:?}"
    );

    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(4.0);
    let report = analyzer.analyze(&left, &right, bpm);
    let unexpected_diags: Vec<&String> = report
        .diagnostics
        .iter()
        .filter(|d| {
            !d.starts_with("PASS:")
                && !d.starts_with("TONAL: dull")
                && !d.starts_with("TONAL: no_air")
        })
        .collect();
    assert!(
        report.verdict().starts_with("PASSED") && unexpected_diags.is_empty(),
        "DEFAULT_INITIAL_SCRIPT 4.0s render must pass all technical checks (only intentional VHS low-fi tonal slope permitted), verdict='{}', unexpected: {:?}, all: {:?}",
        report.verdict(),
        unexpected_diags,
        report.diagnostics
    );
    assert_eq!(report.clipping_samples_count, 0);
    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
}

#[test]
fn test_ml59_all_13_presets_compile_clean_and_format_idempotent() {
    assert!(
        !DEFAULT_INITIAL_SCRIPT.contains("resonance:"),
        "DEFAULT_INITIAL_SCRIPT must use canonical `res:` instead of `resonance:`"
    );
    let presets = get_presets();
    assert_eq!(presets.len(), 14, "Expected exactly 14 built-in presets");

    for preset in &presets {
        assert!(
            !preset.code.contains("resonance:"),
            "Preset '{}' ({}) must use canonical `res:` instead of `resonance:`",
            preset.id,
            preset.name
        );
        assert!(
            !preset.code.contains("(from:"),
            "Preset '{}' ({}) must use canonical arrow ramps (`a -> b over dur`) instead of `.param(from: ..., to: ..., dur: ...)`",
            preset.id,
            preset.name
        );
        let formatted = format_script(&preset.code);
        assert_eq!(
            formatted, preset.code,
            "Preset '{}' ({}) is not canonically formatted by format_script",
            preset.id, preset.name
        );

        let res = compile(&preset.code);
        assert!(
            res.diagnostics.is_empty(),
            "Preset '{}' ({}) emitted diagnostics: {:?}",
            preset.id,
            preset.name,
            res.diagnostics
        );
        assert!(
            res.graph.is_some(),
            "Preset '{}' ({}) failed to produce a compiled audio graph",
            preset.id,
            preset.name
        );
    }
}

#[test]
fn test_ml59_grammar_and_reference_docs_sync_and_line_caps() {
    let root = repo_root();

    for doc_rel in ["crates/tonalang/GRAMMAR.md", "crates/tonalang/SPEC.md"] {
        let content = fs::read_to_string(root.join(doc_rel))
            .unwrap_or_else(|e| panic!("Failed to read {doc_rel}: {e}"));
        let next_fence_count = content.matches("next-tona").count();
        assert_eq!(
            next_fence_count, 0,
            "{doc_rel} must contain 0 'next-tona' fences, found {next_fence_count}"
        );
    }

    for src_rel in [
        "crates/tonalang/src/lib.rs",
        "crates/tonalang/src/presets/mod.rs",
        "crates/tonalang/src/presets/showcase.rs",
    ] {
        let content = fs::read_to_string(root.join(src_rel))
            .unwrap_or_else(|e| panic!("Failed to read {src_rel}: {e}"));
        let line_count = content.lines().count();
        assert!(
            line_count < 1199,
            "{src_rel} must be strictly < 1,199 lines, found {line_count}"
        );
        let dead_code_allows = content.matches("allow(dead_code)").count();
        assert_eq!(
            dead_code_allows, 0,
            "{src_rel} must have 0 allow(dead_code) suppressions, found {dead_code_allows}"
        );
    }

    for ref_rel in [
        "docs/reference/modules.md",
        "docs/reference/diagnostics.md",
        "docs/reference/shader_builtins.md",
        "docs/reference/undocumented_names.md",
    ] {
        let path = root.join(ref_rel);
        let metadata =
            fs::metadata(&path).unwrap_or_else(|e| panic!("Missing reference doc {ref_rel}: {e}"));
        assert!(
            metadata.len() > 100,
            "Reference doc {ref_rel} must be non-empty"
        );
    }

    let status = Command::new("cargo")
        .args([
            "run",
            "-j",
            "2",
            "-p",
            "tonalang",
            "--features",
            "server,dev-tools",
            "--bin",
            "gen_reference_docs",
            "--",
            "--check",
        ])
        .current_dir(&root)
        .status()
        .expect("Failed to execute cargo run --bin gen_reference_docs -- --check");
    assert!(
        status.success(),
        "gen_reference_docs --check must exit 0 (docs/reference/*.md must be in sync)"
    );
}

#[test]
fn test_ml59_dead_legacy_evaluator_and_runtime_voice_text_code_eliminated() {
    let root = repo_root();

    let lint_hygiene_src = fs::read_to_string(root.join("scripts/lint_hygiene.py"))
        .expect("must read scripts/lint_hygiene.py");
    assert!(
        !lint_hygiene_src.contains("_newest_mtime"),
        "scripts/lint_hygiene.py must not contain _newest_mtime cargo dependency bypass"
    );

    let checked_files = [
        "crates/tonalang/src/evaluator/expressions/voice_and_resample/mod.rs",
        "crates/tonalang/src/evaluator/harmony_and_lyrics/mod.rs",
        "crates/tonalang/src/evaluator/harmony_and_lyrics/lyrics.rs",
        "crates/tonalang/src/evaluator/harmony_and_lyrics/phrase_render.rs",
        "crates/tonalang/src/evaluator/statements/mod.rs",
        "crates/tonalang/src/evaluator/methods/sequencing/mod.rs",
        "crates/tonalang/src/evaluator/methods/sequencing/rhythm_and_division.rs",
        "crates/tonalang/src/evaluator/methods/sequencing/melodic_and_step.rs",
        "crates/tonalang/src/runtime/mod.rs",
        "crates/tonalang/src/runtime/events/mod.rs",
        "crates/tonalang/src/runtime/voice_and_pitch_lock.rs",
    ];
    let forbidden_symbols = [
        "eval_voice_text_method",
        "set_voice_text",
        "set_voice_text_async",
        "poll_pending_voice_renders",
        "pending_voice_tx",
    ];

    for rel_path in checked_files {
        let src = fs::read_to_string(root.join(rel_path))
            .unwrap_or_else(|e| panic!("Failed to read {rel_path}: {e}"));
        for sym in forbidden_symbols {
            assert!(
                !src.contains(sym),
                "{rel_path} must not contain removed legacy symbol `{sym}`"
            );
        }
    }

    let vel_pair_files = [
        "crates/tonalang/src/evaluator/methods/sequencing/step_scheduler/mod.rs",
        "crates/tonalang/src/evaluator/methods/sequencing/step_scheduler/chord_and_leaf.rs",
        "crates/tonalang/src/evaluator/methods/sequencing/melodic_and_step.rs",
        "crates/tonalang/src/evaluator/theory_melody/melody_scheduler/mod.rs",
        "crates/tonalang/src/evaluator/theory_melody/melody_scheduler/sub_items.rs",
    ];
    for rel_path in vel_pair_files {
        let src = fs::read_to_string(root.join(rel_path))
            .unwrap_or_else(|e| panic!("Failed to read {rel_path}: {e}"));
        for sym in ["is_note_velocity_pair", "is_note_vel_pair"] {
            assert!(
                !src.contains(sym),
                "{rel_path} must not contain legacy velocity tuple discriminator `{sym}`"
            );
        }
    }

    for preset_rel in [
        "crates/tonalang/src/presets/mod.rs",
        "crates/tonalang/src/presets/showcase.rs",
    ] {
        let src = fs::read_to_string(root.join(preset_rel))
            .unwrap_or_else(|e| panic!("Failed to read {preset_rel}: {e}"));
        assert!(
            !src.contains("[["),
            "{preset_rel} must not contain nested `[[Note vel] ...]` velocity pairs"
        );
    }

    let fixed = tona_fmt_fix("lead.melody([[Eb2 0.76] [Gb2 0.72]])\n");
    assert!(
        fixed.contains("Eb2@0.76") && fixed.contains("Gb2@0.72"),
        "tona_fmt_fix must rewrite space-separated [Note vel] pairs to Note@vel, got: {fixed}"
    );
}
