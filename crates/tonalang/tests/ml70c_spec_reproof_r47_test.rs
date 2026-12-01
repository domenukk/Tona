//! `ML.70c` Round-47 Gate R regression suite covering `R47-F01` .. `R47-F07` + blast-radius guards:
//! - `R47-F01`: Complete `LowPass -> LadderFilter` promotion and inline-filter routing across
//!   inline `.lpf(..., drv:/drive:)` kwargs, `macro` bindings, cloned `.lpf(...)` tracks
//!   (`n2 = n1(drv: 3.0)`), and `(drv:/lpf:/res:)` per-step parameter locks + baseline restore.
//! - `R47-F02`: `PolySynth` (`Bass`) `song {}` `.drive`/`.drv` lanes drive both `PolySynth.timbre`
//!   and `{stem}_filter.drive`, and step-sequenced `b.drive [...]` updates `{stem}_filter.drive`.
//! - `R47-F03`: `.lpf` and `.hpf` alias ramps (`nz.lpf 300hz -> 3.0khz #log`) interpolate in
//!   log-Hz space identically to `.cutoff` and `CompiledGraph::param_at_beat`.
//! - `R47-F04`: Initial `macro` values sync companion `{stem}_filter` (`Sample`, `Audio`,
//!   `PolySynth`) and `CompiledGraph::param_at_beat` across `drv`/`drive`/`lpf`/`cutoff`/`res`.
//! - `R47-F05`: `drv:` constructor alias is accepted across all registered `"drive"`-owning
//!   modules (`TruePeakMaximizer`, `Spring`, `SpringReverb`, `EffectsProcessor`, etc.).
//! - `R47-F06`: `tona_fmt` / `format_script` strips `-> out` / `-> master` without slicing `->`
//!   into a dangling trailing `'-'` syntax error.
//! - `R47-F07`: `LaneWorkspace` `explode_into_lane_files` -> `join_lane_files` preserves explicit
//!   section lengths on instrument-only sections and keeps cross-node `>` pipes in `main.tona`.

use std::path::{Path, PathBuf};

use audio_engine::{graph::NodeId, persistence::SerializedGraph};
use tonalang::{
    audio_engine_bridge::{
        compile_to_serialized_graph, is_valid_param_for_canonical_module, module_registry,
        resolve_canonical_module, scale_ladder_filter_drive, scale_polysynth_drive_to_timbre,
    },
    compile, compile_file, format_script,
    formatter::tona_fmt,
    lens::values::infer_parameter_bounds,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{explode_into_lane_files, join_lane_files},
};

const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const FRAMES_EIGHTH_BEAT_48K: usize = 3_000;
const FRAMES_HALF_BEAT_48K: usize = 12_000;
const FRAMES_ONE_BEAT_48K: usize = 24_000;
const FRAMES_FOUR_BEATS_48K: usize = 96_000;

const MAX_DFS_DEPTH: usize = 16;
const MIN_REGISTERED_MODULES: usize = 158;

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
const LADDER_RES_SCALE: f32 = 4.0;
const SCALE_TOL: f32 = 0.06;
const TIMBRE_TOL: f32 = 0.03;
const FREQ_REL_TOL: f32 = 0.03;
const FREQ_ABS_TOL: f32 = 20.0;
const QUERY_MATCH_TOL: f64 = 0.03;
const QUERY_FREQ_TOL: f64 = 15.0;

const BEAT_0_5: f64 = 0.5;
const BEAT_1_0: f64 = 1.0;
const BEAT_1_5: f64 = 1.5;
const BEAT_2_0: f64 = 2.0;
const BEAT_2_5: f64 = 2.5;
const BEAT_3_0: f64 = 3.0;
const BEAT_3_5: f64 = 3.5;
const BEAT_4_5: f64 = 4.5;
const BEAT_5_0: f64 = 5.0;
const BEAT_7_0: f64 = 7.0;
const BEAT_13_0: f64 = 13.0;

