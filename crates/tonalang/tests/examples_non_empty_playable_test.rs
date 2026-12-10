//! Guardrail: every top-level `examples/*.tona` showcase is non-empty and playable.
//!
//! An accidentally truncated example compiles with zero diagnostics (an empty program is
//! valid) and renders silence, so the zero-warning corpus tests cannot catch it. This test
//! asserts each example has real source, compiles into a graph with scheduled note events,
//! and has a non-trivial song length.

use std::{fs, path::PathBuf};

use tonalang::compile;

const EXAMPLES_DIR: &str = "examples";
const TONA_EXTENSION: &str = "tona";
const MIN_EXAMPLE_SOURCE_LINES: usize = 40;
const MIN_EXAMPLE_EVENTS: usize = 16;
const MIN_EXAMPLE_LOOP_BEATS: f64 = 16.0;
const MIN_TOP_LEVEL_EXAMPLES: usize = 46;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn top_level_examples() -> Vec<PathBuf> {
    let dir = workspace_root().join(EXAMPLES_DIR);
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", dir.display()))
        .map(|entry| entry.expect("examples dir entry").path())
        .filter(|path| {
            path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some(TONA_EXTENSION)
        })
        .collect();
    files.sort();
    files
}

#[test]
fn every_top_level_example_is_non_empty_and_playable() {
    let examples = top_level_examples();
    assert!(
        examples.len() >= MIN_TOP_LEVEL_EXAMPLES,
        "expected at least {MIN_TOP_LEVEL_EXAMPLES} top-level examples, found {}",
        examples.len()
    );

    let mut failures = Vec::new();
    for path in &examples {
        let label = path
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .to_string();
        let source = fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("cannot read {}: {err}", path.display()));
        let source_lines = source
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count();
        if source_lines < MIN_EXAMPLE_SOURCE_LINES {
            failures.push(format!(
                "{label}: only {source_lines} non-blank lines (< {MIN_EXAMPLE_SOURCE_LINES}); file looks truncated"
            ));
            continue;
        }

        let result = compile(&source);
        let errors: Vec<String> = result
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .map(|d| d.message.to_string())
            .collect();
        if !errors.is_empty() {
            failures.push(format!("{label}: compile errors {errors:?}"));
            continue;
        }
        let Some(graph) = result.graph else {
            failures.push(format!("{label}: compiled without a graph"));
            continue;
        };
        if graph.events.len() < MIN_EXAMPLE_EVENTS {
            failures.push(format!(
                "{label}: only {} scheduled events (< {MIN_EXAMPLE_EVENTS}); song would be silent",
                graph.events.len()
            ));
        }
        if graph.loop_length_beats < MIN_EXAMPLE_LOOP_BEATS {
            failures.push(format!(
                "{label}: loop length {:.1} beats (< {MIN_EXAMPLE_LOOP_BEATS}); song is too short to showcase",
                graph.loop_length_beats
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} examples are empty or unplayable:\n  {}",
        failures.len(),
        examples.len(),
        failures.join("\n  ")
    );
}
