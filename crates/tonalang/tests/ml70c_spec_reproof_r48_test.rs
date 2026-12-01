//! `ML.70c` Round-48 Gate R regression suite covering `R48-F01` .. `R48-F05` + `Audio(...)` parity:
//! - `R48-F01a`: `Sample(...)` (`MODULE_SAMPLER`) tracks with explicit inline filter stages
//!   (`.lpf`, `.hpf`, `.bpf`, `.notch`) route external LFO modulation, `#section` ramps,
//!   `song {}` lanes, `macro` bindings, and `CompiledGraph::param_at_beat` onto the inline
//!   filter stage instead of `Sampler`'s unused internal `cutoff`/`resonance` ports.
//! - `R48-F01b`: Full parity on `Audio("loop.wav")` (`MODULE_SAMPLER` clip tracks) with inline
//!   `.hpf(...)`, `.bpf(...)`, `.notch(...)`, and `.lpf(...)` stages across LFO wires, track
//!   clones, `param_at_beat`, `#section` ramps, `song {}` lanes, and `macro` controls.
//! - `R48-F02`: `promote_lowpass_node_to_ladder` seeds default `"drive": 0.0` so promoted
//!   `.lpf(...)` stages initialize `LadderFilterNode.drive == 1.0` (`UNITY_LADDER_DRIVE`) and
//!   restore unlocked steps after `(drv: ...)` step locks to `1.0` instead of `0.0`.
//! - `R48-F03`: `tona_fmt_fix` / `fix_deprecated_syntax` strips `-> out` / `-> master` without
//!   slicing `->` into a dangling trailing `'-'` and preserves standalone `a -> out`.
//! - `R48-F04`: `tona_fmt_fix` preserves valid bindings whose LHS identifier is `fx`, `synth`,
//!   `inst`, `instrument`, `effect`, `filter`, `sample`, or `mod`, while still upgrading legacy
//!   `fx name = ...` / `synth name: ...` declarations.
//! - `R48-F05`: `LaneWorkspace` (`explode_into_lane_files`, `add_lane`, `rename_lane`,
//!   `delete_lane`, `join_lane_files`) handles keyword-tokenized track identifiers (`smp`,
//!   `syn`, `filt`, `fx`, `eff`) consistently across workspace mutations and compilation.

use std::path::{Path, PathBuf};

use audio_engine::{graph::NodeId, persistence::SerializedGraph};
use tonalang::{
    audio_engine_bridge::{
        compile_to_serialized_graph, resolve_canonical_module, scale_ladder_filter_drive,
    },
    compile, compile_file, format_script,
    formatter::{fix::fix_deprecated_syntax, tona_fmt, tona_fmt_fix},
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{
        LaneWorkspace, LaneWorkspaceError, add_lane, delete_lane, explode_into_lane_files,
        join_lane_files, rename_lane,
    },
};

const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const FRAMES_EIGHTH_BEAT_48K: usize = 3_000;
const FRAMES_HALF_BEAT_48K: usize = 12_000;
const FRAMES_ONE_BEAT_48K: usize = 24_000;
const FRAMES_TWO_BEATS_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_48K: usize = 96_000;
const DETERMINISM_FRAMES_2048: usize = 2_048;

const MAX_DFS_DEPTH: usize = 16;

const WAV_TONE_LOW_HZ: f32 = 120.0;
const WAV_TONE_MID_HZ: f32 = 1_000.0;
const WAV_TONE_HIGH_HZ: f32 = 4_000.0;
const WAV_MULTITONE_AMP_I16: f32 = 2_000.0;
const WAV_RIFF_EXTRA_BYTES: u32 = 36;
const WAV_FMT_PCM_CHUNK: u32 = 16;
const WAV_PCM_FORMAT: u16 = 1;
const WAV_STEREO_CHANNELS: u16 = 2;
const WAV_BLOCK_ALIGN_STEREO_I16: u16 = 4;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_HEADER_BYTES: usize = 44;

const SENTINEL_MISSING_F32: f32 = -999.0;
const SENTINEL_MISSING_F64: f64 = -999.0;
const SCALE_TOL: f32 = 0.06;
const FREQ_ABS_TOL: f32 = 35.0;
const QUERY_MATCH_TOL: f64 = 0.03;
const QUERY_FREQ_TOL: f64 = 15.0;
const PCM_EQUIV_TOL: f32 = 1.0e-6;