const INLINE_DRV_35: f32 = 3.5;
const INLINE_RES_03_SCALED: f32 = 1.2;
const CLONE_DRV_30_F32: f32 = 3.0;
const CLONE_DRV_30_F64: f64 = 3.0;
const MACRO_INIT_DRV_40_F32: f32 = 4.0;
const MACRO_INIT_DRV_40_F64: f64 = 4.0;
const MACRO_LIVE_DRV_60_F32: f32 = 6.0;
const MACRO_LIVE_KNOB_075: f32 = 0.75;
const LOCK_DRV_35: f32 = 3.5;
const LOCK_LPF_1800: f32 = 1_800.0;
const LOCK_RES_06_SCALED: f32 = 2.4;
const BASE_LPF_900: f32 = 900.0;
const BASE_RES_035_SCALED: f32 = 1.4;
const BASE_DRV_10_SCALED: f32 = 2.0;

const MACRO_INIT_LPF_800_F32: f32 = 800.0;
const MACRO_INIT_LPF_800_F64: f64 = 800.0;
const MACRO_INIT_RES_05_F64: f64 = 0.5;
const MACRO_INIT_RES_05_SCALED: f32 = 2.0;
const MACRO_INIT_AU_CUTOFF_1000_F32: f32 = 1_000.0;
const MACRO_INIT_AU_CUTOFF_1000_F64: f64 = 1_000.0;

const NON_GEN_DRIVE_MODULES: [&str; 10] = [
    "Distortion",
    "ZdfFilter",
    "SoftClipper",
    "Overdrive",
    "TruePeakMaximizer",
    "Saturation",
    "Exciter",
    "Spring",
    "SpringReverb",
    "EffectsProcessor",
];

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(sub: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tona_ml70c_r47_{}_{sub}", std::process::id()));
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
    if let Err(err) = std::fs::write(path, src) {
        panic!("Failed to write `{}`: {err}", path.display());
    }
}

fn compile_clean_str(src: &str, allow_overlap_warning: bool) -> CompiledGraph {
    let res = compile(src);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING
                    && !d.message.contains("W011:")
                    && !(allow_overlap_warning && d.message.contains("Overlapping automation for")))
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

fn compile_file_filtered(path: &Path, allow_overlap_warning: bool) -> CompiledGraph {
    let res = compile_file(path);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING
                    && !d.message.contains("W011:")
                    && !(allow_overlap_warning && d.message.contains("Overlapping automation for")))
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
fn frames_at_beat(beat: f64) -> usize {
    (beat * (FRAMES_ONE_BEAT_48K as f64)).round() as usize
}

#[test]
fn test_r47_f01_lowpass_to_ladder_promotion_and_inline_filter_routing_all_four_surfaces() {
    assert_f01_inline_kwarg_clone_and_macro();
    assert_f01_inline_lpf_step_locks_and_restore();
}

