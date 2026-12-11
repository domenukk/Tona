//! `ML.70c` Round-50 Gate R regression suite covering `R50-F01` .. `R50-F05`:
//! - `R50-F01`: `Parser::can_parse_ident_or_member_call` enforces same-line `(` attachment
//!   (`self.peek().start.line == self.previous().end.line`), preventing a statement ending in
//!   `Expression::MemberAccess` (`b1 * 180hz + 40hz -> c1.lpf`) from swallowing a parenthesized
//!   expression `(a1 + b1) * 0.35 -> d2.drive` on the next line while preserving multiline
//!   dot-method chains (`a\n    .lpf(900hz)`).
//! - `R50-F02`: `Evaluator::connect_audio_nodes`, `connect_param_target_source_to_node`, and
//!   `connect_pipe_to_audio_port` resolve inline effect-chain entry stages so `a -> fx_bus`,
//!   `[a1, a2] -> fx_bus`, `a1 -> fx_bus` + `a2 -> fx_bus`, `a.chorus(0.2) -> b.reverb(mix: 0.15)`,
//!   and `space = Bus().compress(...).reverb(...)` route audio through the head FX stage rather
//!   than bypassing upstream stages, without walking backward across explicit standalone `->` pipes.
//! - `R50-F03`: `Adsr(...)` binds both named and positional arguments via `MODULE_ENVELOPE`
//!   (`Envelope`), materializes named `Envelope` graph nodes on assignment, and instantiates inline
//!   `Adsr(...)` modulators as `Envelope` instead of `Lfo`.
//! - `R50-F04`: `canonical_order::classify_item_group` only strips legacy declaration prefixes
//!   (`"let "`, `"const "`, `"synth "`, `"inst "`) when followed by an identifier, keeping
//!   keyword-named track declarations (`synth = PolySynth(...)`, `inst = Pluck(...)`) in
//!   `CanonicalGroup::TracksBusesReturns` above `mix {}`, `#sections`, `song {}`, and `live {}`.
//! - `R50-F05`: `LaneWorkspace` records Group-4 declaration slots (`Main` vs `Lane(track)`) in
//!   `explode_into_lane_files` and replays them in `join_lane_files` so interleaved non-lane FX/bus
//!   declarations (`fx_rev = Reverb(...)`) before later lane declarations (`vis = VideoOut(...)`)
//!   round-trip byte-for-byte across `explode` -> `join` and workspace mutations.

use audio_engine::{graph::NodeId, persistence::SerializedGraph};
use tonalang::{
    audio_engine_bridge::{compile_to_serialized_graph, resolve_canonical_module},
    compile, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
    lexer::Lexer,
    parser::Parser,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, Statement,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{
        add_lane, delete_lane, explode_into_lane_files, join_lane_files, rename_lane, reorder_lanes,
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const MAX_DFS_DEPTH: usize = 16;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const HALF_F32: f32 = 0.5;
const EXPECTED_ATTACK_25MS_S: f64 = 0.025;
const EXPECTED_ATTACK_35MS_S: f64 = 0.035;
const EXPECTED_ATTACK_45MS_S: f64 = 0.045;
const EXPECTED_DECAY_120MS_S: f64 = 0.12;
const EXPECTED_SUSTAIN_HALF: f64 = 0.5;
const EXPECTED_RELEASE_80MS_S: f64 = 0.08;
const PARAM_TOL: f64 = 1.0e-4;

fn compile_clean_str(src: &str) -> CompiledGraph {
    let res = compile(src);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} [{}] {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected clean compilation, got diagnostics: {issues:?}\nSource:\n{src}"
    );
    match res.graph {
        Some(g) => g,
        None => panic!("Expected CompiledGraph for:\n{src}"),
    }
}

fn render_stereo(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|x| x.is_finite()),
        "Non-finite audio sample rendered"
    );
    stereo
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_F32 * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

