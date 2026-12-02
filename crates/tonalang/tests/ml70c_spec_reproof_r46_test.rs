//! `ML.70c` Round-46 Gate R regression suite covering `R46-F01` .. `R46-F06` + blast-radius guards:
//! - `R46-F01`: `drv` alias symmetry across `song {}` lanes, live `macro` updates, and step locks
//!   (`[C4(drv: 4.5)]`) across `PolySynth` and all companion-filtered generators.
//! - `R46-F02`: External `.drive`/`.drv` modulation pipes and `#section`/`song {}` `.drive`
//!   automation onto bare generators with explicit `.lpf(cutoff: ...)` chains (including
//!   `.lpf(...).chorus(...)`) upgrade `LowPass` to `LadderFilter` in-place without duplicating
//!   filters, while preserving FX-tail `Distortion.drive` ownership.
//! - `R46-F03`: `AudioRuntime` `mark_superseded_automations` matches canonical parameters and
//!   companion `{stem}` <=> `{stem}_filter` targets so split `#section` `right_ev` ramps cleanly
//!   supersede `song {}` lanes at `lane.end_beat`.
//! - `R46-F04`: `CompiledGraph::param_at_beat` resolves `Sample` and `Audio` constructor/clone
//!   `drv`/`drive` and `lpf`/`cutoff` defaults from `{stem}_filter`.
//! - `R46-F05`: Track clone `drv:`/`drive:`/`lpf:` overrides clear inherited external modulation
//!   cables across alias spellings while leaving source tracks untouched.
//! - `R46-F06`: `extract_in_code_values` / `query_numeric_bounds` matches `infer_parameter_bounds`
//!   SSOT on `drv:` and `drive:` across all registered modules (`>= 158` modules).

use std::path::{Path, PathBuf};