fn assert_f01_inline_kwarg_clone_and_macro() {
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "w1 = Lfo(4hz, shape: #sine)\n",
        "n_in = Noise(#pink, gain: -8db).lpf(cutoff: 900hz, res: 0.3, drv: 3.5)\n",
        "n1 = Noise(#pink, gain: -8db).lpf(cutoff: 900hz, res: 0.3)\n",
        "w1 * 0.4 -> n1.drive\n",
        "n2 = n1(drv: 3.0)\n",
        "m_lpf = Noise(#pink, gain: -8db).lpf(cutoff: 900hz, res: 0.25)\n",
        "macro mac_p = 0.5 { m_lpf.drv: 0.0..8.0 }\n",
        "#s 1bar {\n    n_in [C3:1bar] ; n1 [C3:1bar] ; n2 [E3:1bar] ; m_lpf [G3:1bar]\n}\n",
        "song { #s }\n",
    );
    let g = compile_clean_str(src, false);
    for stem in ["n_in", "n1", "n2", "m_lpf"] {
        assert!(
            !g.nodes.contains_key(&format!("{stem}_filter")),
            "`{stem}` with explicit `.lpf(...)` must not splice `{stem}_filter`"
        );
    }
    let in_st = next_audio_stage_name(&g, "n_in");
    let n1_st = next_audio_stage_name(&g, "n1");
    let n2_st = next_audio_stage_name(&g, "n2");
    let ml_st = next_audio_stage_name(&g, "m_lpf");
    for st_name in [&in_st, &n1_st, &n2_st, &ml_st] {
        let canon = g
            .nodes
            .get(st_name)
            .map_or_else(String::new, |n| resolve_canonical_module(&n.module_type));
        assert_eq!(
            canon, "LadderFilter",
            "Expected `{st_name}` to promote to `LadderFilter`, got `{canon}`"
        );
    }
    let (sg, ids) = compile_to_serialized_graph(&g);
    let w1_id = ids
        .get("w1")
        .copied()
        .unwrap_or_else(|| panic!("Missing `w1`"));
    let n1_id = ids
        .get(&n1_st)
        .copied()
        .unwrap_or_else(|| panic!("Missing `{n1_st}`"));
    let n2_id = ids
        .get(&n2_st)
        .copied()
        .unwrap_or_else(|| panic!("Missing `{n2_st}`"));
    assert_eq!(count_mod_paths_to_port(&sg, w1_id, n1_id, "drive"), 1);
    assert_eq!(
        count_mod_paths_to_port(&sg, w1_id, n2_id, "drive"),
        0,
        "`n2 = n1(drv: 3.0)` must clear inherited LFO modulation on `{n2_st}`"
    );

    let pq_n2 = g
        .param_at_beat("n2", "drv", BEAT_0_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (pq_n2 - CLONE_DRV_30_F64).abs() <= QUERY_MATCH_TOL,
        "`n2 = n1(drv: 3.0)` param_at_beat expected 3.0, got {pq_n2:.4}"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    let rt_in_drv = read_live_param(&rt, &in_st, "drive");
    let rt_in_res = read_live_param(&rt, &in_st, "res");
    assert!(
        (rt_in_drv - INLINE_DRV_35).abs() <= SCALE_TOL
            && (rt_in_res - INLINE_RES_03_SCALED).abs() <= SCALE_TOL,
        "Inline `.lpf(..., res: 0.3, drv: 3.5)` expected drive=3.5 & res=1.2, got drive={rt_in_drv:.3}, res={rt_in_res:.3}"
    );
    let rt_n2_drv = read_live_param(&rt, &n2_st, "drive");
    assert!(
        (rt_n2_drv - CLONE_DRV_30_F32).abs() <= SCALE_TOL,
        "Cloned `n2 = n1(drv: 3.0)` expected RT drive=3.0, got {rt_n2_drv:.4}"
    );
    let rt_mac_init = read_live_param(&rt, &ml_st, "drive");
    assert!(
        (rt_mac_init - MACRO_INIT_DRV_40_F32).abs() <= SCALE_TOL,
        "Initial `mac_p = 0.5` on `m_lpf.drv` expected 4.0, got {rt_mac_init:.4}"
    );
    rt.update_parameter_live("mac_p", "", MACRO_LIVE_KNOB_075);
    assert_eq!(
        rt.process_block(FRAMES_EIGHTH_BEAT_48K).0.len(),
        FRAMES_EIGHTH_BEAT_48K
    );
    let rt_mac_live = read_live_param(&rt, &ml_st, "drive");
    assert!(
        (rt_mac_live - MACRO_LIVE_DRV_60_F32).abs() <= SCALE_TOL,
        "Live `mac_p = 0.75` on `m_lpf.drv` expected 6.0, got {rt_mac_live:.4}"
    );
}

fn assert_f01_inline_lpf_step_locks_and_restore() {
    let lock_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "n_unprom = Noise(#pink, gain: -6db).lpf(cutoff: 900hz, res: 0.35)\n",
        "n_explicit = Noise(#pink, gain: -6db).lpf(cutoff: 900hz, res: 0.35, drv: 1.0)\n",
        "#s 1bar {\n",
        "    n_unprom [C3:1beat(drv: 3.5, lpf: 1800hz, res: 0.6) E3:3beats]\n",
        "    n_explicit [C3:1beat(drv: 3.5, lpf: 1800hz, res: 0.6) E3:3beats]\n",
        "}\n",
        "song { #s }\n",
    );
    let g = compile_clean_str(lock_src, false);
    let st_u = next_audio_stage_name(&g, "n_unprom");
    let st_e = next_audio_stage_name(&g, "n_explicit");
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    for st_nm in [&st_u, &st_e] {
        let drv = read_live_param(&rt, st_nm, "drive");
        let cut = read_live_param(&rt, st_nm, "cutoff");
        let res = read_live_param(&rt, st_nm, "res");
        assert!(
            (drv - LOCK_DRV_35).abs() <= SCALE_TOL
                && (cut - LOCK_LPF_1800).abs() <= FREQ_ABS_TOL
                && (res - LOCK_RES_06_SCALED).abs() <= SCALE_TOL,
            "Step lock on inline `.lpf` `{st_nm}` @0.5b expected (3.5, 1800, 2.4), got ({drv:.3}, {cut:.1}, {res:.3})"
        );
    }
    assert_eq!(
        rt.process_block(FRAMES_ONE_BEAT_48K).0.len(),
        FRAMES_ONE_BEAT_48K
    );
    let rest_drv_e = read_live_param(&rt, &st_e, "drive");
    let rest_cut_e = read_live_param(&rt, &st_e, "cutoff");
    let rest_res_e = read_live_param(&rt, &st_e, "res");
    assert!(
        (rest_drv_e - BASE_DRV_10_SCALED).abs() <= SCALE_TOL
            && (rest_cut_e - BASE_LPF_900).abs() <= FREQ_ABS_TOL
            && (rest_res_e - BASE_RES_035_SCALED).abs() <= SCALE_TOL,
        "Step lock restore on `{st_e}` @1.5b expected (2.0, 900, 1.4), got ({rest_drv_e:.3}, {rest_cut_e:.1}, {rest_res_e:.3})"
    );
}

