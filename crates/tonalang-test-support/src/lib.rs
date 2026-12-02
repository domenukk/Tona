//! Shared test-support helpers for `tonalang` integration tests.
//!
//! These helpers are deliberately factored into a small library crate (rather than
//! a `tests/common/mod.rs` module) because the workspace enforces
//! `dead_code = "deny"` with no `#[allow]` escape hatch. A `tests/common` module is
//! recompiled into *every* integration-test binary that declares `mod common;`, so
//! any helper not used by a particular binary would be flagged as dead code there.
//! A library crate exposes these as public API, which is exempt from the dead-code
//! lint, letting each test binary use only the helpers it needs.
//!
//! The centerpiece is [`strip_default_chain`], the single source of truth for
//! reconstructing the pre-M2 "dry" topology of a compiled song so a DSP node's own
//! behavior can be measured in isolation from the default mix/master bus-FX.

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        AudioNodeConfig, CompiledGraph,
        constants::{NODE_MASTER, SEVERITY_ERROR, is_terminal_node},
    },
};

/// Synthetic node ids inserted by `evaluator::mix_master::interpose_default_mix_master`.
/// Kept in sync with the `AUTO_*_ID` constants there.
const DEFAULT_CHAIN_NODE_IDS: [&str; 5] = [
    "__automix",
    "__auto_reverb",
    "__auto_delay_hp",
    "__auto_delay",
    "__auto_visualizer",
];

/// Removes the M2 default mix/master chain from a compiled graph, restoring the
/// pre-M2 direct `instrument -> master` topology.
///
/// This is the faithful inverse of
/// `evaluator::mix_master::interpose_default_mix_master`: that pass (1) redirected
/// every plain-audio edge that fed a terminal sink onto `__automix`, (2) added
/// `__automix -> master`, (3) optionally added parallel `__automix -> __auto_reverb
/// -> master` / `__automix -> __auto_delay -> master` wet sends, and (4) added a
/// `master -> __auto_visualizer` metering tap. Undoing it means: point every edge
/// that now targets `__automix` back at the master bus, then drop the synthetic
/// nodes together with every edge that touches them.
///
/// Modulation edges and named-port edges (`lfo -> filter.cutoff`,
/// `kick -> comp.sidechain`) are never rewritten, because the interpose never
/// touched them either. This is a **test-only** graph mutation — it changes no
/// library or DSP logic; it only reconstructs the topology a song had *before*
/// the default chain was interposed, so a node's own signal behavior can be
/// measured in isolation from the default bus-FX dilution.
pub fn strip_default_chain(graph: &mut CompiledGraph) {
    let terminal_id = graph
        .connections
        .iter()
        .find(|c| {
            c.source_id == "__automix" && !DEFAULT_CHAIN_NODE_IDS.contains(&c.target_id.as_str())
        })
        .map(|c| c.target_id.clone())
        .or_else(|| {
            let mut sorted_keys: Vec<_> = graph.nodes.keys().collect();
            sorted_keys.sort();
            sorted_keys
                .into_iter()
                .find(|k| is_terminal_node(k) || k.as_str() == NODE_MASTER)
                .cloned()
        })
        .unwrap_or_else(|| NODE_MASTER.to_string());

    for conn in &mut graph.connections {
        if conn.target_id == "__automix" {
            conn.target_id.clone_from(&terminal_id);
        }
    }
    graph.connections.retain(|c| {
        !DEFAULT_CHAIN_NODE_IDS.contains(&c.source_id.as_str())
            && !DEFAULT_CHAIN_NODE_IDS.contains(&c.target_id.as_str())
    });
    for id in DEFAULT_CHAIN_NODE_IDS {
        graph.nodes.remove(id);
    }
}

/// Compiles `script` (asserting it has no error diagnostics) and returns its
/// compiled graph. Shared by the render helpers below.
fn compile_graph(script: &str) -> CompiledGraph {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Compilation errors: {errors:?}");
    res.graph.expect("Expected a compiled graph")
}

/// Keyword that introduces an instrument preset definition (`preset Name = …`) in the stdlib.
const PRESET_KEYWORD: &str = "preset";
/// Binding under which [`stdlib_preset_root`] instantiates a preset's constructor expression.
const PRESET_PROBE_BINDING: &str = "preset_probe";

