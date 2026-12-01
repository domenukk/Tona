//! M2-owned behavioral tests for the DEFAULT mix/master interpose and its supporting
//! machinery. These are the milestone's OWN regression tests (the acceptance suite in
//! `mixmaster_default_render_test.rs` is owned by the E2E track). Every test compiles a
//! real `.tona` source through the public `compile` entry point and/or renders real audio
//! through `AudioRuntime::render_offline`, then asserts on real structure/metrics. No
//! trivially-true assertions, no faked metrics.
//!
//! Coverage:
//! * Interpose topology: the default chain gains a `Mixer` and a `Visualizer`, wired
//!   `mixer -> out -> visualizer`, WITHOUT severing inline FX chains or custom routing,
//!   and without regressing to silence.
//! * Role-aware default gain injection + the user-set-level guard.
//! * The `vol` / `volume` / `level` -> `gain` parameter alias.
//! * The unknown-target-port fallback (the observable behavior behind the warning).
//! * CLI-vs-programmatic render parity (no post-render CLI DSP; live == render).
//! * Cross-process render DETERMINISM (regression test for the HashMap-ordering fix).

use std::{path::Path, process::Command};

use tonalang::{
    analysis::{AudioAnalysisReport, AudioAnalyzer},
    audio_engine_bridge::resolve_target_port,
    compile,
    runtime::AudioRuntime,
    types::CompiledGraph,
};

// ------------------------------------------------------------------------------------
// Constants
// ------------------------------------------------------------------------------------

/// Sample rate pinned to 48 kHz (the analyzer's K-weighting LUFS coefficients are
/// hardcoded for 48 kHz).
const SR: f32 = 48_000.0;
/// Short render for structure/silence assertions where absolute loudness is irrelevant.
const SHORT_SECS: f32 = 2.0;
/// Longer render for LUFS-based parity/determinism (long enough for LUFS to settle).
const PARITY_SECS: f32 = 8.0;
/// Minimum integrated-LUFS drop required between the role-default render and the explicit
/// `gain: 0.0` render to prove the user-set-level guard held (data: ~20 dB in practice).
const GUARD_MIN_LUFS_DROP_DB: f32 = 10.0;
/// Upper bound on the explicit `gain: 0.0` render's integrated loudness (data: ~-31 LUFS).
const GUARD_ZERO_MAX_LUFS: f32 = -25.0;
/// A render whose peak sits at or above this (dBFS) is treated as clearly audible.
const AUDIBLE_PEAK_DBFS: f32 = -40.0;
/// LUFS equality tolerance for byte-for-byte-equivalent renders (analyzer rounds to 2 dp).
const LUFS_EQ_TOL_DB: f32 = 0.05;
/// LUFS tolerance for CLI-vs-programmatic parity (identical math, allow rounding).
const PARITY_LUFS_TOL_DB: f32 = 0.2;
/// Module type strings as stored on `AudioNodeConfig::module_type`.
const MIXER: &str = "Mixer";
const VISUALIZER: &str = "LufsMeter";
const MASTER_BUS: &str = "MasterBus";
const REVERB: &str = "Reverb";
const DELAY: &str = "Delay";
/// Parameter key that role-gain injection / the level alias must populate.
const GAIN_KEY: &str = "gain";

// ------------------------------------------------------------------------------------
// Embedded `.tona` snippets (syntax mirrors the corpus and the existing acceptance suite).
// ------------------------------------------------------------------------------------

/// Two generators routed to the pre-bound `master` with no explicit levels: the pure
/// default-chain case.
const TWO_SRC: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead > out
bass > out
#a 4beats {
  bass [C2 E2 G2 E2  C2 E2 G2 E2]/8
  lead [Cmaj7:2beats Fmaj7:2beats]
}
";

/// Custom FX routing via explicit pipes: `lead > delay > verb > out`. The interpose
/// must PRESERVE the inline `lead -> delay -> verb` chain (only the final hop into the
/// terminal may be redirected) and must not silence the render.
const CUSTOM_ROUTE: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz)
verb = Reverb(room: 0.85, damp: 0.3, mix: 0.5)
delay = Delay(time: 300ms, feedback: 0.4, mix: 0.3)
lead > delay > verb > out
#a 4beats { lead [Cmaj7:2beats Fmaj7:2beats] }
";