#[must_use]
fn max_stereo_diff(a: &(Vec<f32>, Vec<f32>), b: &(Vec<f32>, Vec<f32>)) -> f32 {
    assert_eq!(a.0.len(), b.0.len());
    assert_eq!(a.1.len(), b.1.len());
    a.0.iter()
        .zip(&b.0)
        .chain(a.1.iter().zip(&b.1))
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

#[must_use]
fn count_upstream_paths_dfs(sg: &SerializedGraph, src: NodeId, cur: NodeId, depth: usize) -> usize {
    if depth > MAX_DFS_DEPTH {
        return 0;
    }
    if cur == src {
        return 1;
    }
    sg.wires
        .iter()
        .filter(|w| w.target_node == cur)
        .map(|w| count_upstream_paths_dfs(sg, src, w.source_node, depth + 1))
        .sum()
}

#[must_use]
fn count_audio_in_paths(sg: &SerializedGraph, src: NodeId, tgt: NodeId) -> usize {
    sg.wires
        .iter()
        .filter(|w| w.target_node == tgt && (w.target_port == "in" || w.target_port == "in_audio"))
        .map(|w| count_upstream_paths_dfs(sg, src, w.source_node, 0))
        .sum()
}

#[must_use]
fn next_audio_stage_name(graph: &CompiledGraph, src: &str) -> Option<String> {
    graph
        .connections
        .iter()
        .find(|c| {
            c.source_id == src
                && !c.is_modulation
                && c.target_param.is_none()
                && !matches!(c.target_id.as_str(), "out" | "master")
        })
        .map(|c| c.target_id.clone())
}

#[must_use]
fn walk_audio_stages(graph: &CompiledGraph, root: &str, count: usize) -> Vec<String> {
    let mut stages = Vec::with_capacity(count);
    let mut cur = root.to_string();
    for _ in 0..count {
        let Some(nxt) = next_audio_stage_name(graph, &cur) else {
            panic!("Missing inline audio stage after `{cur}` starting from `{root}`");
        };
        cur.clone_from(&nxt);
        stages.push(nxt);
    }
    stages
}

fn assert_pcm_equivalent(label: &str, lhs_src: &str, rhs_src: &str) {
    let pcm_a = render_stereo(compile_clean_str(lhs_src), DETERMINISM_FRAMES_2048);
    let pcm_b = render_stereo(compile_clean_str(rhs_src), DETERMINISM_FRAMES_2048);
    assert!(
        stereo_rms(&pcm_a) > MIN_AUDIBLE_RMS,
        "`{label}` rendered silent PCM"
    );
    let diff = max_stereo_diff(&pcm_a, &pcm_b);
    assert!(
        diff <= PCM_EQUIV_TOL,
        "`{label}` PCM diverged vs reference: max_diff={diff:.6e}"
    );
}

#[test]
fn test_r50_f01_member_access_does_not_swallow_next_line_parenthesized_pipe() {
    let two_pipes = "b1 * 180hz + 40hz -> c1.lpf\n(a1 + b1) * 0.35 -> d2.drive\n";
    let tokens = match Lexer::new(two_pipes).tokenize() {
        Ok(t) => t,
        Err(err) => panic!("Tokenize failed: {err}"),
    };
    let mut parser = Parser::new(tokens);
    let prog = parser.parse();
    assert!(
        parser.diagnostics.is_empty(),
        "Unexpected parser diagnostics: {:?}",
        parser.diagnostics
    );
    assert_eq!(
        prog.body.len(),
        2,
        "Expected 2 independent PipeStatements across newline, got: {:?}",
        prog.body
    );
    assert!(
        prog.body
            .iter()
            .all(|s| matches!(s, Statement::PipeStatement { .. }))
    );

    let order_a = concat!(
        r#"bpm: 120
seed: 13
mastering: #raw
automix: off
"#,
        r#"a1 = Lfo(2hz, shape: #sine)
b1 = Lfo(4hz, shape: #triangle)
"#,
        r#"c1 = Saw(gain: -10db).lpf(cutoff: 900hz, res: 0.3)
d2 = Distortion(drv: 3.0, mix: 0.35)
"#,
        r#"b1 * 180hz + 40hz -> c1.lpf
(a1 + b1) * 0.35 -> d2.drive
c1 -> d2 -> out
"#,
        r#"#m 1bar {
    c1 [C3:1bar]
}
song {
    #m
}
"#,
    );
    let order_b = concat!(
        r#"bpm: 120
seed: 13
mastering: #raw
automix: off
"#,
        r#"a1 = Lfo(2hz, shape: #sine)
b1 = Lfo(4hz, shape: #triangle)
"#,
        r#"c1 = Saw(gain: -10db).lpf(cutoff: 900hz, res: 0.3)
d2 = Distortion(drv: 3.0, mix: 0.35)
"#,
        r#"(a1 + b1) * 0.35 -> d2.drive
b1 * 180hz + 40hz -> c1.lpf
c1 -> d2 -> out
"#,
        r#"#m 1bar {
    c1 [C3:1bar]
}
song {
    #m
}
"#,
    );
    assert_pcm_equivalent("newline_paren_pipe_order", order_a, order_b);

    let multiline_chain = concat!(
        r#"bpm: 120
seed: 5
mastering: #raw
automix: off
"#,
        "a = Saw(gain: -9db)\n",
        "a\n    .lpf(900hz)\n    .chorus(0.2)\n",
        r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#,
    );
    let singleline_chain = concat!(
        r#"bpm: 120
seed: 5
mastering: #raw
automix: off
"#,
        "a = Saw(gain: -9db).lpf(900hz).chorus(0.2)\n",
        r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#,
    );
    assert_pcm_equivalent(
        "multiline_dot_chain_preserved",
        multiline_chain,
        singleline_chain,
    );
}

#[test]
fn test_r50_f02_fx_chain_entry_resolution_and_standalone_pipe_isolation() {
    let fx_bus_src = concat!(
        r#"bpm: 120
seed: 11
mastering: #raw
automix: off
"#,
        "a = Saw(gain: -9db).lpf(900hz).chorus(0.2)\n",
        "fx_bus = Distortion(drv: 3.5, mix: 0.35).reverb(mix: 0.15)\n",
        "a -> fx_bus\n",
        r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#,
    );
    let fx_bus_ref = concat!(
        r#"bpm: 120
seed: 11
mastering: #raw
automix: off
"#,
        "a = Saw(gain: -9db).lpf(900hz).chorus(0.2)\n",
        r#"fx_dist = Distortion(drv: 3.5, mix: 0.35)
fx_rev = Reverb(mix: 0.15)
"#,
        "a -> fx_dist -> fx_rev\n",
        r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#,
    );
    assert_pcm_equivalent("single_source_fx_bus_chain", fx_bus_src, fx_bus_ref);

    let mixed_bar_raw = concat!(
        r#"bpm: 120
seed: 7
mastering: #raw
automix: off
"#,
        r#"w = Lfo(3hz, shape: #sine)
a = Saw(gain: -9db)
b = Distortion(drv: 4.0, mix: 0.35)
"#,
        r#"w * 0.4 |> b.drive
a |> Chorus(0.2) |> b |> Reverb(mix: 0.15) |> out
"#,
        r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#,
    );
    let mixed_bar_ref = concat!(
        r#"bpm: 120
seed: 7
mastering: #raw
automix: off
"#,
        r#"w = Lfo(3hz, shape: #sine)
a = Saw(gain: -9db).chorus(0.2)
"#,
        r#"b = Distortion(drv: 4.0, mix: 0.35)
rev_fx = Reverb(mix: 0.15)
"#,
        "w * 0.4 -> b.drive\na -> b -> rev_fx\n",
        r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#,
    );
    let mixed_fixed = tona_fmt_fix(mixed_bar_raw);
    assert_pcm_equivalent("mixed_bar_inline_named_chain", &mixed_fixed, mixed_bar_ref);

    let multi_src_seq = concat!(
        r#"bpm: 120
seed: 19
mastering: #raw
automix: off
"#,
        r#"a1 = Saw(gain: -10db).chorus(0.2)
a2 = Sine(gain: -10db)
"#,
        "fx_bus = Distortion(drv: 3.5, mix: 0.35).reverb(mix: 0.15)\n",
        r#"a1 -> fx_bus
a2 -> fx_bus
"#,
        r#"#m 1bar {
    a1 [C3:1bar]
    a2 [G3:1bar]
}
song {
    #m
}
"#,
    );
    let multi_src_arr = concat!(
        r#"bpm: 120
seed: 19
mastering: #raw
automix: off
"#,
        r#"a1 = Saw(gain: -10db).chorus(0.2)
a2 = Sine(gain: -10db)
"#,
        "fx_bus = Distortion(drv: 3.5, mix: 0.35).reverb(mix: 0.15)\n",
        "[a1, a2] -> fx_bus\n",
        r#"#m 1bar {
    a1 [C3:1bar]
    a2 [G3:1bar]
}
song {
    #m
}
"#,
    );
    let multi_src_ref = concat!(
        r#"bpm: 120
seed: 19
mastering: #raw
automix: off
"#,
        r#"a1 = Saw(gain: -10db).chorus(0.2)
a2 = Sine(gain: -10db)
"#,
        r#"fx_dist = Distortion(drv: 3.5, mix: 0.35)
fx_rev = Reverb(mix: 0.15)
"#,
        "[a1, a2] -> fx_dist -> fx_rev\n",
        r#"#m 1bar {
    a1 [C3:1bar]
    a2 [G3:1bar]
}
song {
    #m
}
"#,
    );
    assert_pcm_equivalent("multi_source_seq_fx_bus", multi_src_seq, multi_src_ref);
    assert_pcm_equivalent("multi_source_arr_fx_bus", multi_src_arr, multi_src_ref);

    let multiline_unfmt = concat!(
        r#"bpm: 120
seed: 11
mastering: #raw
automix: off
"#,
        r#"kick = Drum(#kick, gain: -6db)
a = Saw(gain: -9db)
"#,
        "fx_bus = Distortion(drv: 3.5, mix: 0.35).reverb(mix: 0.15)\n",
        r#"#m 1bar {
    kick [X _ _ _  X _ _ _]
    a [C3:1bar]
}
song {
    #m
}
"#,
        "a\n    .lpf(900hz)\n    .chorus(0.2)\na -> fx_bus\nkick.duck(a, amount: 0.6)\n",
    );
    let multiline_ref = concat!(
        r#"bpm: 120
seed: 11
mastering: #raw
automix: off
"#,
        r#"kick = Drum(#kick, gain: -6db)
a = Saw(gain: -9db).lpf(900hz).chorus(0.2)
"#,
        r#"fx_dist = Distortion(drv: 3.5, mix: 0.35)
fx_rev = Reverb(mix: 0.15)
"#,
        r#"a -> fx_dist -> fx_rev
kick.duck(a, amount: 0.6)
"#,
        r#"#m 1bar {
    kick [X _ _ _  X _ _ _]
    a [C3:1bar]
}
song {
    #m
}
"#,
    );
    let f1_multi = format_script(multiline_unfmt);
    assert_pcm_equivalent(
        "multiline_formatted_vs_explicit_4stage_ref",
        &f1_multi,
        multiline_ref,
    );

    // Standalone `sat -> rev` followed by `a2 -> rev` must NOT route `a2` into `sat`:
    let standalone_iso = concat!(
        r#"bpm: 120
seed: 23
mastering: #raw
automix: off
"#,
        r#"a1 = Saw(gain: -10db)
a2 = Sine(gain: -10db)
"#,
        r#"sat = Distortion(drv: 4.0, mix: 0.5)
rev = Reverb(mix: 0.2)
"#,
        r#"a1 -> sat -> rev
a2 -> rev
"#,
        r#"#m 1bar {
    a1 [C3:1bar]
    a2 [E3:1bar]
}
song {
    #m
}
"#,
    );
    let g_iso = compile_clean_str(standalone_iso);
    let (sg_iso, ids_iso) = compile_to_serialized_graph(&g_iso);
    let a2_id = ids_iso["a2"];
    let sat_id = ids_iso["sat"];
    let rev_id = ids_iso["rev"];
    assert_eq!(count_audio_in_paths(&sg_iso, a2_id, sat_id), 0);
    assert_eq!(count_audio_in_paths(&sg_iso, a2_id, rev_id), 1);
}