/// Constructor expression of `preset <name> = <constructor>` in the embedded standard library.
///
/// Tests derive a preset's expected parameters from its definition instead of pinning numbers
/// that drift whenever the preset is re-tuned.
///
/// # Panics
///
/// Panics if the standard library defines no preset called `name`.
#[must_use]
pub fn stdlib_preset_constructor(name: &str) -> &'static str {
    let header = format!("{PRESET_KEYWORD} {name} = ");
    for unit in tonalang::stdlib::units() {
        let src = unit.source;
        let mut offset = 0usize;
        while offset < src.len() {
            let line_end_rel = src[offset..].find('\n').unwrap_or(src.len() - offset);
            let line = src[offset..offset + line_end_rel].trim_end_matches('\r');
            if line.starts_with(header.as_str()) {
                let expr_start = offset + header.len();
                let mut cursor = expr_start;
                let mut paren_depth = 0usize;
                let mut bracket_depth = 0usize;
                let mut brace_depth = 0usize;
                let mut in_string = false;
                let mut escaped = false;
                let mut end;
                loop {
                    let cur_line_end = src[cursor..]
                        .find('\n')
                        .map_or(src.len(), |rel| cursor + rel);
                    for ch in src[cursor..cur_line_end].chars() {
                        if in_string {
                            if escaped {
                                escaped = false;
                            } else if ch == '\\' {
                                escaped = true;
                            } else if ch == '"' {
                                in_string = false;
                            }
                            continue;
                        }
                        match ch {
                            '"' => in_string = true,
                            '(' => paren_depth += 1,
                            ')' => paren_depth = paren_depth.saturating_sub(1),
                            '[' => bracket_depth += 1,
                            ']' => bracket_depth = bracket_depth.saturating_sub(1),
                            '{' => brace_depth += 1,
                            '}' => brace_depth = brace_depth.saturating_sub(1),
                            _ => {}
                        }
                    }
                    end = cur_line_end;
                    if cur_line_end >= src.len() {
                        break;
                    }
                    let next_start = cur_line_end + 1;
                    let next_line_end = src[next_start..]
                        .find('\n')
                        .map_or(src.len(), |rel| next_start + rel);
                    let next_line = src[next_start..next_line_end].trim_end_matches('\r');
                    let is_indented_chain = (next_line.starts_with(' ')
                        || next_line.starts_with('\t'))
                        && next_line.trim_start().starts_with('.');
                    if paren_depth == 0
                        && bracket_depth == 0
                        && brace_depth == 0
                        && !is_indented_chain
                    {
                        break;
                    }
                    cursor = next_start;
                }
                return src[expr_start..end].trim_end_matches('\r');
            }
            offset += line_end_rel + usize::from(offset + line_end_rel < src.len());
        }
    }
    panic!("stdlib preset `{name}` is not defined")
}

/// Root generator node of stdlib preset `name`, compiled from its constructor expression bound
/// directly (`preset_probe = <constructor>`) rather than through the preset call.
///
/// # Panics
///
/// Panics if the preset is undefined, its constructor fails to compile, or it yields no root.
#[must_use]
pub fn stdlib_preset_root(name: &str) -> AudioNodeConfig {
    let constructor = stdlib_preset_constructor(name);
    let mut graph = compile_graph(&format!(
        "{PRESET_PROBE_BINDING} = {constructor}\n{PRESET_PROBE_BINDING} -> {NODE_MASTER}\n"
    ));
    graph
        .nodes
        .remove(PRESET_PROBE_BINDING)
        .unwrap_or_else(|| panic!("stdlib preset `{name}` yields no root generator: {constructor}"))
}

/// Numeric value of `param` on the root generator of stdlib preset `name`
/// (see [`stdlib_preset_root`]).
///
/// # Panics
///
/// Panics if the preset's definition does not set `param` to a number.
#[must_use]
pub fn stdlib_preset_root_param(name: &str, param: &str) -> f64 {
    let root = stdlib_preset_root(name);
    root.params
        .get(param)
        .and_then(|value| value.as_f64())
        .unwrap_or_else(|| {
            panic!(
                "stdlib preset `{name}` does not set numeric `{param}`: {:?}",
                root.params
            )
        })
}

/// Compiles and renders `script` through the full M2 default mix/master chain,
/// returning `(left, right)` sample buffers. This is the ordinary render path.
///
/// # Panics
///
/// Panics if `script` fails to compile: `compile_graph` asserts there are no
/// error-severity diagnostics and expects a compiled graph to be produced.
#[must_use]
pub fn render_with_default_chain(
    script: &str,
    sample_rate: f32,
    duration_secs: f32,
) -> (Vec<f32>, Vec<f32>) {
    let graph = compile_graph(script);
    let mut rt = AudioRuntime::new(sample_rate);
    rt.load_graph(graph, false);
    rt.render_offline(duration_secs)
}