use audio_engine::{graph::NodeId, persistence::SerializedGraph};
use tonalang::{
    audio_engine_bridge::{
        compile_to_serialized_graph, module_registry, scale_ladder_filter_drive,
    },
    compile, compile_file,
    lens::values::{InCodeTokenKind, extract_in_code_values, infer_parameter_bounds},
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const FRAMES_EIGHTH_BEAT_48K: usize = 3_000;
const FRAMES_HALF_BEAT_48K: usize = 12_000;
const FRAMES_ONE_BEAT_48K: usize = 24_000;
const FRAMES_TWO_BEATS_48K: usize = 48_000;
const FRAMES_THREE_BEATS_48K: usize = 72_000;
const FRAMES_FOUR_BEATS_48K: usize = 96_000;
const FRAMES_FIVE_BEATS_48K: usize = 120_000;
const FRAMES_SIX_HALF_BEATS_48K: usize = 156_000;

const LFO_SAMPLE_STEPS: usize = 20;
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
const LFO_MIN_EXCURSION: f32 = 0.08;
const RAMP_MATCH_REL_TOL: f32 = 0.04;
const RAMP_MATCH_ABS_TOL: f32 = 0.03;
const SCALE_TOL: f32 = 0.06;
const FREQ_TOL_F64: f64 = 10.0;
const FREQ_TOL_F32: f32 = 25.0;
const QUERY_MATCH_TOL: f64 = 0.03;
const BOUNDS_EPS: f64 = 1.0e-6;

const BEAT_0_5: f64 = 0.5;
const BEAT_2_0: f64 = 2.0;
const BEAT_3_0: f64 = 3.0;
const BEAT_5_0: f64 = 5.0;
const BEAT_6_5: f64 = 6.5;

const EXPECTED_LANE_MID_DRV: f64 = 3.0;
const EXPECTED_LANE_MID_DRV_F32: f32 = 3.0;
const EXPECTED_MACRO_INIT_DRV: f32 = 4.0;
const EXPECTED_MACRO_LIVE_DRV: f32 = 6.0;
const MACRO_LIVE_KNOB_075: f32 = 0.75;
const EXPECTED_LOCK_DRV_45: f32 = 4.5;
const EXPECTED_BASE_DRV_25: f32 = 2.5;
const EXPECTED_BASE_DRV_25_F64: f64 = 2.5;
const EXPECTED_CLONE_DRV_35: f32 = 3.5;
const EXPECTED_CLONE_DRV_35_F64: f64 = 3.5;
const EXPECTED_LPF_900_F64: f64 = 900.0;
const EXPECTED_LPF_900_F32: f32 = 900.0;
const EXPECTED_LPF_1500_F64: f64 = 1_500.0;
const EXPECTED_LPF_1500_F32: f32 = 1_500.0;
const EXPECTED_OVERLAP_LANE_80: f64 = 8.0;
const EXPECTED_OVERLAP_LANE_80_F32: f32 = 8.0;
const EXPECTED_DISTORTION_MAX: f64 = 20.0;
const EXPECTED_ZDF_MAX: f64 = 36.0;
const EXPECTED_SATURATION_MAX: f64 = 1.0;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(sub: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tona_ml70c_r46_{}_{sub}", std::process::id()));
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
fn is_audio_wire_port(port: &str) -> bool {
    matches!(port, "in" | "audio_in" | "in_audio" | "input") || port.starts_with("in")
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
fn next_audio_stage(sg: &SerializedGraph, src_node: NodeId) -> Option<NodeId> {
    sg.wires
        .iter()
        .find(|w| {
            w.source_node == src_node
                && w.source_port == "out"
                && is_audio_wire_port(&w.target_port)
        })
        .map(|w| w.target_node)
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

#[test]
fn test_r46_f01_drv_alias_song_lanes_live_macros_and_step_locks() {
    let guard = TempDirGuard::new("f01_drv_all_surfaces");
    for wav in ["audio/hit.wav", "audio/loop.wav"] {
        write_stereo_multitone_wav(&guard.path.join(wav), FRAMES_FOUR_BEATS_48K);
    }
    assert_f01_song_lanes(&guard.path);
    assert_f01_live_macros(&guard.path);
    assert_f01_step_locks(&guard.path);
}

fn assert_f01_song_lanes(ws: &Path) {
    let lane_vp = ws.join("f01_lanes.tona");
    let lane_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "l_b = Bass(cutoff: 400hz, res: 0.2, drv: 1.0, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        r#"l_fm = Fm(drv: 1.0, gain: -9db)
l_wt = Wavetable(drv: 1.0, gain: -9db)
"#,
        r#"l_nz = Noise(#pink, drv: 1.0, gain: -9db)
l_sm = Sample("hit.wav", drv: 1.0, lpf: 900hz, gain: -9db)
"#,
        "l_au = Audio(\"loop.wav\", drv: 1.0, lpf: 900hz, gain: -9db)\n",
        r#"l_ad = Additive(partials: 6, drv: 1.0, gain: -9db)
l_md = ModalSynth(brightness: 0.5, drv: 1.0, gain: -9db)
"#,
        "#s 1bar {\n",
        "    l_b [C2:1bar] ; l_fm [C4:1bar] ; l_wt [E4:1bar] ; l_nz [C3:1bar]\n",
        r#"    l_sm [C4:1bar] ; l_au "loop.wav" ; l_ad [G3:1bar] ; l_md [C4:1bar]
}
"#,
        r#"song {
    #s
"#,
        "    l_b.drv 1: 1.0 2: 5.0 #lin\n    l_fm.drv 1: 1.0 2: 5.0 #lin\n",
        "    l_wt.drv 1: 1.0 2: 5.0 #lin\n    l_nz.drv 1: 1.0 2: 5.0 #lin\n",
        "    l_sm.drv 1: 1.0 2: 5.0 #lin\n    l_au.drv 1: 1.0 2: 5.0 #lin\n",
        "    l_ad.drv 1: 1.0 2: 5.0 #lin\n    l_md.drv 1: 1.0 2: 5.0 #lin\n}\n",
    );
    write_vs(&lane_vp, lane_src);
    let g = compile_file_filtered(&lane_vp, false);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g.clone(), false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_TWO_BEATS_48K).0.len(),
        FRAMES_TWO_BEATS_48K
    );
    for stem in [
        "l_b", "l_fm", "l_wt", "l_nz", "l_sm", "l_au", "l_ad", "l_md",
    ] {
        let pq = g
            .param_at_beat(stem, "drv", BEAT_2_0)
            .unwrap_or(SENTINEL_MISSING_F64);
        let rt_v = read_live_param(&rt, &format!("{stem}_filter"), "drive");
        assert!(
            (pq - EXPECTED_LANE_MID_DRV).abs() <= QUERY_MATCH_TOL
                && (rt_v - EXPECTED_LANE_MID_DRV_F32).abs() <= SCALE_TOL,
            "`song {{ {stem}.drv 1: 1.0 2: 5.0 }}` @2.0b expected 3.0, got pq={pq:.4}, rt={rt_v:.4}"
        );
    }
}