#[test]
fn test_r50_f03_adsr_named_and_positional_envelope_materialization() {
    let adsr_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "adsr_m = Adsr(attack: 45ms, decay: 120ms, sustain: 0.5, release: 80ms)\n",
        "adsr_pos = Adsr(25ms, 90ms, 0.6, 110ms)\n",
        "t = Saw(gain: -8db).hpf(120hz).lpf(900hz).bpf(1.4khz).notch(3khz)\n",
        "adsr_m * 500hz -> t.notch\n",
        "adsr_pos * 200hz -> t.bpf\n",
        "Adsr(attack: 35ms, decay: 80ms, sustain: 0.4, release: 60ms) * 150hz -> t.lpf\n",
        r#"#s 1bar {
    t [C3:1bar]
}
song {
    #s
}
"#,
    );
    let graph = compile_clean_str(adsr_src);
    let stages = walk_audio_stages(&graph, "t", 4);
    let st_lp = &stages[1];
    let st_bp = &stages[2];
    let st_nt = &stages[3];

    let Some(nt_conn) = graph
        .connections
        .iter()
        .find(|c| c.target_id == *st_nt && c.is_modulation)
    else {
        panic!("Missing `adsr_m * 500hz -> t.notch` modulation connection");
    };
    assert_eq!(nt_conn.source_id, "adsr_m");
    let Some(adsr_cfg) = graph.nodes.get("adsr_m") else {
        panic!("Expected materialized `adsr_m` node in CompiledGraph");
    };
    assert_eq!(resolve_canonical_module(&adsr_cfg.module_type), "Envelope");
    for (param, expected) in [
        ("attack", EXPECTED_ATTACK_45MS_S),
        ("decay", EXPECTED_DECAY_120MS_S),
        ("sustain", EXPECTED_SUSTAIN_HALF),
        ("release", EXPECTED_RELEASE_80MS_S),
    ] {
        let got = adsr_cfg
            .params
            .get(param)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(-1.0);
        assert!(
            (got - expected).abs() <= PARAM_TOL,
            "Expected adsr_m.{param}={expected}, got {got}"
        );
    }

    let Some(bp_conn) = graph
        .connections
        .iter()
        .find(|c| c.target_id == *st_bp && c.is_modulation)
    else {
        panic!("Missing `adsr_pos * 200hz -> t.bpf` modulation connection");
    };
    assert_eq!(bp_conn.source_id, "adsr_pos");
    let pos_cfg = &graph.nodes["adsr_pos"];
    assert_eq!(resolve_canonical_module(&pos_cfg.module_type), "Envelope");
    let pos_att = pos_cfg
        .params
        .get("attack")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);
    assert!((pos_att - EXPECTED_ATTACK_25MS_S).abs() <= PARAM_TOL);

    let Some(lp_conn) = graph
        .connections
        .iter()
        .find(|c| c.target_id == *st_lp && c.is_modulation)
    else {
        panic!("Missing inline `Adsr(...) * 150hz -> t.lpf` modulation connection");
    };
    let inline_cfg = &graph.nodes[&lp_conn.source_id];
    assert_eq!(
        resolve_canonical_module(&inline_cfg.module_type),
        "Envelope"
    );
    let inline_att = inline_cfg
        .params
        .get("attack")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);
    assert!((inline_att - EXPECTED_ATTACK_35MS_S).abs() <= PARAM_TOL);
}