/// Compiles `script`, strips the M2 default mix/master chain back out (see
/// [`strip_default_chain`]), and renders the resulting pre-M2 dry topology,
/// returning `(left, right)` sample buffers.
///
/// Use this to measure a DSP node's own behavior (velocity dynamics, filter
/// profiles, decay tails, modulation depth, …) without the default reverb/delay
/// send bus + mixer trim coloring the result. This is an **interim** test-side
/// dry compile; when the user-facing opt-out directive lands (M4:
/// `automix:off` / `mastering:raw`), these tests should migrate to exercise that
/// real path instead of stripping the graph in the test harness.
///
/// # Panics
///
/// Panics if `script` fails to compile (`compile_graph` asserts there are no
/// error-severity diagnostics and expects a compiled graph), or if the
/// default-chain strip fails to remove the synthetic `__automix` node — the
/// internal consistency assertion guarding a genuinely dry measurement.
#[must_use]
pub fn render_without_default_chain(
    script: &str,
    sample_rate: f32,
    duration_secs: f32,
) -> (Vec<f32>, Vec<f32>) {
    let mut graph = compile_graph(script);
    strip_default_chain(&mut graph);
    assert!(
        !graph.nodes.contains_key("__automix"),
        "default chain must be stripped for the dry measurement"
    );
    let mut rt = AudioRuntime::new(sample_rate);
    rt.load_graph(graph, false);
    rt.render_offline(duration_secs)
}

/// Computes the RMS level of `samples` in dBFS. Returns -100.0 for silence.
#[must_use]
pub fn rms_db(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return -100.0;
    }
    let sum_sq: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    let rms = (sum_sq / samples.len() as f64).sqrt();
    if rms > 1e-10 {
        20.0 * rms.log10()
    } else {
        -100.0
    }
}

/// Moves `graph.entry_beat` forward to the first sound-producing event.
///
/// Uses the whole beat of [`CompiledGraph::first_onset_beat`], so short smoke renders of songs
/// with a composed count-in (an opening rest) measure music instead of silence. Never moves the
/// entry point backwards, and leaves graphs without onsets untouched.
pub fn start_at_first_onset(graph: &mut CompiledGraph) {
    if let Some(first_onset) = graph.first_onset_beat() {
        graph.entry_beat = graph.entry_beat.max(first_onset.floor());
    }
}

/// Seeds a deterministic `flm_pocket_conformance_seed.wav` file inside `FLM_VOICE_CACHE_DIR`.
///
/// Runs once per test process so corpus tests compiling `examples/*.tona` containing
/// `Voice(model: #flm)` succeed without an installed local neural vocal checkpoint.
///
/// # Panics
///
/// Panics if the temporary cache directory cannot be created or the seed sample cannot be copied.
pub fn ensure_flm_voice_cache_for_tests() {
    use std::{
        path::{Path, PathBuf},
        sync::OnceLock,
    };

    const VOICE_CACHE_SUBDIR: &str = "flm_voice_cache";
    const SEED_WAV_FILENAME: &str = "flm_pocket_conformance_seed.wav";
    const SEED_SAMPLE_REL_PATH: &str = "assets/samples/vocal_chop_1.wav";
    const ENV_FLM_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";
    const ENV_FLM_MODEL_DIR: &str = "FLM_MODEL_DIR";

    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        if std::env::var_os(ENV_FLM_MODEL_DIR).is_some_and(|v| !v.is_empty()) {
            return;
        }
        let cache_dir = std::env::temp_dir().join(VOICE_CACHE_SUBDIR);
        if let Err(err) = std::fs::create_dir_all(&cache_dir) {
            panic!(
                "Failed to create voice cache dir {}: {err}",
                cache_dir.display()
            );
        }
        let seed_wav = cache_dir.join(SEED_WAV_FILENAME);
        if !seed_wav.exists() {
            let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .expect("workspace root above crates/tonalang-test-support")
                .to_path_buf();
            let sample_src = workspace_root.join(SEED_SAMPLE_REL_PATH);
            if let Err(err) = std::fs::copy(&sample_src, &seed_wav) {
                panic!(
                    "Failed to seed {} from {}: {err}",
                    seed_wav.display(),
                    sample_src.display()
                );
            }
        }
        // SAFETY: Synchronized via `OnceLock::get_or_init` so `FLM_VOICE_CACHE_DIR` is set
        // at most once per test process before `Voice(model: #flm)` compilation inspects it.
        unsafe {
            std::env::set_var(ENV_FLM_VOICE_CACHE_DIR, &cache_dir);
        }
    });
}