fn assert_f01_live_macros(ws: &Path) {
    let mac_vp = ws.join("f01_macro.tona");
    let mac_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "m_b = Bass(cutoff: 400hz, res: 0.2, drv: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        "m_nz = Noise(#pink, drv: 0.0, gain: -9db)\n",
        "m_sm = Sample(\"hit.wav\", drv: 0.0, lpf: 900hz, gain: -9db)\n",
        "macro mac_drv = 0.5 { m_b.drv: 0.0..8.0, m_nz.drv: 0.0..8.0, m_sm.drv: 0.0..8.0 }\n",
        r#"#s 1bar {
    m_b [C2:1bar] ; m_nz [C3:1bar] ; m_sm [C4:1bar]
}
song { #s }
"#,
    );
    write_vs(&mac_vp, mac_src);
    let g = compile_file_filtered(&mac_vp, false);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    for stem in ["m_b", "m_nz", "m_sm"] {
        let init_v = read_live_param(&rt, &format!("{stem}_filter"), "drive");
        assert!(
            (init_v - EXPECTED_MACRO_INIT_DRV).abs() <= SCALE_TOL,
            "Initial `mac_drv = 0.5` on `{stem}.drv` expected 4.0, got {init_v:.4}"
        );
    }
    rt.update_parameter_live("mac_drv", "", MACRO_LIVE_KNOB_075);
    assert_eq!(
        rt.process_block(FRAMES_EIGHTH_BEAT_48K).0.len(),
        FRAMES_EIGHTH_BEAT_48K
    );
    for stem in ["m_b", "m_nz", "m_sm"] {
        let live_v = read_live_param(&rt, &format!("{stem}_filter"), "drive");
        assert!(
            (live_v - EXPECTED_MACRO_LIVE_DRV).abs() <= SCALE_TOL,
            "Live `mac_drv = 0.75` on `{stem}.drv` expected 6.0, got {live_v:.4}"
        );
    }
}

fn assert_f01_step_locks(ws: &Path) {
    let lock_vp = ws.join("f01_locks.tona");
    let lock_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "k_b = Bass(cutoff: 400hz, res: 0.2, drv: 2.5, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        r#"k_fm = Fm(drv: 2.5, gain: -9db)
k_wt = Wavetable(drv: 2.5, gain: -9db)
"#,
        r#"k_nz = Noise(#pink, drv: 2.5, gain: -9db)
k_sm = Sample("hit.wav", drv: 2.5, lpf: 900hz, gain: -9db)
"#,
        "k_au = Audio(\"loop.wav\", drv: 2.5, lpf: 900hz, gain: -9db)\n",
        r#"k_ad = Additive(partials: 6, drv: 2.5, gain: -9db)
k_md = ModalSynth(brightness: 0.5, drv: 2.5, gain: -9db)
"#,
        "#s 1bar {\n",
        "    k_b [C2:1beat(drv: 4.5) C2:3beats] ; k_fm [C4:1beat(drv: 4.5) C4:3beats]\n",
        "    k_wt [E4:1beat(drv: 4.5) E4:3beats] ; k_nz [C3:1beat(drv: 4.5) C3:3beats]\n",
        "    k_sm [C4:1beat(drv: 4.5, lpf: 2.4khz) C4:3beats] ; k_au [C4:1beat(drv: 4.5, lpf: 2.4khz) C4:3beats]\n",
        r#"    k_ad [G3:1beat(drv: 4.5) G3:3beats] ; k_md [C4:1beat(drv: 4.5) C4:3beats]
}
song { #s }
"#,
    );
    write_vs(&lock_vp, lock_src);
    let g = compile_file_filtered(&lock_vp, false);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    for stem in [
        "k_b", "k_fm", "k_wt", "k_nz", "k_sm", "k_au", "k_ad", "k_md",
    ] {
        let locked = read_live_param(&rt, &format!("{stem}_filter"), "drive");
        assert!(
            (locked - EXPECTED_LOCK_DRV_45).abs() <= SCALE_TOL,
            "Step lock `(drv: 4.5)` on `{stem}` @0.5b expected 4.5, got {locked:.4}"
        );
    }
    assert_eq!(
        rt.process_block(FRAMES_ONE_BEAT_48K).0.len(),
        FRAMES_ONE_BEAT_48K
    );
    for stem in [
        "k_b", "k_fm", "k_wt", "k_nz", "k_sm", "k_au", "k_ad", "k_md",
    ] {
        let restored = read_live_param(&rt, &format!("{stem}_filter"), "drive");
        assert!(
            (restored - EXPECTED_BASE_DRV_25).abs() <= SCALE_TOL,
            "Step lock restore on `{stem}` @1.5b expected 2.5, got {restored:.4}"
        );
    }
}

