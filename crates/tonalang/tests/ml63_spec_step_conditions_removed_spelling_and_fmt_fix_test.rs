//! Integration and Gate R verification tests for `ML.63` and `ML.65`:
//! - Canonical `?cond` step modifiers (`x?fill`, `x?1st`, `x?not_1st`, `x?odd`, `x?even`, `x?2of4` — `SPEC.md` §5.2)
//! - `DiagnosticCode::RemovedSpelling` enum variant, evaluator wiring, and `docs/reference/diagnostics.md` parity
//! - `SPEC.md` internal consistency (§9 `.eq`, §14.3 `.record()`, §15.1 track features)
//! - 21-scale `PitchLock` table (`0..=20`) in `Evaluator::parse_pitch_lock_scale_index`
//! - `tona-fmt --fix` complete Appendix B rewrites
//! - `ML.65` `< 1,100`-line modularization and zero `#[path = "..."]` in `declarations_and_pipes` and `parser`

use std::path::Path;

use tonalang::{
    compile,
    evaluator::Evaluator,
    formatter::{fix::apply_legacy_fixes, tona_fmt},
    types::DiagnosticCode,
};

#[test]
fn test_canonical_question_step_conditions_in_drum_and_melodic_patterns() {
    // 4-bar section where each bar has 4 quarter-note steps (step: 1/4, 4 steps = 1 bar = 4 beats).
    // Over 4 bars (4 repetitions: rep 0, 1, 2, 3):
    // - step 0 (`?1st`): fires only on rep 0 -> beat 0.0 (1 hit)
    // - step 1 (`?odd`): fires on rep 0 and rep 2 -> beats 1.0, 9.0 (2 hits)
    // - step 2 (`?2of4`): fires only on rep 1 (2nd of 4) -> beat 6.0 (1 hit)
    // - step 3 (`?fill`): fires on rep 3 (4th/last of 4) -> beat 15.0 (1 hit)
    let drum_src = r"
bpm: 120
kick = Drum(#kick)
snare = Drum(#snare)

#main 4bars {
    kick [x?1st x?odd x?2of4 x?fill]/4
    snare [x?not_1st _ x?even _]/4
}
";
    let drum_res = compile(drum_src);
    assert!(
        drum_res.diagnostics.is_empty(),
        "Expected zero diagnostics for canonical ?cond drum pattern, got: {:?}",
        drum_res.diagnostics
    );
    let drum_graph = drum_res.graph.expect("Expected compiled graph");

    let mut kick_beats: Vec<f64> = drum_graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == "note_on")
        .map(|e| (e.time_in_beats * 100.0).round() / 100.0)
        .collect();
    kick_beats.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(
        kick_beats,
        vec![0.0, 1.0, 6.0, 9.0, 15.0],
        "kick [x?1st x?odd x?2of4 x?fill]/4 must fire at exact beats [0.0, 1.0, 6.0, 9.0, 15.0]"
    );

    // snare:
    // - step 0 (`?not_1st`): fires on reps 1, 2, 3 -> beats 4.0, 8.0, 12.0
    // - step 2 (`?even`): fires on reps 1, 3 -> beats 6.0, 14.0
    let mut snare_beats: Vec<f64> = drum_graph
        .events
        .iter()
        .filter(|e| e.target_id == "snare" && e.event_type == "note_on")
        .map(|e| (e.time_in_beats * 100.0).round() / 100.0)
        .collect();
    snare_beats.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(
        snare_beats,
        vec![4.0, 6.0, 8.0, 12.0, 14.0],
        "snare [x?not_1st _ x?even _]/4 must fire at exact beats [4.0, 6.0, 8.0, 12.0, 14.0]"
    );

    // Melodic pattern with canonical `?cond` modifiers across 4 bars:
    let mel_src = r"
bpm: 120
root: C4
scale: #minor
lead = Saw()

#main 4bars {
    lead [C4?1st Eb4?odd G4?2of4 C5?fill]/4
}
";
    let mel_res = compile(mel_src);
    assert!(
        mel_res.diagnostics.is_empty(),
        "Expected zero diagnostics for canonical ?cond melodic pattern, got: {:?}",
        mel_res.diagnostics
    );
    let mel_graph = mel_res.graph.expect("Expected compiled melodic graph");
    let mut lead_events: Vec<(f64, i64)> = mel_graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .map(|e| {
            let beat = (e.time_in_beats * 100.0).round() / 100.0;
            let midi = e
                .params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .round() as i64;
            (beat, midi)
        })
        .collect();
    lead_events.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    assert_eq!(
        lead_events,
        vec![(0.0, 60), (1.0, 63), (6.0, 67), (9.0, 63), (15.0, 72)],
        "lead [C4?1st Eb4?odd G4?2of4 C5?fill] must schedule exact (beat, midi) events"
    );

    // Formatter preservation of `?cond` and normalization of legacy `:cond` -> `?cond`:
    let formatted = tona_fmt("kick [x?1st x?not_1st x?odd x?even x?2of4 x?fill]\n");
    assert!(
        formatted.contains("x?1st")
            && formatted.contains("x?not_1st")
            && formatted.contains("x?odd")
            && formatted.contains("x?even")
            && formatted.contains("x?2of4")
            && formatted.contains("x?fill"),
        "tona-fmt must preserve canonical ?cond modifiers, got: {formatted}"
    );
}