#[test]
fn test_r47_f02_polysynth_bass_song_lane_timbre_sync_and_step_seq_companion_filter_sync() {
    let lane_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "b = Bass(cutoff: 250hz, res: 0.1, drv: 0.5, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        "b_sq = Bass(cutoff: 400hz, res: 0.2, drv: 1.0, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        "#sec 4bars {\n",
        "    b [C2:4bars]\n",
        "    b_sq [C2:4bars]\n",
        "    b.drv 0.5 -> 8.5 #smooth over 4bars\n",
        "    b_sq.drive [2.5 4.0 5.5 7.0]\n",
        "}\n",
        "song {\n",
        "    #sec\n",
        "    b.drive 1.3: 6.0 2.1: 7.5 #lin 2.2: 9.0 #lin\n",
        "}\n",
    );
    let g = compile_clean_str(lane_src, true);
    for beat in [BEAT_2_0, BEAT_3_0, BEAT_4_5, BEAT_7_0] {
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(g.clone(), false);
        rt.play();
        let n_frames = frames_at_beat(beat);
        assert_eq!(rt.process_block(n_frames).0.len(), n_frames);
        let pq_d = g
            .param_at_beat("b", "drv", beat)
            .unwrap_or(SENTINEL_MISSING_F64);
        let exp_flt = scale_ladder_filter_drive(pq_d) as f32;
        let exp_tim = scale_polysynth_drive_to_timbre(pq_d) as f32;
        let rt_flt = read_live_param(&rt, "b_filter", "drive");
        let rt_tim = read_live_param(&rt, "b", "timbre");
        assert!(
            (rt_flt - exp_flt).abs() <= SCALE_TOL && (rt_tim - exp_tim).abs() <= TIMBRE_TOL,
            "`b` @{beat}b expected filter.drive={exp_flt:.4} & timbre={exp_tim:.4}, got filter.drive={rt_flt:.4}, timbre={rt_tim:.4}"
        );
    }

    let step_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "b_sq = Bass(cutoff: 400hz, res: 0.2, drv: 1.0, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        "#s 1bar {\n    b_sq [C2:1bar]\n    b_sq.drive [2.5 4.0 5.5 7.0]\n}\n",
        "song { #s }\n",
    );
    let gs = compile_clean_str(step_src, false);
    for (beat, exp_sq) in [
        (BEAT_0_5, 2.5_f32),
        (BEAT_1_5, 4.0_f32),
        (BEAT_2_5, 5.5_f32),
        (BEAT_3_5, 7.0_f32),
    ] {
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(gs.clone(), false);
        rt.play();
        let n_frames = frames_at_beat(beat);
        assert_eq!(rt.process_block(n_frames).0.len(), n_frames);
        let rt_flt = read_live_param(&rt, "b_sq_filter", "drive");
        let exp_tim = scale_polysynth_drive_to_timbre(f64::from(exp_sq)) as f32;
        let rt_tim = read_live_param(&rt, "b_sq", "timbre");
        assert!(
            (rt_flt - exp_sq).abs() <= SCALE_TOL && (rt_tim - exp_tim).abs() <= TIMBRE_TOL,
            "`b_sq.drive [...]` @{beat}b expected filter={exp_sq} & timbre={exp_tim:.4}, got filter={rt_flt:.4}, timbre={rt_tim:.4}"
        );
    }
}