#[test]
fn test_r46_f02_explicit_lpf_chain_external_drive_pipe_and_section_song_automation_single_filter() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "w1 = Lfo(4hz, shape: #sine)\n",
        "n_lpf = Noise(#pink, gain: -8db).lpf(cutoff: 900hz)\n",
        "n_lpf_ch = Noise(#pink, gain: -8db).lpf(cutoff: 900hz).chorus(0.1)\n",
        "n_sec = Noise(#pink, gain: -8db).lpf(cutoff: 900hz).chorus(0.1)\n",
        "n_lane = Noise(#pink, gain: -8db).lpf(cutoff: 900hz).chorus(0.1)\n",
        "lead_dist = Saw(cutoff: 1.2khz, gain: -8db).lpf(cutoff: 900hz).distortion(#tube, drive: 0.3, mix: 0.5)\n",
        "w1 * 0.4 -> n_lpf.drive\n",
        "w1 * 0.4 -> n_lpf_ch.drive\n",
        "w1 * 0.35 -> lead_dist.drive\n",
        "#s 1bar {\n",
        "    n_lpf [C3:1bar] ; n_lpf_ch [C3:1bar] ; n_sec [C3:1bar] ; n_lane [C3:1bar] ; lead_dist [C4:1bar]\n",
        "    n_sec.drive 1.0 -> 5.0 #lin over 1bar\n",
        "}\n",
        "song {\n",
        "    #s\n",
        "    n_lane.drive 1: 1.0 2: 5.0 #lin\n",
        "}\n",
    );
    let g = compile_clean_str(src, false);
    for stem in ["n_lpf", "n_lpf_ch", "n_sec", "n_lane"] {
        assert!(
            !g.nodes.contains_key(&format!("{stem}_filter")),
            "`{stem}` with explicit `.lpf(...)` must NOT splice a second `{stem}_filter`"
        );
    }
    let (sg, ids) = compile_to_serialized_graph(&g);
    let w1_nid = ids
        .get("w1")
        .copied()
        .unwrap_or_else(|| panic!("Missing `w1`"));
    for stem in ["n_lpf", "n_lpf_ch"] {
        let root_nid = ids
            .get(stem)
            .copied()
            .unwrap_or_else(|| panic!("Missing `{stem}`"));
        let lpf_nid = next_audio_stage(&sg, root_nid)
            .unwrap_or_else(|| panic!("Missing explicit `.lpf` stage after `{stem}`"));
        assert_eq!(
            count_mod_paths_to_port(&sg, w1_nid, lpf_nid, "drive"),
            1,
            "Expected `w1 -> {stem}.drive` to wire onto explicit `.lpf` stage"
        );
    }
    let dist_nid = ids
        .iter()
        .find(|(k, _)| k.contains("distortion"))
        .map_or_else(|| panic!("Missing Distortion tail"), |(_, &nid)| nid);
    assert_eq!(count_mod_paths_to_port(&sg, w1_nid, dist_nid, "drive"), 1);

    assert_f02_runtime_modulation_and_ramps(g);
}