#[test]
fn test_removed_spelling_diagnostic_code_and_reference_docs_parity() {
    assert!(
        DiagnosticCode::ALL.contains(&DiagnosticCode::RemovedSpelling),
        "DiagnosticCode::ALL must include DiagnosticCode::RemovedSpelling"
    );
    assert_eq!(DiagnosticCode::RemovedSpelling.as_str(), "RemovedSpelling");
    assert_eq!(DiagnosticCode::RemovedSpelling.metadata().severity, "error");

    for (snippet, desc) in [
        ("singer = Voice(model: #tts)\n", "Voice(model: #tts)"),
        (
            "singer = Voice(model: #neural_tts)\n",
            "Voice(model: #neural_tts)",
        ),
        (
            "singer = Voice(model: #ferrislm)\n",
            "Voice(model: #ferrislm)",
        ),
        (
            r#"bass = Saw().lpf(400hz)
bass.lpf.cutoff = 400hz -> 2400hz in 4bars
"#,
            "ramp keyword 'in'",
        ),
        (
            r#"bass = Saw().lpf(400hz)
bass.lpf.cutoff = 400hz -> 2400hz over 2bars curve: #exp
"#,
            "ramp keyword 'curve:'",
        ),
    ] {
        let res = compile(snippet);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.code == Some(DiagnosticCode::RemovedSpelling)),
            "Expected DiagnosticCode::RemovedSpelling for {desc}, got: {:?}",
            res.diagnostics
        );
    }

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let diag_doc = std::fs::read_to_string(repo_root.join("docs/reference/diagnostics.md"))
        .expect("read docs/reference/diagnostics.md");
    assert!(
        diag_doc.contains("### `RemovedSpelling`"),
        "docs/reference/diagnostics.md must document `RemovedSpelling`"
    );
}

#[test]
fn test_pitch_lock_21_scale_table_and_spec_internal_consistency() {
    let expected_scales: &[(&str, u8)] = &[
        ("chromatic", 0),
        ("major", 1),
        ("minor", 2),
        ("dorian", 3),
        ("phrygian", 4),
        ("lydian", 5),
        ("mixolydian", 6),
        ("locrian", 7),
        ("harmonic_minor", 8),
        ("melodic_minor", 9),
        ("pent_major", 10),
        ("pent_minor", 11),
        ("blues", 12),
        ("phrygian_dominant", 13),
        ("hungarian_minor", 14),
        ("whole_tone", 15),
        ("arabic", 16),
        ("japanese_inzen", 17),
        ("hirajoshi", 18),
        ("slendro", 19),
        ("pelog", 20),
    ];
    for &(scale_name, expected_idx) in expected_scales {
        assert_eq!(
            Evaluator::parse_pitch_lock_scale_index(scale_name),
            Some(expected_idx),
            "Scale '{scale_name}' must map to PitchLock index {expected_idx}"
        );
        let tagged = format!("#{scale_name}");
        assert_eq!(
            Evaluator::parse_pitch_lock_scale_index(&tagged),
            Some(expected_idx),
            "Tagged scale '{tagged}' must map to PitchLock index {expected_idx}"
        );
    }

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec_md = std::fs::read_to_string(manifest_dir.join("SPEC.md")).expect("read SPEC.md");
    assert!(
        spec_md.contains(".eq(low: -2db)") && spec_md.contains("keys.eq#1.low = -5db"),
        "SPEC.md §9 must use canonical .eq(low: ...) parameter names"
    );
    assert!(
        spec_md.contains("loop.record(drums)"),
        "SPEC.md §14.3 must use canonical loop.record(drums) syntax"
    );
    assert!(
        !spec_md.contains("stem1` .. `stem8"),
        "SPEC.md §15.1 must not advertise removed stem1..stem8 shader bindings"
    );
}

