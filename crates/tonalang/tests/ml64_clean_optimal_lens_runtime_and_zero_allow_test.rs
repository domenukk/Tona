//! ML.64 Verification Suite: Clean & Optimal Lens, Runtime, and Zero-`#[allow]` Hygiene.
//!
//! Verifies:
//! 1. `record_touch_automation_release` emits canonical dotless units (`beats`, `ms`, `hz`) and
//!    `-> ... over 100ms #smooth` arrow syntax that compiles cleanly and is `format_script`-idempotent.
//! 2. `slice_sample_to_drum_pattern_in_source` and `capture_retroactive_midi_in_source` on
//!    section-less scripts emit canonical `track [...]` without `.play(...)`, and
//!    `upsert_live_scene_follow_action_in_source` emits `launch: 1bar`.
//! 3. `AudioAnalyzer::lint_graph` recommendations contain zero legacy `{ cutoff:`, `> master`,
//!    or `> ... .sc` / `.sidechain` pipes.
//! 4. Source hygiene scan over `crates/tonalang/src/{lens/devices/mod.rs,lens/track_stems/params_sample.rs,ffi_studio_events/ffi_studio_events_ext/handlers.rs,prompts.rs,wasm.rs,bin/tona_measure.rs}`
//!    asserts 0 `#[allow`, 0 `clippy::too_many_arguments`, and 0 non-test `.expect(` / `.unwrap(`.

use hashbrown::HashMap;
use tonalang::{
    analysis::AudioAnalyzer,
    compile,
    formatter::format_script,
    lens::track_stems::{
        capture_retroactive_midi_in_source, set_track_filter_cutoff_resonance_in_source,
        slice_sample_to_drum_pattern_in_source, upsert_live_scene_follow_action_in_source,
    },
    runtime::record_touch_automation_release,
    types::{AudioConnection, AudioNodeConfig},
};

#[test]
fn test_record_touch_automation_release_is_canonical_and_idempotent() {
    let base_src = "bpm: 120\n\nf = Saw(cutoff: 400hz)\n\n";
    let recorded =
        record_touch_automation_release(base_src, "f", "cutoff", (0.0, 900.0), (4.0, 400.0), "hz");
    assert!(
        recorded.contains("at(0beats) { f.cutoff = 900hz }"),
        "Expected dotless 'at(0beats) {{ f.cutoff = 900hz }}', got:\n{recorded}"
    );
    assert!(
        recorded.contains("at(4beats) { f.cutoff = 900hz -> 400hz over 100ms #smooth }"),
        "Expected arrow ramp 'at(4beats) {{ f.cutoff = 900hz -> 400hz over 100ms #smooth }}', got:\n{recorded}"
    );
    assert!(
        !recorded.contains(".beats") && !recorded.contains(".ms") && !recorded.contains(".hz"),
        "Forbidden dot-qualified units in:\n{recorded}"
    );

    let compiled = compile(&recorded);
    assert!(
        compiled.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}\nSource:\n{recorded}",
        compiled.diagnostics
    );
    assert_eq!(format_script(&recorded), recorded);
}

#[test]
fn test_sectionless_slice_retroactive_midi_filter_and_live_follow_action_are_canonical() {
    let sectionless = "bpm: 128\nroot: C3\nscale: #minor\n\nlead = Saw(cutoff: 800hz)\n";

    let sliced = slice_sample_to_drum_pattern_in_source(sectionless, "amen", 4);
    assert!(
        sliced.contains("amen [0 1 2 3]"),
        "Expected canonical 'amen [0 1 2 3]', got:\n{sliced}"
    );
    assert!(
        !sliced.contains(".play("),
        "Section-less slice must not emit legacy .play(...):\n{sliced}"
    );

    let captured = capture_retroactive_midi_in_source(
        sectionless,
        "lead",
        &[
            (String::from("C4"), 0.85),
            (String::from("Eb4"), 0.95),
            (String::from("G4"), 0.70),
        ],
    );
    assert!(
        captured.contains("lead [C4 Eb4@0.95 G4@0.70]"),
        "Expected canonical 'lead [C4 Eb4@0.95 G4@0.70]', got:\n{captured}"
    );
    assert!(
        !captured.contains(".play("),
        "Section-less retroactive MIDI capture must not emit legacy .play(...):\n{captured}"
    );

    let flt = set_track_filter_cutoff_resonance_in_source(sectionless, "lead", 1600.0, 0.55);
    assert!(
        flt.contains("lead.lpf(cutoff: 1.6khz, res: 0.55)"),
        "Expected canonical 'res:' argument in:\n{flt}"
    );
    assert!(!flt.contains("resonance:"));

    let with_sec =
        "bpm: 128\nroot: C3\nscale: #minor\n\n#intro 4bars {\n    lead [C4 Eb4 G4 Bb4]\n}\n";
    let with_live = upsert_live_scene_follow_action_in_source(with_sec, "intro", "next");
    assert!(
        with_live.contains("launch: 1bar"),
        "Expected dotless 'launch: 1bar' in live block, got:\n{with_live}"
    );
    assert!(!with_live.contains("1.bar"));
    assert_eq!(format_script(&with_live), with_live);
}