fn assert_f02_runtime_modulation_and_ramps(g: CompiledGraph) {
    for stem in ["n_sec", "n_lane"] {
        let pq_drv = g
            .param_at_beat(stem, "drive", BEAT_2_0)
            .unwrap_or(SENTINEL_MISSING_F64);
        assert!(
            (pq_drv - EXPECTED_LANE_MID_DRV).abs() <= QUERY_MATCH_TOL,
            "`{stem}.drive` @2.0b param_at_beat expected 3.0, got {pq_drv:.4}"
        );
    }
    let find_lpf_name = |graph: &CompiledGraph, stem: &str| -> String {
        graph
            .connections
            .iter()
            .find(|c| c.source_id == stem && !c.is_modulation && c.target_param.is_none())
            .map_or_else(
                || panic!("Missing audio stage after `{stem}`"),
                |c| c.target_id.clone(),
            )
    };
    let lpf_names = [
        find_lpf_name(&g, "n_lpf"),
        find_lpf_name(&g, "n_lpf_ch"),
        find_lpf_name(&g, "n_sec"),
        find_lpf_name(&g, "n_lane"),
    ];
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    let mut mins = [f32::INFINITY; 2];
    let mut maxs = [f32::NEG_INFINITY; 2];
    for _ in 0..LFO_SAMPLE_STEPS {
        assert_eq!(
            rt.process_block(FRAMES_EIGHTH_BEAT_48K).0.len(),
            FRAMES_EIGHTH_BEAT_48K
        );
        for idx in 0..2 {
            let v = read_live_param(&rt, &lpf_names[idx], "drive");
            mins[idx] = mins[idx].min(v);
            maxs[idx] = maxs[idx].max(v);
        }
    }
    for (idx, lbl) in ["n_lpf", "n_lpf_ch"].iter().enumerate() {
        assert!(
            maxs[idx] - mins[idx] >= LFO_MIN_EXCURSION,
            "Expected dynamic LFO excursion on `{lbl}` promoted `.lpf` drive, got ({:.4}..{:.4})",
            mins[idx],
            maxs[idx]
        );
    }

    let mut rt_at_2b = AudioRuntime::new(SR_48K);
    rt_at_2b.load_graph(
        rt.current_graph
            .clone()
            .unwrap_or_else(|| panic!("Expected current_graph")),
        false,
    );
    rt_at_2b.play();
    assert_eq!(
        rt_at_2b.process_block(FRAMES_TWO_BEATS_48K).0.len(),
        FRAMES_TWO_BEATS_48K
    );
    for lpf_nm in [&lpf_names[2], &lpf_names[3]] {
        let drv = read_live_param(&rt_at_2b, lpf_nm, "drive");
        let cut = read_live_param(&rt_at_2b, lpf_nm, "cutoff");
        assert!(
            (drv - EXPECTED_LANE_MID_DRV_F32).abs() <= SCALE_TOL
                && (cut - EXPECTED_LPF_900_F32).abs() <= FREQ_TOL_F32,
            "Stage `{lpf_nm}` @2.0b expected drive=3.0 & cutoff=900Hz, got drive={drv:.4}, cutoff={cut:.1}"
        );
    }
}

#[test]
fn test_r46_f03_companion_filtered_split_overlap_lane_end_boundary_parity() {
    let guard = TempDirGuard::new("f03_split_overlap");
    write_stereo_multitone_wav(&guard.path.join("audio/hit.wav"), FRAMES_FOUR_BEATS_48K);
    let ov_vp = guard.path.join("comp_overlap.tona");
    let ov_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "n = Noise(#pink, cutoff: 300hz, res: 0.15, drive: 0.5, gain: -8db)\n",
        "smp = Sample(\"hit.wav\", cutoff: 300hz, res: 0.15, drive: 0.5, gain: -8db)\n",
        "ad = Additive(partials: 6, cutoff: 300hz, res: 0.15, drive: 0.5, gain: -8db)\n",
        "md = ModalSynth(brightness: 0.5, cutoff: 300hz, res: 0.15, drive: 0.5, gain: -8db)\n",
        r#"#sec 2bars {
    n [C3:2bars] ; smp [C4:2bars] ; ad [G3:2bars] ; md [C4:2bars]
"#,
        r#"    n.drive 0.5 -> 6.5 #smooth over 2bars
    smp.drive 0.5 -> 6.5 #smooth over 2bars
"#,
        r#"    ad.drive 0.5 -> 6.5 #smooth over 2bars
    md.drive 0.5 -> 6.5 #smooth over 2bars
}
"#,
        r#"song {
    #sec