#[test]
fn test_r47_f03_lpf_and_hpf_alias_section_ramps_interpolate_in_log_hz() {
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "nz = Noise(#pink, lpf: 300hz, res: 0.15, gain: -9db)\n",
        "hp_trk = Noise(#pink, gain: -9db).hpf(cutoff: 100hz)\n",
        "#sec 4bars {\n",
        "    nz [C3:4bars]\n",
        "    hp_trk [C3:4bars]\n",
        "    nz.lpf 300hz -> 3.0khz #log over 4bars\n",
        "    hp_trk.hpf 100hz -> 1.6khz #exp over 4bars\n",
        "}\n",
        "song { #sec }\n",
    );
    let g = compile_clean_str(src, false);
    let hp_stage = next_audio_stage_name(&g, "hp_trk");
    for beat in [BEAT_1_0, BEAT_5_0, BEAT_7_0, BEAT_13_0] {
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(g.clone(), false);
        rt.play();
        let n_frames = frames_at_beat(beat);
        assert_eq!(rt.process_block(n_frames).0.len(), n_frames);
        let pq_lpf = g
            .param_at_beat("nz", "lpf", beat)
            .unwrap_or(SENTINEL_MISSING_F64) as f32;
        let rt_lpf = read_live_param(&rt, "nz_filter", "cutoff");
        let tol_lpf = (pq_lpf * FREQ_REL_TOL).max(FREQ_ABS_TOL);
        assert!(
            (rt_lpf - pq_lpf).abs() <= tol_lpf,
            "`nz.lpf #log` @{beat}b RT={rt_lpf:.1} diverged from log-Hz param_at_beat={pq_lpf:.1}"
        );

        let pq_hpf = g
            .param_at_beat("hp_trk", "hpf.cutoff", beat)
            .unwrap_or(SENTINEL_MISSING_F64) as f32;
        let rt_hpf = read_live_param(&rt, &hp_stage, "cutoff");
        let tol_hpf = (pq_hpf * FREQ_REL_TOL).max(FREQ_ABS_TOL);
        assert!(
            (rt_hpf - pq_hpf).abs() <= tol_hpf,
            "`hp_trk.hpf #exp` @{beat}b RT={rt_hpf:.1} diverged from log-Hz param_at_beat={pq_hpf:.1}"
        );
    }
}

#[test]
fn test_r47_f04_initial_macro_values_sync_companion_filter_and_param_at_beat() {
    let guard = TempDirGuard::new("f04_macro_init_sync");
    for wav in ["audio/hit.wav", "audio/loop.wav"] {
        write_stereo_multitone_wav(&guard.path.join(wav), FRAMES_FOUR_BEATS_48K);
    }
    for (name, macro_above) in [("below", false), ("above", true)] {
        let tracks = concat!(
            "b = Bass(cutoff: 400hz, res: 0.2, drv: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
            "n = Noise(#pink, lpf: 900hz, res: 0.2, gain: -9db)\n",
            "sm = Sample(\"hit.wav\", cutoff: 900hz, res: 0.1, gain: -9db)\n",
            "au = Audio(\"loop.wav\", cutoff: 900hz, res: 0.15, gain: -9db)\n",
        );
        let mac = "macro m = 0.5 { b.drv: 0.0..8.0, n.lpf: 400hz..1600hz, sm.res: 0.1..0.9, au.cutoff: 500hz..2000hz }\n";
        let decl_part = if macro_above {
            format!("{mac}{tracks}")
        } else {
            format!("{tracks}{mac}")
        };
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n{decl_part}#s 1bar {{\n    b [C2:1bar] ; n [C3:1bar] ; sm [C4:1bar] ; au \"loop.wav\"\n}}\nsong {{ #s }}\n"
        );
        let vp = guard.path.join(format!("mac_{name}.tona"));
        write_vs(&vp, &src);
        let g = compile_file_filtered(&vp, false);
        assert_f04_macro_initial_state(&g, name);
    }
}