const BEAT_0_5: f64 = 0.5;
const BEAT_1_5: f64 = 1.5;

const CLONE_CUTOFF_500_F64: f64 = 500.0;
const CLONE_RES_06_F64: f64 = 0.6;
const RAMP_CUTOFF_AT_1_5B_HZ: f32 = 365.71;
const LANE_CUTOFF_AT_2_0B_HZ: f32 = 600.0;
const MACRO_INIT_CUTOFF_600_HZ: f32 = 600.0;
const MACRO_LIVE_KNOB_075: f32 = 0.75;
const MACRO_LIVE_CUTOFF_900_HZ: f32 = 900.0;

const LOCK_DRV_45_F32: f32 = 4.5;
const ZERO_DRIVE_F64: f64 = 0.0;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(sub: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tona_ml70c_r48_{}_{sub}", std::process::id()));
        if path.exists()
            && let Err(err) = std::fs::remove_dir_all(&path)
        {
            panic!("Failed to clean temp dir `{}`: {err}", path.display());
        }
        if let Err(err) = std::fs::create_dir_all(&path) {
            panic!("Failed to create temp dir `{}`: {err}", path.display());
        }
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.path.exists()
            && let Err(err) = std::fs::remove_dir_all(&self.path)
        {
            eprintln!("TempDirGuard cleanup `{}`: {err}", self.path.display());
        }
    }
}