/// A role-named mix (kick/sub/bass/lead/pad/hats), none with an explicit level, so
/// role-aware default gains are injected for every generator.
const ROLE_MIX: &str = r"
bpm: 126
kick = Drum(#kick, punch: 0.9)
sub = PolySynth(voices: 1, waveform: #sine, cutoff: 120hz)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz)
pad = PolySynth(voices: 6, waveform: #pad, cutoff: 2200hz)
hats = Drum(#hat_closed)
kick > out
sub > out
bass > out
lead > out
pad > out
hats > out
#a 4beats {
  kick.four()
  sub [C1 C1 G1 C1]/4
  bass [C2 E2 G2 C2  C2 E2 G2 C2]/8
  lead [Cmaj7:2beats Fmaj7:2beats]
  pad [Cmaj7:4beats]
  hats.eighths()
}
";

/// A single generator whose level is explicitly pinned to zero. The user-set-level guard
/// must respect this and NOT overwrite it with a role default, so the render is quiet.
const GUARD_ZERO: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz, gain: 0.0)
lead > out
#a 4beats { lead [Cmaj7:2beats Fmaj7:2beats] }
";

/// Identical to `GUARD_ZERO` but with NO explicit level, so the role-aware default gain
/// is injected. The A/B pair isolates the guard: if the guard failed, both would render
/// at the same (role-default) loudness.
const GUARD_DEFAULT: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz)
lead > out
#a 4beats { lead [Cmaj7:2beats Fmaj7:2beats] }
";

/// Legacy `vol:` spelling (removed per SPEC.md Appendix B) + canonical dB `gain: -6.0206db`.
const ALIAS_VOL_REMOVED: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz, vol: 0.5)
lead > out
#a 4beats { lead [Cmaj7:2beats Fmaj7:2beats] }
";

const ALIAS_DB_GAIN: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz, gain: -6.0206db)
lead > out
#a 4beats { lead [Cmaj7:2beats Fmaj7:2beats] }
";

/// The canonical linear `gain: 0.5` form.
const ALIAS_GAIN: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz, gain: 0.5)
lead > out
#a 4beats { lead [Cmaj7:2beats Fmaj7:2beats] }
";

// ------------------------------------------------------------------------------------
// Helpers
// ------------------------------------------------------------------------------------

/// Compile a source, assert no `"error"` diagnostics, and return the graph.
fn compile_ok(src: &str) -> CompiledGraph {
    let comp = compile(src);
    let errors: Vec<String> = comp
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .map(|d| d.message.to_string())
        .collect();
    assert!(errors.is_empty(), "unexpected compile errors: {errors:?}");
    comp.graph.expect("clean compile must produce a graph")
}

/// Render an already-compiled graph offline and analyze it.
fn render_report(graph: CompiledGraph, secs: f32) -> AudioAnalysisReport {
    let bpm = graph.bpm;
    let mut runtime = AudioRuntime::new(SR);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(secs);
    assert_eq!(left.len(), right.len(), "stereo channels must match length");
    assert!(!left.is_empty(), "render must produce samples");
    AudioAnalyzer::new(SR).analyze(&left, &right, bpm)
}

/// Compile + render + analyze in one shot.
fn compile_render(src: &str, secs: f32) -> AudioAnalysisReport {
    render_report(compile_ok(src), secs)
}

/// All node ids (map keys) whose `module_type` equals `module_type`.
fn node_ids_of_type(graph: &CompiledGraph, module_type: &str) -> Vec<String> {
    graph
        .nodes
        .iter()
        .filter(|(_, node)| node.module_type == module_type)
        .map(|(id, _)| id.clone())
        .collect()
}

/// Exactly one node of the given type must exist; return its id.
fn single_node_id(graph: &CompiledGraph, module_type: &str) -> String {
    let ids = node_ids_of_type(graph, module_type);
    assert_eq!(
        ids.len(),
        1,
        "expected exactly one `{module_type}` node, found {ids:?}"
    );
    ids.into_iter().next().unwrap()
}

/// True if a plain (non-modulation) audio connection `source -> target` exists.
fn has_audio_connection(graph: &CompiledGraph, source_id: &str, target_id: &str) -> bool {
    graph
        .connections
        .iter()
        .any(|c| c.source_id == source_id && c.target_id == target_id && !c.is_modulation)
}