#[test]
fn test_lint_graph_recommendations_use_canonical_spec_syntax() {
    let mut graph = compile("bpm: 128\n").graph.expect("empty graph");
    graph.nodes.insert(
        String::from("bass_sidechain"),
        AudioNodeConfig {
            id: String::from("bass_sidechain"),
            module_type: String::from("Compressor"),
            params: HashMap::new(),
        },
    );
    let mut hpf_params = HashMap::new();
    hpf_params.insert(String::from("cutoff"), serde_json::json!(35.0));
    graph.nodes.insert(
        String::from("sub_hpf"),
        AudioNodeConfig {
            id: String::from("sub_hpf"),
            module_type: String::from("LadderFilter"),
            params: hpf_params,
        },
    );
    graph.nodes.insert(
        String::from("hall_fx"),
        AudioNodeConfig {
            id: String::from("hall_fx"),
            module_type: String::from("Reverb"),
            params: HashMap::new(),
        },
    );

    graph
        .connections
        .push(AudioConnection::audio("bass", "bass_sidechain"));
    graph
        .connections
        .push(AudioConnection::audio("lead", "hall_fx"));

    let analyzer = AudioAnalyzer::new(44_100.0);
    let findings = analyzer.lint_graph(&graph);
    assert_eq!(findings.len(), 3, "Expected W008, W009, W010: {findings:?}");

    for finding in &findings {
        let rec = &finding.recommendation;
        assert!(
            !rec.contains("{ cutoff:")
                && !rec.contains("> master")
                && !rec.contains(".sc'")
                && !rec.contains(".sidechain'"),
            "Finding {} contains legacy recommendation syntax: {rec}",
            finding.code
        );
    }
    assert!(
        findings
            .iter()
            .any(|f| f.code == "W008" && f.recommendation.contains("kick.duck("))
    );
    assert!(
        findings
            .iter()
            .any(|f| f.code == "W009" && f.recommendation.contains(".hpf(35hz)"))
    );
    assert!(
        findings
            .iter()
            .any(|f| f.code == "W010" && f.recommendation.contains("mix { }"))
    );
}

fn collect_rs_rel_paths(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("Failed to read {}: {e}", dir.display()));
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        if path.is_dir() {
            collect_rs_rel_paths(root, &path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            match path.strip_prefix(root) {
                Ok(rel) => out.push(rel.to_string_lossy().into_owned()),
                Err(err) => panic!(
                    "Path {} outside root {}: {err}",
                    path.display(),
                    root.display()
                ),
            }
        }
    }
}

#[test]
fn test_ml64_assigned_files_have_zero_allow_zero_too_many_arguments_and_zero_non_test_unwrap() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut target_files = vec![
        String::from("src/lens/devices/mod.rs"),
        String::from("src/lens/track_stems/params_sample.rs"),
        String::from("src/prompts.rs"),
        String::from("src/wasm.rs"),
        String::from("src/bin/tona_measure.rs"),
    ];
    let handlers_dir = manifest_dir.join("src/ffi_studio_events/ffi_studio_events_ext/handlers");
    let mut handler_files: Vec<String> = Vec::new();
    collect_rs_rel_paths(manifest_dir, &handlers_dir, &mut handler_files);
    handler_files.sort();
    assert!(
        !handler_files.is_empty(),
        "handlers/ directory must contain at least one .rs file"
    );
    target_files.extend(handler_files);

    for rel in &target_files {
        let path = manifest_dir.join(rel);
        let content = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", path.display()));
        let non_test_code = content.split("#[cfg(test)]").next().unwrap_or(&content);

        assert!(
            !content.contains("#[allow") && !content.contains("#![allow"),
            "{rel} must contain zero #[allow] / #![allow] attributes"
        );
        assert!(
            !content.contains("clippy::too_many_arguments"),
            "{rel} must contain zero clippy::too_many_arguments suppressions"
        );
        assert!(
            !non_test_code.contains(".unwrap(") && !non_test_code.contains(".expect("),
            "{rel} must contain zero non-test .unwrap( or .expect( calls"
        );
    }
}