fn assert_f04_macro_initial_state(g: &CompiledGraph, label: &str) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g.clone(), false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );

    let rt_b_drv = read_live_param(&rt, "b_filter", "drive");
    let rt_b_tim = read_live_param(&rt, "b", "timbre");
    let exp_b_tim = scale_polysynth_drive_to_timbre(MACRO_INIT_DRV_40_F64) as f32;
    let rt_n_lpf = read_live_param(&rt, "n_filter", "cutoff");
    let rt_sm_res = read_live_param(&rt, "sm_filter", "res");
    let rt_au_cut = read_live_param(&rt, "au_filter", "cutoff");
    assert!(
        (rt_b_drv - MACRO_INIT_DRV_40_F32).abs() <= SCALE_TOL
            && (rt_b_tim - exp_b_tim).abs() <= TIMBRE_TOL
            && (rt_n_lpf - MACRO_INIT_LPF_800_F32).abs() <= FREQ_ABS_TOL
            && (rt_sm_res - MACRO_INIT_RES_05_SCALED).abs() <= SCALE_TOL
            && (rt_au_cut - MACRO_INIT_AU_CUTOFF_1000_F32).abs() <= FREQ_ABS_TOL,
        "Macro `{label}` RT init mismatch: b.drv={rt_b_drv:.3}, b.tim={rt_b_tim:.3}({exp_b_tim:.3}), n.lpf={rt_n_lpf:.1}, sm.res={rt_sm_res:.3}, au.cut={rt_au_cut:.1}"
    );

    let pq_b = g
        .param_at_beat("b", "drv", BEAT_0_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    let pq_n = g
        .param_at_beat("n", "lpf", BEAT_0_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    let pq_sm = g
        .param_at_beat("sm", "res", BEAT_0_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    let pq_au = g
        .param_at_beat("au", "lpf", BEAT_0_5)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (pq_b - MACRO_INIT_DRV_40_F64).abs() <= QUERY_MATCH_TOL
            && (pq_n - MACRO_INIT_LPF_800_F64).abs() <= QUERY_FREQ_TOL
            && (pq_sm - MACRO_INIT_RES_05_F64).abs() <= QUERY_MATCH_TOL
            && (pq_au - MACRO_INIT_AU_CUTOFF_1000_F64).abs() <= QUERY_FREQ_TOL,
        "Macro `{label}` param_at_beat mismatch: b.drv={pq_b:.3}, n.lpf={pq_n:.1}, sm.res={pq_sm:.3}, au.lpf={pq_au:.1}"
    );

    rt.update_parameter_live("m", "", MACRO_LIVE_KNOB_075);
    assert_eq!(
        rt.process_block(FRAMES_EIGHTH_BEAT_48K).0.len(),
        FRAMES_EIGHTH_BEAT_48K
    );
    let live_sm_res = read_live_param(&rt, "sm_filter", "res");
    let exp_live_sm_res = (0.1_f32 + 0.8_f32 * MACRO_LIVE_KNOB_075) * LADDER_RES_SCALE;
    assert!(
        (live_sm_res - exp_live_sm_res).abs() <= SCALE_TOL,
        "Macro `{label}` live(0.75) `sm_filter.res` expected {exp_live_sm_res:.3}, got {live_sm_res:.3}"
    );
}

#[test]
fn test_r47_f05_drv_constructor_alias_accepted_across_all_registered_drive_modules() {
    let reg = module_registry();
    let all_mods = reg.get_registered_names();
    assert!(all_mods.len() >= MIN_REGISTERED_MODULES);

    for &fx_mod in &NON_GEN_DRIVE_MODULES {
        assert!(
            is_valid_param_for_canonical_module(fx_mod, "drv"),
            "`is_valid_param_for_canonical_module({fx_mod:?}, \"drv\")` must be true"
        );
        let (mi, ma, _, _, _) = infer_parameter_bounds(fx_mod, "drv", None);
        let mid = f64::midpoint(mi, ma);
        let src = format!(
            "bpm: 120\ns = Saw(gain: -9db)\nfx = {fx_mod}(drv: {mid:.2})\ns > fx > out\n#m 1bar {{\n    s [C3:1bar]\n}}\nsong {{ #m }}\n"
        );
        let g = compile_clean_str(&src, false);
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(g, false);
        rt.play();
        assert_eq!(
            rt.process_block(FRAMES_EIGHTH_BEAT_48K).0.len(),
            FRAMES_EIGHTH_BEAT_48K
        );
    }

    for &mod_name in &all_mods {
        let canon = resolve_canonical_module(mod_name);
        if is_valid_param_for_canonical_module(&canon, "drive") {
            assert!(
                is_valid_param_for_canonical_module(&canon, "drv"),
                "Module `{mod_name}` (`{canon}`) accepts `drive` but rejected `drv`"
            );
        }
    }

    let invalid_reverb = compile(
        "bpm: 120\ns = Saw()\nfx = Reverb(drv: 0.5)\ns > fx\n#m 1bar { s [C3:1bar] }\nsong { #m }\n",
    );
    assert!(
        invalid_reverb
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "`Reverb(drv: 0.5)` must remain rejected since `Reverb` does not own `drive`"
    );
}

#[test]
fn test_r47_f06_tona_fmt_preserves_arrow_pipes_when_stripping_terminal_out_and_master() {
    for (label, raw_pipe) in [
        ("arrow_out", "s -> fx -> out"),
        ("arrow_out_nospace", "s -> fx ->out"),
        ("arrow_master", "s -> fx -> master"),
        ("single_arrow_out", "s -> out"),
        ("angle_out", "s > fx > out"),
        ("angle_master", "s > fx > master"),
    ] {
        let src = format!(
            "bpm: 120\ns = Saw(gain: -9db)\nfx = Distortion(drv: 4.0, mix: 0.4)\n{raw_pipe}\n#m 1bar {{\n    s [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
        );
        let formatted = tona_fmt(&src);
        assert!(
            !formatted
                .lines()
                .any(|line| line.trim_end().ends_with(" -")),
            "`tona_fmt` left dangling `-` on `{label}`:\n{formatted}"
        );
        assert_eq!(
            format_script(&formatted),
            formatted,
            "`tona_fmt` output for `{label}` must be idempotent:\n{formatted}"
        );
        let g = compile_clean_str(&formatted, false);
        assert!(g.nodes.contains_key("s"));
    }
}

#[test]
fn test_r47_f07_lane_workspace_explode_and_join_preserve_section_lengths_and_cross_node_pipes() {
    let studio_src = tona_fmt(concat!(
        "bpm: 122\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\n",
        "b = Bass(cutoff: 420hz, res: 0.3, drv: 2.5, gain: -6db)\n",
        "smp = Sample(\"hit.wav\", lpf: 1200hz, res: 0.25, drv: 3.0, gain: -6db)\n",
        "s_in = Saw(gain: -10db)\n",
        "fx_d = Distortion(#overdrive, drv: 6.0, mix: 0.4)\n",
        "fx_z = ZdfFilter(mode: #sallen_key, cutoff: 1400hz, res: 0.35, drv: 9.0)\n",
        "fx_sc = SoftClipper(drv: 4.0)\n",
        "fx_od = Overdrive(drv: 5.0, mix: 0.4)\n\n",
        "s_in > fx_d > fx_z > fx_sc > fx_od > out\n\n",
        "#main 1bar {\n    b [C2:1beat(drv: 4.5, lpf: 1800hz) G2:3beats]\n    smp [C4:1bar]\n    s_in [C3:1bar]\n}\n\n",
        "song {\n    #main\n    b.drv 1: 1.5 2: 5.5 #smooth\n}\n",
    ));
    assert_eq!(format_script(&studio_src), studio_src);

    let exp = match explode_into_lane_files(&studio_src) {
        Ok(ws) => ws,
        Err(err) => panic!("`explode_into_lane_files` failed: {err}"),
    };
    assert!(
        exp.main_source.contains("#main 1bar"),
        "Exploded `main.tona` must retain `#main 1bar` section length:\n{}",
        exp.main_source
    );
    assert!(
        exp.main_source
            .contains("s_in > fx_d > fx_z > fx_sc > fx_od"),
        "Cross-node pipe referencing standalone FX in `main.tona` must stay in `main.tona`:\n{}",
        exp.main_source
    );
    let s_in_lane = exp
        .lane("s_in")
        .unwrap_or_else(|| panic!("Expected `s_in` lane"));
    assert!(
        !s_in_lane.source.contains("fx_d"),
        "`tracks/s_in.tona` must not hoist cross-node FX routing above `fx_d`:\n{}",
        s_in_lane.source
    );

    let joined = join_lane_files(&exp);
    assert_eq!(
        joined, studio_src,
        "`join_lane_files` must losslessly round-trip `studio_src`"
    );
}