#[test]
fn test_tona_fmt_fix_complete_appendix_b_coverage() {
    let legacy_script = r#"
tempo: 128
key: F#2
import "drums/kits.tona"
let bass = Saw(cutoff: 800.hz, resonance: 0.4) > ladder(1200.hz, resonance: 0.5) > out
synth lead: PolySynth { waveform: #saw, cutoff: 2.khz }
singer = Voice("hello world", model: #tts).PitchLock(root: F#2, scale: #minor)
section #intro(4.bars) {
    bass.step([!F#2 ~F#2 ?A2 F#2@80% F#2?70% . .:2 F#2:fill F#2:2of4])
    lead.play([F#4 - A4:not_1st C#5:odd])
    bass.lpf.cutoff = 400.hz ~> 2400.hz in 4.bars
}
arrangement {
    #intro
}
perform {
    quantize: 1.bar
}
"#;

    let fixed = apply_legacy_fixes(legacy_script);
    assert!(fixed.contains("bpm: 128"), "tempo: -> bpm: in:\n{fixed}");
    assert!(fixed.contains("root: F#2"), "key: -> root: in:\n{fixed}");
    assert!(
        fixed.contains("use \"drums/kits.tona\""),
        "import -> use in:\n{fixed}"
    );
    assert!(
        fixed.contains("bass = Saw(cutoff: 800hz, res: 0.4).lpf(1200hz, res: 0.5, type: #ladder)"),
        "let/pipes/ladder/resonance/dot-units rewrite in:\n{fixed}"
    );
    assert!(
        fixed.contains("lead = PolySynth(waveform: #saw, cutoff: 2khz)"),
        "synth x: Type {{ ... }} -> x = Type(...) in:\n{fixed}"
    );
    assert!(
        fixed.contains("singer = Voice(model: #flm).pitch_lock(root: F#2, scale: #minor)"),
        "Voice(#tts) + .PitchLock rewrite in:\n{fixed}"
    );
    assert!(
        fixed.contains("#intro 4bars {"),
        "section #intro(4.bars) -> #intro 4bars in:\n{fixed}"
    );
    assert!(
        fixed.contains("bass [F#2@1 F#2@0.35 A2? F#2@0.8 F#2?0.7 _ _:2 F#2?fill F#2?2of4]"),
        "pattern token rewrites in:\n{fixed}"
    );
    assert!(
        fixed.contains("lead [F#4 ~ A4?not_1st C#5?odd]"),
        "tie and condition rewrites in:\n{fixed}"
    );
    assert!(
        fixed.contains("bass.lpf.cutoff = 400hz -> 2400hz over 4bars"),
        "~> / in -> -> / over in:\n{fixed}"
    );
    assert!(fixed.contains("song {"), "arrangement -> song in:\n{fixed}");
    assert!(fixed.contains("live {"), "perform -> live in:\n{fixed}");
}

#[test]
fn test_ml65_modularized_files_under_1100_lines_and_zero_path_attrs() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    // Old flat files that were converted to `<module>/mod.rs` must not exist
    for removed_flat in [
        "src/lens/modulators.rs",
        "src/collab/comments.rs",
        "src/parser.rs",
        "src/evaluator/declarations_and_pipes.rs",
        "src/evaluator/video_timeline.rs",
        "src/lens/drums.rs",
    ] {
        assert!(
            !manifest_dir.join(removed_flat).exists(),
            "Converted flat file '{removed_flat}' must be removed so rustc sees only <module>/mod.rs"
        );
    }

    // All 7 target modules and their extracted submodules must be < 1,100 lines and free of #[path = "..."]
    for rel_path in [
        "src/lens/modulators/mod.rs",
        "src/lens/modulators/mutations.rs",
        "src/workspace/jj_vcs/mod.rs",
        "src/workspace/jj_vcs/merge_and_fork.rs",
        "src/collab/comments/mod.rs",
        "src/collab/comments/tests.rs",
        "src/parser/mod.rs",
        "src/parser/statements/mod.rs",
        "src/evaluator/declarations_and_pipes/mod.rs",
        "src/evaluator/declarations_and_pipes/video_shader.rs",
        "src/evaluator/declarations_and_pipes/video_timeline.rs",
        "src/lens/drums/mod.rs",
        "src/lens/drums/mutations.rs",
        "src/agent_tools/mod.rs",
        "src/agent_tools/types.rs",
        "src/agent_tools/workspace_helpers.rs",
        "src/agent_tools/direct_and_listen.rs",
        "src/agent_tools/exec.rs",
        "src/agent_tools/legacy_tools.rs",
        "src/agent_tools/session.rs",
    ] {
        let full_path = manifest_dir.join(rel_path);
        let content = std::fs::read_to_string(&full_path)
            .unwrap_or_else(|e| panic!("Failed to read {rel_path}: {e}"));
        let line_count = content.lines().count();
        assert!(
            line_count < 1100,
            "{rel_path} has {line_count} lines (must be < 1,100)"
        );
        assert!(
            !content.contains("#[path"),
            "{rel_path} must not contain any #[path = \"...\"] attributes"
        );
    }
}