"#,
        "    n.drive 1.2: 8.0 1.4: 8.0\n    smp.drive 1.2: 8.0 1.4: 8.0\n",
        "    ad.drv 1.2: 8.0 1.4: 8.0\n    md.drv 1.2: 8.0 1.4: 8.0\n}\n",
    );
    write_vs(&ov_vp, ov_src);
    let go = compile_file_filtered(&ov_vp, true);
    for (beat, frames, in_lane) in [
        (BEAT_0_5, FRAMES_HALF_BEAT_48K, false),
        (BEAT_2_0, FRAMES_TWO_BEATS_48K, true),
        (BEAT_3_0, FRAMES_THREE_BEATS_48K, false),
        (BEAT_5_0, FRAMES_FIVE_BEATS_48K, false),
        (BEAT_6_5, FRAMES_SIX_HALF_BEATS_48K, false),
    ] {
        let mut rto = AudioRuntime::new(SR_48K);
        rto.load_graph(go.clone(), false);
        rto.play();
        assert_eq!(rto.process_block(frames).0.len(), frames);
        for stem in ["n", "smp", "ad", "md"] {
            let rt_v = read_live_param(&rto, &format!("{stem}_filter"), "drive");
            let pq_v = go
                .param_at_beat(stem, "drive", beat)
                .unwrap_or(SENTINEL_MISSING_F64);
            let exp_rt = scale_ladder_filter_drive(pq_v) as f32;
            let tol = (exp_rt.abs() * RAMP_MATCH_REL_TOL).max(RAMP_MATCH_ABS_TOL);
            assert!(
                (rt_v - exp_rt).abs() <= tol,
                "Overlap `{stem}` @{beat}b RT vs param_at_beat diverged: rt={rt_v:.4}, pq_scaled={exp_rt:.4} (pq={pq_v:.4})"
            );
            if in_lane {
                assert!(
                    (pq_v - EXPECTED_OVERLAP_LANE_80).abs() <= QUERY_MATCH_TOL
                        && (rt_v - EXPECTED_OVERLAP_LANE_80_F32).abs() <= SCALE_TOL,
                    "Overlap `{stem}` @{beat}b lane expected 8.0, got rt={rt_v:.4}, pq={pq_v:.4}"
                );
            }
        }
    }
}