#[test]
fn test_r50_f04_canonical_order_preserves_synth_and_inst_track_declarations() {
    let raw = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
w = Lfo(2hz)
"#,
        "synth = PolySynth(#pad, cutoff: 900hz, gain: -9db)\n",
        "inst = Pluck(cutoff: 1200hz, gain: -9db)\n",
        "fx_rev = Reverb(mix: 0.15)\n",
        r#"#m 1bar {
    synth [C4:1bar]
    inst [E4:1bar]
}
"#,
        r#"song {
    #m
}
"#,
        "w * 150hz -> synth.cutoff\n",
        "inst -> fx_rev\n",
    );
    let formatted = tona_fmt(raw);
    assert_eq!(tona_fmt(&formatted), formatted);
    assert_eq!(format_script(&formatted), formatted);

    let syn_line = formatted
        .lines()
        .position(|l| l.trim_start().starts_with("synth ") && l.contains('='));
    let inst_line = formatted
        .lines()
        .position(|l| l.trim_start().starts_with("inst ") && l.contains('='));
    let route_line = formatted
        .lines()
        .position(|l| l.trim_start().starts_with("w * 150hz -> synth.cutoff"));
    let sec_line = formatted
        .lines()
        .position(|l| l.trim_start().starts_with("#m "));
    let song_line = formatted
        .lines()
        .position(|l| l.trim_start().starts_with("song {"));
    let (Some(p_syn), Some(p_inst), Some(p_route), Some(p_sec), Some(p_song)) =
        (syn_line, inst_line, route_line, sec_line, song_line)
    else {
        panic!("Missing expected lines in formatted script:\n{formatted}");
    };
    assert!(
        p_syn < p_route && p_inst < p_route && p_route < p_sec && p_sec < p_song,
        "Expected `synth`/`inst` in TracksBusesReturns before Routing/Sections/Song:\n{formatted}"
    );

    let graph = compile_clean_str(&formatted);
    assert!(
        graph
            .connections
            .iter()
            .any(|c| c.source_id == "w" && c.is_modulation),
        "Expected `w * 150hz -> synth.cutoff` modulation cable to bind cleanly"
    );
}