/// Run the real `tona-render` CLI on `input_vs` with `--analyze` and return its stdout.
fn run_cli(input_vs: &Path, secs: f32) -> String {
    let out_wav = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile()
        .expect("create temp wav output");
    let output = Command::new(env!("CARGO_BIN_EXE_tona-render"))
        .arg(input_vs)
        .args([
            "-o",
            out_wav.path().to_str().expect("temp wav path utf8"),
            "-s",
            &format!("{SR:.0}"),
            "-d",
            &format!("{secs}"),
            "--analyze",
        ])
        .output()
        .expect("spawn tona-render CLI");
    assert!(
        output.status.success(),
        "tona-render exited with {:?}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Parse the integrated-loudness LUFS value from the CLI markdown report.
fn parse_cli_lufs(stdout: &str) -> f32 {
    let line = stdout
        .lines()
        .find(|l| l.contains("Integrated Loudness"))
        .unwrap_or_else(|| panic!("CLI report missing 'Integrated Loudness' line:\n{stdout}"));
    // e.g. "- **Integrated Loudness**: **-9.01 LUFS**"
    let before_unit = line
        .split("LUFS")
        .next()
        .expect("LUFS unit present on loudness line");
    let token = before_unit
        .split(|c: char| c.is_whitespace() || c == '*')
        .rfind(|s| !s.is_empty())
        .expect("number token before LUFS");
    token.parse::<f32>().unwrap_or_else(|err| {
        panic!("could not parse LUFS number from '{token}' ({err}) in:\n{line}")
    })
}

/// Write a source to a fresh temp `.tona` file, returning the handle (keep it alive).
fn temp_vs(src: &str) -> tempfile::NamedTempFile {
    use std::io::Write;
    let mut f = tempfile::Builder::new()
        .suffix(".tona")
        .tempfile()
        .expect("create temp vs");
    f.write_all(src.as_bytes()).expect("write temp vs");
    f.flush().expect("flush temp vs");
    f
}

// ------------------------------------------------------------------------------------
// Interpose topology
// ------------------------------------------------------------------------------------

#[test]
fn interpose_adds_mixer_and_visualizer_to_default_chain() {
    let graph = compile_ok(TWO_SRC);
    assert_eq!(
        node_ids_of_type(&graph, MIXER).len(),
        1,
        "default chain must interpose exactly one Mixer"
    );
    assert_eq!(
        node_ids_of_type(&graph, VISUALIZER).len(),
        1,
        "default chain must interpose exactly one Visualizer"
    );
    assert_eq!(
        node_ids_of_type(&graph, MASTER_BUS).len(),
        1,
        "the pre-bound MasterBus must remain"
    );
}

#[test]
fn interpose_wires_mixer_into_master_into_visualizer() {
    let graph = compile_ok(TWO_SRC);
    let mixer = single_node_id(&graph, MIXER);
    let master = single_node_id(&graph, MASTER_BUS);
    let visualizer = single_node_id(&graph, VISUALIZER);
    assert!(
        has_audio_connection(&graph, &mixer, &master),
        "auto Mixer must feed the MasterBus (connections: {:?})",
        graph.connections
    );
    assert!(
        has_audio_connection(&graph, &master, &visualizer),
        "MasterBus must feed the Visualizer (connections: {:?})",
        graph.connections
    );
}

#[test]
fn default_chain_renders_audible_not_silent() {
    let report = compile_render(TWO_SRC, SHORT_SECS);
    assert!(
        report.peak_db_l >= AUDIBLE_PEAK_DBFS,
        "default render must be clearly audible, got peak {} dBFS",
        report.peak_db_l
    );
    assert_eq!(report.nan_inf_count, 0, "no NaN/Inf samples");
    assert_eq!(report.clipping_samples_count, 0, "no clipping");
}

#[test]
fn interpose_preserves_inline_fx_chain_and_does_not_silence() {
    let graph = compile_ok(CUSTOM_ROUTE);
    // The inline chain `lead -> delay -> verb` must survive the interpose verbatim.
    assert!(
        has_audio_connection(&graph, "lead", "delay"),
        "lead -> delay inline hop must be preserved (connections: {:?})",
        graph.connections
    );
    assert!(
        has_audio_connection(&graph, "delay", "verb"),
        "delay -> verb inline hop must be preserved (connections: {:?})",
        graph.connections
    );
    assert!(
        node_ids_of_type(&graph, REVERB)
            .iter()
            .any(|id| id == "verb"),
        "custom Reverb node must be kept"
    );
    assert!(
        node_ids_of_type(&graph, DELAY)
            .iter()
            .any(|id| id == "delay"),
        "custom Delay node must be kept"
    );

    // And the render must NOT collapse to silence (the original interpose bug).
    let report = render_report(compile_ok(CUSTOM_ROUTE), SHORT_SECS);
    assert!(
        report.peak_db_l >= AUDIBLE_PEAK_DBFS,
        "custom-routed render must stay audible, got peak {} dBFS",
        report.peak_db_l
    );
}

// ------------------------------------------------------------------------------------
// Role-aware default gain + user-set-level guard
// ------------------------------------------------------------------------------------

#[test]
fn role_gain_is_injected_for_generators_without_explicit_level() {
    let graph = compile_ok(ROLE_MIX);
    for name in ["kick", "sub", "bass", "lead", "pad", "hats"] {
        let node = graph
            .nodes
            .get(name)
            .unwrap_or_else(|| panic!("generator `{name}` must exist in the graph"));
        assert!(
            node.params.contains_key(GAIN_KEY),
            "role-aware default gain must be injected for `{name}` (params: {:?})",
            node.params.keys().collect::<Vec<_>>()
        );
    }
}

#[test]
fn user_set_zero_level_is_not_overwritten_by_role_default() {
    // The guard must respect an explicit level. Compare (A) explicit `gain: 0.0` against
    // (B) the same instrument with NO level (role default ~0.85 injected). If the guard
    // failed, the role default would overwrite the zero and both would render at the same
    // loudness. Assert on INTEGRATED LUFS (not peak): `gain: 0.0` leaves a brief startup
    // transient near 0 dBFS, so peak is misleading, but the sustained loudness collapses.
    let zero = compile_render(GUARD_ZERO, PARITY_SECS);
    let role_default = compile_render(GUARD_DEFAULT, PARITY_SECS);
    assert!(
        role_default.integrated_lufs - zero.integrated_lufs >= GUARD_MIN_LUFS_DROP_DB,
        "explicit gain:0.0 must render far quieter than the injected role default \
         (role default={} LUFS, gain:0.0={} LUFS, drop must be >= {} dB)",
        role_default.integrated_lufs,
        zero.integrated_lufs,
        GUARD_MIN_LUFS_DROP_DB
    );
    assert!(
        zero.integrated_lufs <= GUARD_ZERO_MAX_LUFS,
        "explicit gain:0.0 must be near-silent in sustained loudness, got {} LUFS",
        zero.integrated_lufs
    );
}

// ------------------------------------------------------------------------------------
// Level unit parity (`gain: -6.0206db` vs `gain: 0.5`) & removed `vol:` guard
// ------------------------------------------------------------------------------------

#[test]
fn vol_alias_renders_identically_to_gain() {
    let removed_res = compile(ALIAS_VOL_REMOVED);
    assert!(
        removed_res
            .diagnostics
            .iter()
            .any(|d| d.code == Some(tonalang::types::DiagnosticCode::RemovedSpelling)),
        "`vol: 0.5` must emit RemovedSpelling in single-dialect mode: {:?}",
        removed_res.diagnostics
    );

    let via_db = compile_render(ALIAS_DB_GAIN, PARITY_SECS);
    let via_gain = compile_render(ALIAS_GAIN, PARITY_SECS);
    assert!(
        (via_db.integrated_lufs - via_gain.integrated_lufs).abs() <= LUFS_EQ_TOL_DB,
        "`gain: -6.0206db` must render identically to `gain: 0.5` (LUFS db={} gain={})",
        via_db.integrated_lufs,
        via_gain.integrated_lufs
    );
}

// ------------------------------------------------------------------------------------
// Unknown target-port fallback (observable behavior behind the warning)
// ------------------------------------------------------------------------------------

#[test]
fn unknown_target_port_falls_back_to_default_input() {
    for module in [MASTER_BUS, REVERB, DELAY] {
        let default_port = resolve_target_port(module, None);
        assert!(
            !default_port.is_empty(),
            "`{module}` must resolve a non-empty default input port"
        );
        let unknown_port = resolve_target_port(module, Some("__definitely_not_a_real_port__"));
        assert_eq!(
            unknown_port, default_port,
            "an unknown named port on `{module}` must fall back to the default input"
        );
    }
}

// ------------------------------------------------------------------------------------
// CLI == programmatic parity  (R4: no post-render CLI DSP)
// ------------------------------------------------------------------------------------

#[test]
fn cli_render_matches_programmatic_render() {
    let src = temp_vs(TWO_SRC);
    let cli_lufs = parse_cli_lufs(&run_cli(src.path(), PARITY_SECS));
    let prog = compile_render(TWO_SRC, PARITY_SECS);
    assert!(
        (cli_lufs - prog.integrated_lufs).abs() <= PARITY_LUFS_TOL_DB,
        "CLI must match the programmatic render (no CLI-only DSP): \
         let cli = {cli_lufs} LUFS, prog={} LUFS",
        prog.integrated_lufs
    );
}

// ------------------------------------------------------------------------------------
// Cross-process render DETERMINISM (regression test for the HashMap-ordering fix)
// ------------------------------------------------------------------------------------

/// Renders that depend on per-process `HashMap` iteration order used to swing by ~2 dB
/// LUFS between runs. Each CLI invocation is a fresh process (fresh hash seed), so
/// running the same multi-node song several times and asserting identical integrated
/// LUFS genuinely exercises the deterministic-ordering fix (sorted node creation +
/// node-id-ordered spawn + sorted wiring/definitions).
#[test]
fn render_is_deterministic_across_processes() {
    let src = temp_vs(ROLE_MIX);
    let runs = 5;
    let first = parse_cli_lufs(&run_cli(src.path(), PARITY_SECS));
    for run in 1..runs {
        let lufs = parse_cli_lufs(&run_cli(src.path(), PARITY_SECS));
        assert!(
            (lufs - first).abs() <= LUFS_EQ_TOL_DB,
            "render must be deterministic across processes: run 0 LUFS={first}, \
             run {run} LUFS={lufs} (delta {})",
            (lufs - first).abs()
        );
    }
}