#[test]
fn test_r46_f04_param_at_beat_sampler_audio_drv_drive_and_lpf_constructor_and_clone() {
    let guard = TempDirGuard::new("f04_sampler_audio_query");
    for wav in ["audio/hit.wav", "audio/loop.wav"] {
        write_stereo_multitone_wav(&guard.path.join(wav), FRAMES_FOUR_BEATS_48K);
    }
    let vp = guard.path.join("sampler_audio_ctor_clone.tona");
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "sm1 = Sample(\"hit.wav\", drv: 2.5, lpf: 900hz, gain: -9db)\n",
        "sm2 = sm1(drv: 3.5, lpf: 1500hz)\n",
        "au1 = Audio(\"loop.wav\", drv: 2.5, lpf: 900hz, gain: -9db)\n",
        "au2 = au1(drv: 3.5, lpf: 1500hz)\n",
        r#"#s 1bar {
    sm1 [C4:1bar] ; sm2 [C4:1bar] ; au1 "loop.wav" ; au2 "loop.wav"
}
"#,
        "song { #s }\n",
    );
    write_vs(&vp, src);
    let g = compile_file_filtered(&vp, false);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g.clone(), false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_EIGHTH_BEAT_48K).0.len(),
        FRAMES_EIGHTH_BEAT_48K
    );

    for (id, exp_drv, exp_drv_f32, exp_lpf, exp_lpf_f32) in [
        (
            "sm1",
            EXPECTED_BASE_DRV_25_F64,
            EXPECTED_BASE_DRV_25,
            EXPECTED_LPF_900_F64,
            EXPECTED_LPF_900_F32,
        ),
        (
            "sm2",
            EXPECTED_CLONE_DRV_35_F64,
            EXPECTED_CLONE_DRV_35,
            EXPECTED_LPF_1500_F64,
            EXPECTED_LPF_1500_F32,
        ),
        (
            "au1",
            EXPECTED_BASE_DRV_25_F64,
            EXPECTED_BASE_DRV_25,
            EXPECTED_LPF_900_F64,
            EXPECTED_LPF_900_F32,
        ),
        (
            "au2",
            EXPECTED_CLONE_DRV_35_F64,
            EXPECTED_CLONE_DRV_35,
            EXPECTED_LPF_1500_F64,
            EXPECTED_LPF_1500_F32,
        ),
    ] {
        for drv_alias in ["drv", "drive"] {
            let pq_d = g
                .param_at_beat(id, drv_alias, BEAT_0_5)
                .unwrap_or(SENTINEL_MISSING_F64);
            assert!(
                (pq_d - exp_drv).abs() <= QUERY_MATCH_TOL,
                "`param_at_beat({id:?}, {drv_alias:?}, 0.5)` expected {exp_drv}, got {pq_d:.4}"
            );
        }
        for cut_alias in ["lpf", "cutoff", "cut"] {
            let pq_c = g
                .param_at_beat(id, cut_alias, BEAT_0_5)
                .unwrap_or(SENTINEL_MISSING_F64);
            assert!(
                (pq_c - exp_lpf).abs() <= FREQ_TOL_F64,
                "`param_at_beat({id:?}, {cut_alias:?}, 0.5)` expected {exp_lpf}, got {pq_c:.1}"
            );
        }
        let rt_d = read_live_param(&rt, &format!("{id}_filter"), "drive");
        let rt_c = read_live_param(&rt, &format!("{id}_filter"), "cutoff");
        assert!(
            (rt_d - exp_drv_f32).abs() <= SCALE_TOL && (rt_c - exp_lpf_f32).abs() <= FREQ_TOL_F32,
            "RT `{id}_filter` expected drive={exp_drv_f32} & cutoff={exp_lpf_f32}, got drive={rt_d:.3}, cutoff={rt_c:.1}"
        );
    }
}

#[test]
fn test_r46_f05_track_clone_drv_override_clears_inherited_drive_modulation_cable() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "w1 = Lfo(3hz, shape: #sine)\n",
        "m1 = Noise(#pink, gain: -9db)\n",
        "w1 * 0.4 -> m1.drive\n",
        "m2 = m1(drv: 3.5)\n",
        "k1 = Noise(#pink, gain: -9db)\n",
        "w1 * 0.4 -> k1.drv\n",
        "w1 * 300hz -> k1.cutoff\n",
        "k2 = k1(drive: 3.5, lpf: 1500hz)\n",
        r#"#s 1bar {
    m1 [C3:1bar] ; m2 [E3:1bar] ; k1 [C3:1bar] ; k2 [E3:1bar]
}
"#,
        "song { #s }\n",
    );
    let g = compile_clean_str(src, false);
    let (sg, ids) = compile_to_serialized_graph(&g);
    let w1 = ids
        .get("w1")
        .copied()
        .unwrap_or_else(|| panic!("Missing `w1`"));
    let m1_f = ids
        .get("m1_filter")
        .copied()
        .unwrap_or_else(|| panic!("Missing `m1_filter`"));
    let m2_f = ids
        .get("m2_filter")
        .copied()
        .unwrap_or_else(|| panic!("Missing `m2_filter`"));
    let k1_f = ids
        .get("k1_filter")
        .copied()
        .unwrap_or_else(|| panic!("Missing `k1_filter`"));
    let k2_f = ids
        .get("k2_filter")
        .copied()
        .unwrap_or_else(|| panic!("Missing `k2_filter`"));

    assert_eq!(count_mod_paths_to_port(&sg, w1, m1_f, "drive"), 1);
    assert_eq!(
        count_mod_paths_to_port(&sg, w1, m2_f, "drive"),
        0,
        "`m2 = m1(drv: 3.5)` must clear inherited `.drive` modulation on `m2_filter.drive`"
    );
    assert_eq!(count_mod_paths_to_port(&sg, w1, k1_f, "drive"), 1);
    assert_eq!(count_mod_paths_to_port(&sg, w1, k1_f, "cutoff"), 1);
    assert_eq!(
        count_mod_paths_to_port(&sg, w1, k2_f, "drive"),
        0,
        "`k2 = k1(drive: 3.5, ...)` must clear inherited `.drv` modulation on `k2_filter.drive`"
    );
    assert_eq!(
        count_mod_paths_to_port(&sg, w1, k2_f, "cutoff"),
        0,
        "`k2 = k1(..., lpf: 1500hz)` must clear inherited `.cutoff` modulation on `k2_filter.cutoff`"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_48K).0.len(),
        FRAMES_HALF_BEAT_48K
    );
    let m2_drv = read_live_param(&rt, "m2_filter", "drive");
    assert!(
        (m2_drv - EXPECTED_CLONE_DRV_35).abs() <= SCALE_TOL,
        "Static override `m2(drv: 3.5)` expected 3.5, got {m2_drv:.4}"
    );
}