#[test]
fn test_r50_f05_lane_workspace_interleaved_group4_declarations_roundtrip() {
    let orig = tona_fmt(concat!(
        r#"bpm: 120
mastering: #raw
automix: off

mod = Lfo(2hz, shape: #sine)

"#,
        "plugin = Pluck(cutoff: 1300hz, gain: -9db).lpf(900hz, res: 0.3)\n",
        "synth = PolySynth(#pad, cutoff: 1200hz, gain: -11db)\n",
        "a = Saw(cutoff: 1000hz, gain: -9db)\n",
        "fx_rev = Reverb(mix: 0.15)\n",
        "vis = VideoOut(#neon_tunnel, theme: #cyberpunk, bloom: 0.5)\n",
        "a > fx_rev\n\n",
        "mod * 140hz -> plugin.lpf\n\n",
        r#"mix {
    plugin -5db
    synth -7db
    a -6db
}

"#,
        r#"#intro 1bar {
    plugin [E4:1bar]
    synth [C4:1bar]
    a [C3:1bar]
    vis.scene = #neon_tunnel
}

"#,
        r#"song {
    #intro
}
"#,
    ));
    let ws0 = match explode_into_lane_files(&orig) {
        Ok(ws) => ws,
        Err(err) => panic!("explode_into_lane_files failed: {err}"),
    };
    let lane_names: Vec<&str> = ws0.lanes.iter().map(|l| l.track.as_str()).collect();
    assert_eq!(lane_names, ["plugin", "synth", "a", "vis"]);

    let rejoined = join_lane_files(&ws0);
    assert_eq!(
        rejoined, orig,
        "Expected lossless byte-for-byte round-trip for interleaved Group-4 declarations"
    );

    let ws_added = match add_lane(&ws0, "lead_x", "Lead(cutoff: 1100hz, gain: -10db)") {
        Ok(w) => w,
        Err(err) => panic!("add_lane failed: {err}"),
    };
    let joined_added = join_lane_files(&ws_added);
    assert_eq!(format_script(&joined_added), joined_added);
    assert!(joined_added.contains("lead_x = Lead("));
    let g_added = compile_clean_str(&joined_added);
    assert!(g_added.nodes.contains_key("lead_x"));

    let rev_order: Vec<String> = ws_added
        .lanes
        .iter()
        .rev()
        .map(|l| l.track.clone())
        .collect();
    let ws_mut = reorder_lanes(&ws_added, &rev_order)
        .and_then(|w| rename_lane(&w, "lead_x", "lead_y"))
        .and_then(|w| delete_lane(&w, "plugin"));
    let ws_done = match ws_mut {
        Ok(w) => w,
        Err(err) => panic!("workspace mutation chain failed: {err}"),
    };
    let joined_done = join_lane_files(&ws_done);
    assert_eq!(format_script(&joined_done), joined_done);
    let done_res = compile(&joined_done);
    let unexpected: Vec<String> = done_res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING
                    && !d.message.contains("W011:")
                    && d.code != Some(tonalang::types::DiagnosticCode::UnusedModulator))
        })
        .map(|d| format!("L{}:C{} [{}] {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        unexpected.is_empty(),
        "Unexpected diagnostics after deleting plugin lane: {unexpected:?}\nSource:\n{joined_done}"
    );
    let g_done = done_res.graph.expect("compiled graph after delete_lane");
    assert!(g_done.nodes.contains_key("lead_y"));
}