fn write_stereo_multitone_wav(path: &Path, frames: usize) {
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        panic!("Failed to mkdir `{}`: {err}", parent.display());
    }
    let data_bytes = (frames * usize::from(WAV_BLOCK_ALIGN_STEREO_I16)) as u32;
    let mut bytes = Vec::with_capacity(WAV_HEADER_BYTES + data_bytes as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(WAV_RIFF_EXTRA_BYTES + data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&WAV_FMT_PCM_CHUNK.to_le_bytes());
    bytes.extend_from_slice(&WAV_PCM_FORMAT.to_le_bytes());
    bytes.extend_from_slice(&WAV_STEREO_CHANNELS.to_le_bytes());
    bytes.extend_from_slice(&WAV_SR_48K.to_le_bytes());
    bytes.extend_from_slice(&(WAV_SR_48K * u32::from(WAV_BLOCK_ALIGN_STEREO_I16)).to_le_bytes());
    bytes.extend_from_slice(&WAV_BLOCK_ALIGN_STEREO_I16.to_le_bytes());
    bytes.extend_from_slice(&WAV_BITS_PER_SAMPLE_16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for idx in 0..frames {
        let t = (idx as f32) * core::f32::consts::TAU / SR_48K;
        let sample = (((t * WAV_TONE_LOW_HZ).sin()
            + (t * WAV_TONE_MID_HZ).sin()
            + (t * WAV_TONE_HIGH_HZ).sin())
            * WAV_MULTITONE_AMP_I16) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    if let Err(err) = std::fs::write(path, bytes) {
        panic!("Failed to write WAV `{}`: {err}", path.display());
    }
}

fn write_vs(path: &Path, src: &str) {
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        panic!("Failed to mkdir `{}`: {err}", parent.display());
    }
    if let Err(err) = std::fs::write(path, src) {
        panic!("Failed to write `{}`: {err}", path.display());
    }
}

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

fn compile_clean_file(path: &Path) -> CompiledGraph {
    let res = compile_file(path);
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
        "Expected clean file compilation for `{}`, got: {issues:?}",
        path.display()
    );
    match res.graph {
        Some(g) => g,
        None => panic!("Expected CompiledGraph for `{}`", path.display()),
    }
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
fn count_mod_paths_to_port(sg: &SerializedGraph, src: NodeId, tgt: NodeId, port: &str) -> usize {
    sg.wires
        .iter()
        .filter(|w| w.target_node == tgt && w.target_port == port)
        .map(|w| count_upstream_paths_dfs(sg, src, w.source_node, 0))
        .sum()
}

#[must_use]
fn next_audio_stage_name(g: &CompiledGraph, src: &str) -> String {
    g.connections
        .iter()
        .find(|c| {
            c.source_id == src
                && !c.is_modulation
                && c.target_param.is_none()
                && !matches!(c.target_id.as_str(), "out" | "master")
        })
        .map_or_else(
            || panic!("Expected downstream inline audio stage after `{src}`"),
            |c| c.target_id.clone(),
        )
}

#[must_use]
fn read_live_param(rt: &AudioRuntime, node_name: &str, param_name: &str) -> f32 {
    let Some(&node_id) = rt.name_to_node_id.get(node_name) else {
        return SENTINEL_MISSING_F32;
    };
    let Some(&dense_idx) = rt.context.state.node_id_to_dense.get(&node_id) else {
        return SENTINEL_MISSING_F32;
    };
    let Some(Some(node)) = rt.context.state.nodes.get(dense_idx) else {
        return SENTINEL_MISSING_F32;
    };
    node.get_parameter(param_name)
        .and_then(|v| v.as_control())
        .unwrap_or(SENTINEL_MISSING_F32)
}

#[must_use]
fn max_stereo_diff(a: &(Vec<f32>, Vec<f32>), b: &(Vec<f32>, Vec<f32>)) -> f32 {
    if a.0.len() != b.0.len() || a.1.len() != b.1.len() {
        return f32::INFINITY;
    }
    a.0.iter()
        .zip(&b.0)
        .chain(a.1.iter().zip(&b.1))
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

fn assert_sampler_family_inline_filter_routing(
    dir: &Path,
    ctor_expr: &str,
    play_pattern: &str,
    tag: &str,
    stage_call: &str,
    exp_mod: &str,
) {
    let vp = dir.join(format!("{tag}.tona"));
    let src = format!(
        concat!(
            "bpm: 120\nmastering: #raw\nautomix: off\n",
            "macro mac_up = 0.5 {{ t_mu.cutoff: 200hz..1800hz }}\n",
            "w = Lfo(3hz, shape: #sine)\n",
            "t1 = {ctor}.{stage}\nw * 120hz -> t1.cutoff\nt2 = t1(cutoff: 500hz, res: 0.6)\n",
            "t_rm = {ctor}.{stage}\nt_ln = {ctor}.{stage}\n",
            "t_mu = {ctor}.{stage}\nt_md = {ctor}.{stage}\n",
            "macro mac_dn = 0.5 {{ t_md.cutoff: 200hz..1800hz }}\n",
            "#s 1bar {{\n",
            "    t1 {pat} ; t2 {pat} ; t_rm {pat} ; t_ln {pat} ; t_mu {pat} ; t_md {pat}\n",
            "    t_rm.cutoff 200hz -> 1000hz #lin over 1bar\n",
            "}}\n",
            "song {{\n    #s\n    t_ln.cutoff 1: 200hz 2: 1800hz #lin\n}}\n",
        ),
        ctor = ctor_expr,
        stage = stage_call,
        pat = play_pattern,
    );
    write_vs(&vp, &src);
    let g = compile_clean_file(&vp);
    let st_1 = next_audio_stage_name(&g, "t1");
    let st_2 = next_audio_stage_name(&g, "t2");
    let st_rm = next_audio_stage_name(&g, "t_rm");
    let st_ln = next_audio_stage_name(&g, "t_ln");
    let st_mu = next_audio_stage_name(&g, "t_mu");
    let st_md = next_audio_stage_name(&g, "t_md");
    for st_nm in [&st_1, &st_2, &st_rm, &st_ln, &st_mu, &st_md] {
        let canon = g
            .nodes
            .get(st_nm)
            .map_or_else(String::new, |n| resolve_canonical_module(&n.module_type));
        assert_eq!(canon, exp_mod, "`{tag}` stage `{st_nm}` module mismatch");
    }

    let (sg, ids) = compile_to_serialized_graph(&g);
    let w_id = ids
        .get("w")
        .copied()
        .unwrap_or_else(|| panic!("Missing `w`"));
    let id_1 = ids
        .get(&st_1)
        .copied()
        .unwrap_or_else(|| panic!("Missing `{st_1}`"));
    let id_2 = ids
        .get(&st_2)
        .copied()
        .unwrap_or_else(|| panic!("Missing `{st_2}`"));
    assert_eq!(
        count_mod_paths_to_port(&sg, w_id, id_1, "cutoff"),
        1,
        "`{tag}` `t1` missing LFO wire to inline stage `{st_1}.cutoff`"
    );
    assert_eq!(
        count_mod_paths_to_port(&sg, w_id, id_2, "cutoff"),
        0,
        "`{tag}` clone `t2` must clear inherited LFO wire on `{st_2}.cutoff`"
    );

    let pq_c = g
        .param_at_beat("t2", "cutoff", BEAT_0_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    let pq_r = g
        .param_at_beat("t2", "res", BEAT_0_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (pq_c - CLONE_CUTOFF_500_F64).abs() <= QUERY_FREQ_TOL
            && (pq_r - CLONE_RES_06_F64).abs() <= QUERY_MATCH_TOL,
        "`{tag}` clone `t2` param_at_beat expected (500.0, 0.60), got ({pq_c:.1}, {pq_r:.3})"
    );

    verify_inline_filter_runtime_sweeps_and_macros(g, tag, &st_rm, &st_ln, &st_mu, &st_md);
}

fn verify_inline_filter_runtime_sweeps_and_macros(
    g: CompiledGraph,
    tag: &str,
    st_rm: &str,
    st_ln: &str,
    st_mu: &str,
    st_md: &str,
) {
    let pq_rm = g
        .param_at_beat("t_rm", "cutoff", BEAT_1_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (pq_rm - f64::from(RAMP_CUTOFF_AT_1_5B_HZ)).abs() <= QUERY_FREQ_TOL,
        "`{tag}` `t_rm` param_at_beat @1.5b expected ~365.7Hz, got {pq_rm:.1}"
    );
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    for (lbl, st_m) in [("mac_up", st_mu), ("mac_dn", st_md)] {
        let init_c = read_live_param(&rt, st_m, "cutoff");
        assert!(
            (init_c - MACRO_INIT_CUTOFF_600_HZ).abs() <= FREQ_ABS_TOL,
            "`{tag}` `{lbl}` initial cutoff on `{st_m}` expected 600.0Hz, got {init_c:.1}"
        );
    }
    assert_eq!(
        rt.process_block(FRAMES_ONE_BEAT_48K).0.len(),
        FRAMES_ONE_BEAT_48K
    );
    let rm_c = read_live_param(&rt, st_rm, "cutoff");
    assert!(
        (rm_c - RAMP_CUTOFF_AT_1_5B_HZ).abs() <= FREQ_ABS_TOL,
        "`{tag}` `t_rm.cutoff` ramp @1.5b expected ~365.7Hz on `{st_rm}`, got {rm_c:.1}"
    );
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    let ln_c = read_live_param(&rt, st_ln, "cutoff");
    assert!(
        (ln_c - LANE_CUTOFF_AT_2_0B_HZ).abs() <= FREQ_ABS_TOL,
        "`{tag}` `t_ln.cutoff` song lane @2.0b expected ~600.0Hz on `{st_ln}`, got {ln_c:.1}"
    );
    rt.update_parameter_live("mac_up", "", MACRO_LIVE_KNOB_075);
    rt.update_parameter_live("mac_dn", "", MACRO_LIVE_KNOB_075);
    assert_eq!(
        rt.process_block(FRAMES_EIGHTH_BEAT_48K).0.len(),
        FRAMES_EIGHTH_BEAT_48K
    );
    for (lbl, st_m) in [("mac_up", st_mu), ("mac_dn", st_md)] {
        let live_c = read_live_param(&rt, st_m, "cutoff");
        assert!(
            (live_c - (MACRO_LIVE_CUTOFF_900_HZ + 140.0)).abs() <= 160.0
                && live_c > MACRO_INIT_CUTOFF_600_HZ + 200.0,
            "`{tag}` `{lbl}` live(0.75) cutoff on `{st_m}` failed to advance: got {live_c:.1}"
        );
    }
}

#[test]
fn test_r48_f01a_sample_inline_filter_stages_route_lfo_automation_macro_and_param_at_beat() {
    let guard = TempDirGuard::new("f01a_sample_inline_filters");
    write_stereo_multitone_wav(&guard.path.join("audio/hit.wav"), FRAMES_FOUR_BEATS_48K);
    for (tag, stage_call, exp_mod) in [
        ("sample_lpf", "lpf(cutoff: 800hz, res: 0.3)", "LowPass"),
        ("sample_hpf", "hpf(cutoff: 200hz, res: 0.3)", "HighPass"),
        ("sample_bpf", "bpf(cutoff: 1.2khz, res: 0.4)", "ZdfFilter"),
        ("sample_notch", "notch(cutoff: 1khz, res: 0.3)", "ZdfFilter"),
    ] {
        assert_sampler_family_inline_filter_routing(
            &guard.path,
            "Sample(\"hit.wav\", gain: -7db)",
            "[C4:1bar]",
            tag,
            stage_call,
            exp_mod,
        );
    }
}

#[test]
fn test_r48_f01b_audio_inline_filter_stages_parity_hpf_bpf_notch_and_lpf() {
    let guard = TempDirGuard::new("f01b_audio_inline_filters");
    write_stereo_multitone_wav(&guard.path.join("audio/loop.wav"), FRAMES_FOUR_BEATS_48K);
    for (tag, stage_call, exp_mod) in [
        ("audio_hpf", "hpf(cutoff: 200hz, res: 0.3)", "HighPass"),
        ("audio_bpf", "bpf(cutoff: 1.2khz, res: 0.4)", "ZdfFilter"),
        ("audio_notch", "notch(cutoff: 1khz, res: 0.3)", "ZdfFilter"),
        ("audio_lpf", "lpf(cutoff: 800hz, res: 0.3)", "LowPass"),
    ] {
        assert_sampler_family_inline_filter_routing(
            &guard.path,
            "Audio(\"loop.wav\", gain: -7db)",
            "\"loop.wav\"",
            tag,
            stage_call,
            exp_mod,
        );
    }
}

#[test]
fn test_r48_f02_promoted_lowpass_to_ladder_seeds_unity_drive_and_restores_step_locks() {
    let guard = TempDirGuard::new("f02_promoted_ladder_unity_drive");
    write_stereo_multitone_wav(&guard.path.join("audio/hit.wav"), FRAMES_FOUR_BEATS_48K);
    let vp = guard.path.join("f02_restore.tona");
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "w = Lfo(3hz, shape: #sine)\n",
        "n_unprom = Noise(#pink, gain: -6db).lpf(cutoff: 900hz, res: 0.3)\n",
        "n_explicit = Noise(#pink, gain: -6db).lpf(cutoff: 900hz, res: 0.3, drv: 0.0)\n",
        "s_unprom = Sample(\"hit.wav\", gain: -6db).lpf(cutoff: 900hz, res: 0.3)\n",
        "n_mod_zero = Noise(#pink, gain: -6db).lpf(cutoff: 900hz, res: 0.3)\n",
        "w * 0.0 -> n_mod_zero.drv\n",
        "#s 1bar {\n",
        "    n_unprom [C4:1beat(drv: 4.5) E4:3beats]\n",
        "    n_explicit [C4:1beat(drv: 4.5) E4:3beats]\n",
        "    s_unprom [C4:1beat(drv: 4.5) E4:3beats]\n",
        "    n_mod_zero [C4:1bar]\n",
        "}\n",
        "song { #s }\n",
    );
    write_vs(&vp, src);
    let g = compile_clean_file(&vp);
    let st_nu = next_audio_stage_name(&g, "n_unprom");
    let st_ne = next_audio_stage_name(&g, "n_explicit");
    let st_su = next_audio_stage_name(&g, "s_unprom");
    let st_mz = next_audio_stage_name(&g, "n_mod_zero");

    for stem in ["n_unprom", "n_explicit", "s_unprom", "n_mod_zero"] {
        let pq = g
            .param_at_beat(stem, "drv", BEAT_1_5)
            .unwrap_or(SENTINEL_MISSING_F64);
        assert!(
            (pq - ZERO_DRIVE_F64).abs() <= QUERY_MATCH_TOL,
            "`{stem}` param_at_beat(\"drv\", 1.5) expected 0.0, got {pq:.4}"
        );
    }

    let exp_unity_drive = scale_ladder_filter_drive(ZERO_DRIVE_F64) as f32;
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    for st_nm in [&st_nu, &st_ne, &st_su] {
        let locked_drv = read_live_param(&rt, st_nm, "drive");
        assert!(
            (locked_drv - LOCK_DRV_45_F32).abs() <= SCALE_TOL,
            "Locked step @0.5b on `{st_nm}` expected drive=4.5, got {locked_drv:.4}"
        );
    }
    let mz_drv = read_live_param(&rt, &st_mz, "drive");
    assert!(
        (mz_drv - exp_unity_drive).abs() <= SCALE_TOL,
        "Promoted `n_mod_zero` baseline drive expected unity {exp_unity_drive:.3}, got {mz_drv:.4}"
    );

    assert_eq!(
        rt.process_block(FRAMES_ONE_BEAT_48K).0.len(),
        FRAMES_ONE_BEAT_48K
    );
    for st_nm in [&st_nu, &st_ne, &st_su] {
        let restored_drv = read_live_param(&rt, st_nm, "drive");
        assert!(
            (restored_drv - exp_unity_drive).abs() <= SCALE_TOL,
            "Step-lock restore @1.5b on `{st_nm}` expected unity drive={exp_unity_drive:.3}, got {restored_drv:.4}"
        );
    }
}

#[test]
fn test_r48_f03_tona_fmt_fix_preserves_arrow_pipes_and_standalone_terminal_hops() {
    for (label, pipe_block) in [
        ("a_arrow_out", "a -> out"),
        ("a_arrow_master", "a -> master"),
        ("a_sat_arrow_out", "a -> sat -> out"),
        ("a_sat_arrow_out_nospace", "a -> sat ->out"),
        ("a_sat_arrow_master", "a -> sat -> master"),
        ("a_sat_arrow_master_comment", "a -> sat -> master // bus"),
        ("a_gt_sat_gt_out", "a > sat > out"),
        (
            "multiline_plus_arrow",
            "a\n    .chorus(0.2)\n    .reverb(mix: 0.15)\na -> sat -> out",
        ),
    ] {
        let raw = format!(
            "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\nsat = Distortion(drv: 4.0, mix: 0.35)\n{pipe_block}\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
        );
        let legacy_fixed = fix_deprecated_syntax(&raw);
        let fixed_fmt = tona_fmt_fix(&raw);
        assert!(
            !legacy_fixed.lines().any(|ln| ln.trim_end().ends_with(" -")),
            "`fix_deprecated_syntax` left dangling `-` on `{label}`:\n{legacy_fixed}"
        );
        if label == "a_arrow_out" {
            assert!(
                legacy_fixed.contains("a -> out") || legacy_fixed.contains("a > out"),
                "`fix_deprecated_syntax` stripped standalone `a -> out`:\n{legacy_fixed}"
            );
        }
        assert!(
            !fixed_fmt.lines().any(|ln| ln.trim_end().ends_with(" -")),
            "`tona_fmt_fix` left dangling `-` on `{label}`:\n{fixed_fmt}"
        );
        assert_eq!(
            format_script(&fixed_fmt),
            fixed_fmt,
            "`tona_fmt_fix` must be idempotent under `format_script` on `{label}`"
        );
        let g_raw = compile_clean_str(&raw);
        let g_fix = compile_clean_str(&fixed_fmt);
        let mut rt_raw = AudioRuntime::new(SR_48K);
        rt_raw.load_graph(g_raw, false);
        rt_raw.play();
        let pcm_raw = rt_raw.process_block(DETERMINISM_FRAMES_2048);
        let mut rt_fix = AudioRuntime::new(SR_48K);
        rt_fix.load_graph(g_fix, false);
        rt_fix.play();
        let pcm_fix = rt_fix.process_block(DETERMINISM_FRAMES_2048);
        let diff = max_stereo_diff(&pcm_raw, &pcm_fix);
        assert!(
            diff <= PCM_EQUIV_TOL,
            "`tona_fmt_fix` changed rendered PCM on `{label}`: max_diff={diff:.6e}"
        );
    }
}

#[test]
fn test_r48_f04_tona_fmt_fix_preserves_keyword_named_lhs_bindings_while_upgrading_legacy_decls() {
    let guard = TempDirGuard::new("f04_keyword_lhs_bindings");
    write_stereo_multitone_wav(&guard.path.join("audio/hit.wav"), FRAMES_TWO_BEATS_48K);
    let valid_kw_lhs = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "mod = Lfo(2hz, shape: #sine)\n",
        "synth = PolySynth(cutoff: 900hz, gain: -9db)\n",
        "inst = Pluck(cutoff: 1200hz, gain: -9db)\n",
        "instrument = Lead(cutoff: 1100hz, gain: -9db)\n",
        "sample = Sample(\"hit.wav\", gain: -9db)\n",
        "filter = LadderFilter(cutoff: 1400hz, res: 0.3, drv: 1.5)\n",
        "fx = Distortion(drv: 4.0, mix: 0.35)\n",
        "effect = Reverb(mix: 0.2)\n",
        "mod * 150hz -> synth.cutoff\n",
        "synth > filter > fx > effect\n",
        "#m 1bar {\n    synth [C3:1bar] ; inst [E3:1bar] ; instrument [G3:1bar] ; sample [C4:1bar]\n}\n",
        "song {\n    #m\n}\n",
    );
    let fixed = tona_fmt_fix(valid_kw_lhs);
    for kw_name in [
        "mod",
        "synth",
        "inst",
        "instrument",
        "sample",
        "filter",
        "fx",
        "effect",
    ] {
        assert!(
            fixed.lines().any(|ln| ln
                .split_once('=')
                .is_some_and(|(lhs, _)| lhs.trim() == kw_name)),
            "`tona_fmt_fix` stripped valid LHS identifier `{kw_name}`:\n{fixed}"
        );
    }
    let vp = guard.path.join("kw_lhs.tona");
    write_vs(&vp, &fixed);
    let g = compile_clean_file(&vp);
    assert!(g.nodes.contains_key("fx") && g.nodes.contains_key("synth"));

    let legacy_src = concat!(
        "let a = Saw(gain: -9db)\n",
        "synth b: PolySynth { cutoff: 900hz }\n",
        "fx dist = Distortion(drv: 3.0, mix: 0.4)\n",
        "filter lpf_bus: LadderFilter { cutoff: 1200hz, res: 0.3 }\n",
    );
    let legacy_fixed = tona_fmt_fix(legacy_src);
    for (expected_lhs, expected_ctor) in [
        ("a", "Saw("),
        ("b", "PolySynth("),
        ("dist", "Distortion("),
        ("lpf_bus", "LadderFilter("),
    ] {
        assert!(
            legacy_fixed.lines().any(|ln| {
                ln.split_once('=').is_some_and(|(lhs, rhs)| {
                    lhs.trim() == expected_lhs && rhs.contains(expected_ctor)
                })
            }),
            "Expected legacy declaration upgrade `{expected_lhs} = {expected_ctor}`, got:\n{legacy_fixed}"
        );
    }
}

fn write_and_compile_workspace(dir: &Path, ws: &LaneWorkspace) -> CompiledGraph {
    let tracks_dir = dir.join("tracks");
    if tracks_dir.exists()
        && let Err(err) = std::fs::remove_dir_all(&tracks_dir)
    {
        panic!("Failed to clean `{}`: {err}", tracks_dir.display());
    }
    let main_path = dir.join("main.tona");
    write_vs(&main_path, &ws.main_source);
    for lane in &ws.lanes {
        write_vs(&dir.join(&lane.path), &lane.source);
    }
    compile_clean_file(&main_path)
}

#[test]
fn test_r48_f05_lane_workspace_keyword_tokenized_track_names_add_rename_delete_and_join() {
    let guard = TempDirGuard::new("f05_lane_workspace_kw_tracks");
    write_stereo_multitone_wav(&guard.path.join("audio/hit.wav"), FRAMES_FOUR_BEATS_48K);
    let studio_src = tona_fmt(concat!(
        "bpm: 120\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\n",
        "bass = Bass(cutoff: 380hz, res: 0.3, drv: 2.0, gain: -6db)\n",
        "smp = Sample(\"hit.wav\", lpf: 1400hz, res: 0.25, drv: 2.5, gain: -6db)\n",
        "syn = Saw(cutoff: 1200hz, res: 0.2, gain: -9db)\n",
        "filt = Noise(#pink, gain: -10db).lpf(cutoff: 900hz, res: 0.3, drv: 1.5)\n",
        "fx_sat = Saturation(drv: 0.4, mix: 0.35)\nfx_rev = Reverb(mix: 0.15)\n\n",
        "smp -> fx_sat -> fx_rev -> out\n\n",
        "mix {\n    bass -3db\n    smp -4db\n    syn -6db\n    filt -8db\n}\n\n",
        "#intro 2bars {\n    bass [C2:2bars]\n    smp [C4:2bars]\n    syn [G3:2bars]\n    filt [C3:2bars]\n}\n\n",
        "song {\n    #intro\n    bass.drv 1: 2.0 2: 5.0 #smooth\n}\n",
    ));
    let ws0 = match explode_into_lane_files(&studio_src) {
        Ok(ws) => ws,
        Err(err) => panic!("`explode_into_lane_files` failed: {err}"),
    };
    assert_eq!(join_lane_files(&ws0), studio_src);

    let ws_ren_smp = match rename_lane(&ws0, "smp", "smp_chop") {
        Ok(ws) => ws,
        Err(err) => panic!("`rename_lane(smp -> smp_chop)` failed: {err}"),
    };
    let smp_chop_lane = ws_ren_smp
        .lane("smp_chop")
        .unwrap_or_else(|| panic!("Missing `smp_chop` lane"));
    assert!(
        smp_chop_lane.source.contains("smp_chop = Sample(")
            && !smp_chop_lane.source.contains("smp =")
            && (ws_ren_smp
                .main_source
                .contains("smp_chop -> fx_sat -> fx_rev")
                || ws_ren_smp
                    .main_source
                    .contains("smp_chop > fx_sat > fx_rev")),
        "`rename_lane(smp -> smp_chop)` left stale `smp`:\nlane:\n{}\nmain:\n{}",
        smp_chop_lane.source,
        ws_ren_smp.main_source
    );
    let g_ren_smp = write_and_compile_workspace(&guard.path, &ws_ren_smp);
    assert!(g_ren_smp.nodes.contains_key("smp_chop"));

    let ws_ren_fx = match rename_lane(&ws0, "bass", "fx") {
        Ok(ws) => ws,
        Err(err) => panic!("`rename_lane(bass -> fx)` failed: {err}"),
    };
    let g_ren_fx = write_and_compile_workspace(&guard.path, &ws_ren_fx);
    assert!(g_ren_fx.nodes.contains_key("fx"));

    let ws_add_eff = match add_lane(&ws0, "eff", "Pluck(cutoff: 1600hz, drv: 2.0, gain: -8db)") {
        Ok(ws) => ws,
        Err(err) => panic!("`add_lane(eff)` failed: {err}"),
    };
    let g_add_eff = write_and_compile_workspace(&guard.path, &ws_add_eff);
    assert!(g_add_eff.nodes.contains_key("eff"));

    for reserved_kw in ["bpm", "loop"] {
        assert!(
            matches!(
                add_lane(&ws0, reserved_kw, "Saw()"),
                Err(LaneWorkspaceError::InvalidTrackName(_))
            ),
            "Statement keyword `{reserved_kw}` must remain rejected by `add_lane`"
        );
    }

    let ws_del_smp = match delete_lane(&ws0, "smp") {
        Ok(ws) => ws,
        Err(err) => panic!("`delete_lane(smp)` failed: {err}"),
    };
    let g_del_smp = write_and_compile_workspace(&guard.path, &ws_del_smp);
    assert!(!g_del_smp.nodes.contains_key("smp"));
    let joined_del_path = guard.path.join("joined_del_smp.tona");
    write_vs(&joined_del_path, &join_lane_files(&ws_del_smp));
    let g_joined_del = compile_clean_file(&joined_del_path);
    assert!(!g_joined_del.nodes.contains_key("smp"));
}