#[test]
fn test_r46_f06_lens_query_numeric_bounds_drv_matches_infer_parameter_bounds_across_all_modules() {
    let reg = module_registry();
    let all_mods = reg.get_registered_names();
    assert!(
        all_mods.len() >= MIN_REGISTERED_MODULES,
        "Expected >= {MIN_REGISTERED_MODULES} registered modules, got {}",
        all_mods.len()
    );
    for &mod_name in &all_mods {
        let (mi_d, ma_d, def_d, unit_d, _) = infer_parameter_bounds(mod_name, "drive", None);
        let (mi_v, ma_v, def_v, unit_v, _) = infer_parameter_bounds(mod_name, "drv", None);
        assert!(
            (mi_d - mi_v).abs() <= BOUNDS_EPS
                && (ma_d - ma_v).abs() <= BOUNDS_EPS
                && (def_d - def_v).abs() <= BOUNDS_EPS
                && unit_d == unit_v,
            "`infer_parameter_bounds` drive vs drv mismatch on `{mod_name}`"
        );
        for p_alias in ["drive", "drv"] {
            let probe_src = format!("x = {mod_name}({p_alias}: 0.5)\n");
            let toks = match Lexer::new(&probe_src).tokenize() {
                Ok(t) => t,
                Err(err) => panic!("Lexer failed on `{probe_src}`: {err}"),
            };
            let lenses = extract_in_code_values(&probe_src, &toks);
            let lens = lenses
                .iter()
                .find(|l| {
                    l.kind == InCodeTokenKind::NumberUnit
                        && l.param_name == p_alias
                        && l.owner_id == "x"
                })
                .unwrap_or_else(|| panic!("Missing NumberUnit lens for `{probe_src}`"));
            assert!(
                (lens.min_value - mi_d).abs() <= BOUNDS_EPS
                    && (lens.max_value - ma_d).abs() <= BOUNDS_EPS,
                "`extract_in_code_values` diverged from `infer_parameter_bounds` on `{mod_name}({p_alias}: 0.5)`: lens={}..={} vs infer={mi_d}..={ma_d}",
                lens.min_value,
                lens.max_value
            );
        }
    }
    assert!(
        (infer_parameter_bounds("Distortion", "drv", None).1 - EXPECTED_DISTORTION_MAX).abs()
            <= BOUNDS_EPS
    );
    assert!(
        (infer_parameter_bounds("ZdfFilter", "drv", None).1 - EXPECTED_ZDF_MAX).abs() <= BOUNDS_EPS
    );
    assert!(
        (infer_parameter_bounds("Saturation", "drv", None).1 - EXPECTED_SATURATION_MAX).abs()
            <= BOUNDS_EPS
    );
}
