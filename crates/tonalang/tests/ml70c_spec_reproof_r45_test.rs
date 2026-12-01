//! `ML.70c` Round-45 Gate R regression suite covering `R45-F01` .. `R45-F05` + blast-radius guards:
//! - `R45-F01`: External `SPEC.md` §11 modulation pipes (`lfo * depth -> track.{drive, cutoff, res}`)
//!   onto bare / non-`drive` generators (`Fm`, `Noise`, `Sample`, `Audio`, `Wavetable`, `Additive`,
//!   `ModalSynth`) and FX-chained bare generators (`Noise(#pink).chorus(0.1)`) lazily attach and
//!   splice companion `{track}_filter` (`LadderFilter`), while preserving FX-tail `Distortion.drive`.
//! - `R45-F02`: `CompiledGraph::param_at_beat` and `AudioRuntime::update_parameter_live` resolve
//!   `track.drive` across companion-filtered `Noise` ramps (`#lin`, `#smooth`, `#exp`, `#log`, `#step`,
//!   and `song {}` lane overrides) and FX-chained synths (`Saw().distortion(drive: 0.2)`).
//! - `R45-F03`: Strict diagnostics accept `.lpf` and `.drv` external modulation pipes on `Sample`
//!   and `Audio` tracks and wire them onto `{track}_filter`.
//! - `R45-F04`: Constructor `drv:` alias normalizes to canonical `"drive"` across all 7 non-`PolySynth`
//!   companion-filtered generators (`Fm`, `Wavetable`, `Noise`, `Sample`, `Audio`, `Additive`,
//!   `ModalSynth`) and rejects out-of-bounds `drv: 12.0` (`> 10.0`).
//! - `R45-F05`: `infer_parameter_bounds` queries `ModuleRegistry` SSOT for non-generator FX `drive`
//!   (`Distortion`: `0..=20`, `Saturation`: `0..=1`, `ZdfFilter`: `0..=36` dB) while preserving
//!   `0..=10` across all generators and `LadderFilter`.

use std::path::{Path, PathBuf};

use audio_engine::{graph::NodeId, persistence::SerializedGraph};
use tonalang::{
    audio_engine_bridge::{compile_to_serialized_graph, scale_ladder_filter_drive},
    compile, compile_file,
    lens::values::{
        InCodeTokenKind, apply_value_scrub, extract_in_code_values, infer_parameter_bounds,
    },
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const FRAMES_EIGHTH_BEAT_120BPM_48K: usize = 3_000;
const FRAMES_HALF_BEAT_120BPM_48K: usize = 12_000;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_THREE_BEATS_120BPM_48K: usize = 72_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const LFO_SAMPLE_STEPS: usize = 16;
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
const LFO_MIN_EXCURSION: f32 = 0.08;
const RAMP_MATCH_REL_TOL: f32 = 0.04;
const RAMP_MATCH_ABS_TOL: f32 = 0.02;
const QUERY_MATCH_TOL: f64 = 0.03;
const LIVE_UPDATE_TOL: f32 = 0.05;
const BOUNDS_EPS: f64 = 1.0e-6;

const BEAT_1_0: f64 = 1.0;
const BEAT_2_0: f64 = 2.0;
const BEAT_3_0: f64 = 3.0;
const EXPECTED_DIST_MID_DRIVE: f64 = 1.0;
const EXPECTED_LANE_MID_DRIVE: f64 = 3.0;
const LIVE_DIST_DRIVE_45: f32 = 4.5;
const LIVE_NOISE_DRIVE_625: f32 = 6.25;
const EXPECTED_DRV_CTOR_25: f32 = 2.5;
const EXPECTED_SAW_DEFAULT_TIMBRE: f32 = 0.0;

const VIBE_DRIVE_MIN: f64 = 0.0;
const VIBE_DRIVE_MAX: f64 = 10.0;
const FX_DISTORTION_DRIVE_MAX: f64 = 20.0;
const FX_SATURATION_DRIVE_MAX: f64 = 1.0;
const ZDF_DRIVE_MAX_DB: f64 = 36.0;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(sub: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tona_ml70c_r45_{}_{sub}", std::process::id()));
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

fn compile_file_clean(path: &Path) -> CompiledGraph {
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
fn test_r45_f01_bare_generators_lazy_companion_filter_external_modulation() {
    let guard = TempDirGuard::new("f01_bare_ext");
    for wav in ["audio/hit.wav", "audio/loop.wav"] {
        write_stereo_multitone_wav(&guard.path.join(wav), FRAMES_FOUR_BEATS_120BPM_48K);
    }
    let vs_path = guard.path.join("bare_ext_pipes.tona");
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "wob = Lfo(4hz, shape: #sine)\n",
        "fm_cut = Fm(cutoff: 900hz, res: 0.25, gain: -9db)\n",
        "n_bare = Noise(#pink, gain: -9db)\n",
        "smp_bare = Sample(\"hit.wav\", gain: -9db)\n",
        "aud_bare = Audio(\"loop.wav\", gain: -9db)\n",
        "wt_bare = Wavetable(gain: -9db)\n",
        "ad_bare = Additive(partials: 6, gain: -9db)\n",
        "md_bare = ModalSynth(brightness: 0.5, gain: -9db)\n",
        "wob * 0.4 -> fm_cut.drive\nwob * 300hz -> fm_cut.cutoff\n",
        "wob * 0.4 -> n_bare.drive\nwob * 300hz -> n_bare.cutoff\n",
        "wob * 0.4 -> smp_bare.drive\nwob * 300hz -> smp_bare.cutoff\n",
        "wob * 0.4 -> aud_bare.drive\nwob * 300hz -> aud_bare.cutoff\n",
        "wob * 0.4 -> wt_bare.drive\nwob * 300hz -> wt_bare.cutoff\n",
        "wob * 0.4 -> ad_bare.drive\nwob * 300hz -> ad_bare.cutoff\n",
        "wob * 0.4 -> md_bare.drive\nwob * 300hz -> md_bare.cutoff\n",
        "#s 1bar {\n",
        "    fm_cut [C3:1bar] ; n_bare [C3:1bar] ; smp_bare [C4:1bar] ; aud_bare \"loop.wav\"\n",
        "    wt_bare [E3:1bar] ; ad_bare [G3:1bar] ; md_bare [C4:1bar]\n",
        "}\n",
        "song {\n    #s\n}\n",
    );
    if let Err(err) = std::fs::write(&vs_path, src) {
        panic!("write bare_ext_pipes.tona: {err}");
    }
    let graph = compile_file_clean(&vs_path);
    let (sg, ids) = compile_to_serialized_graph(&graph);
    let wob_nid = ids
        .get("wob")
        .copied()
        .unwrap_or_else(|| panic!("Missing `wob` node id"));

    for stem in [
        "fm_cut", "n_bare", "smp_bare", "aud_bare", "wt_bare", "ad_bare", "md_bare",
    ] {
        let filter_name = format!("{stem}_filter");
        let filter_nid = ids
            .get(&filter_name)
            .copied()
            .unwrap_or_else(|| panic!("Expected lazy companion `{filter_name}` for `{stem}`"));
        assert_eq!(
            count_mod_paths_to_port(&sg, wob_nid, filter_nid, "drive"),
            1,
            "Expected 1 modulation path `wob -> {filter_name}.drive`"
        );
        assert_eq!(
            count_mod_paths_to_port(&sg, wob_nid, filter_nid, "cutoff"),
            1,
            "Expected 1 modulation path `wob -> {filter_name}.cutoff`"
        );
    }
    for sampler_stem in ["smp_bare", "aud_bare"] {
        if let Some(&rid) = ids.get(sampler_stem) {
            assert_eq!(
                count_mod_paths_to_port(&sg, wob_nid, rid, "cutoff"),
                0,
                "`Sampler` root `{sampler_stem}` must not retain internal `cutoff` wire once `{sampler_stem}_filter` is attached"
            );
        }
    }
    assert_bare_filter_live_excursion(graph);
}

fn assert_bare_filter_live_excursion(graph: CompiledGraph) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let targets = ["fm_cut_filter", "n_bare_filter", "smp_bare_filter"];
    let mut mins = [f32::INFINITY; 3];
    let mut maxs = [f32::NEG_INFINITY; 3];
    for _ in 0..LFO_SAMPLE_STEPS {
        assert_eq!(
            rt.process_block(FRAMES_EIGHTH_BEAT_120BPM_48K).0.len(),
            FRAMES_EIGHTH_BEAT_120BPM_48K
        );
        for (idx, name) in targets.iter().enumerate() {
            let v = read_live_param(&rt, name, "drive");
            mins[idx] = mins[idx].min(v);
            maxs[idx] = maxs[idx].max(v);
        }
    }
    for (idx, name) in targets.iter().enumerate() {
        assert!(
            maxs[idx] - mins[idx] >= LFO_MIN_EXCURSION,
            "Expected dynamic LFO excursion on `{name}.drive`, got ({:.4} .. {:.4})",
            mins[idx],
            maxs[idx]
        );
    }
}

#[test]
fn test_r45_f01_blast_radius_fx_chained_bare_generator_and_distortion_tail_isolation() {
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "wob1 = Lfo(4hz, shape: #sine)\n",
        "wob2 = Lfo(6hz, shape: #triangle)\n",
        "n_fx = Noise(#pink, gain: -9db).chorus(0.1)\n",
        "lead_dist = Saw(cutoff: 1.2khz, gain: -8db).distortion(#tube, drive: 0.3, mix: 0.5)\n",
        "wob1 * 0.4 + wob2 * 0.2 -> n_fx.drive\n",
        "wob1 * 300hz -> n_fx.cutoff\n",
        "wob2 * 0.15 -> n_fx.res\n",
        "wob1 * 0.35 -> lead_dist.drive\n",
        "#s 1bar {\n    n_fx [C3:1bar] ; lead_dist [C4:1bar]\n}\n",
        "song {\n    #s\n}\n",
    );
    let graph = compile_clean_str(src, false);
    let (sg, ids) = compile_to_serialized_graph(&graph);
    let w1 = ids
        .get("wob1")
        .copied()
        .unwrap_or_else(|| panic!("Missing `wob1`"));
    let w2 = ids
        .get("wob2")
        .copied()
        .unwrap_or_else(|| panic!("Missing `wob2`"));
    let n_fx_nid = ids
        .get("n_fx")
        .copied()
        .unwrap_or_else(|| panic!("Missing `n_fx` root"));
    let n_fx_fid = ids.get("n_fx_filter").copied().unwrap_or_else(|| {
        panic!("Expected lazy `n_fx_filter` on FX-chained `Noise(#pink).chorus(0.1)`")
    });
    let chorus_nid = ids
        .iter()
        .find(|(k, _)| k.contains("chorus"))
        .map_or_else(|| panic!("Missing Chorus stage in `n_fx`"), |(_, &nid)| nid);

    let is_audio_in = |p: &str| matches!(p, "in" | "audio_in" | "in_audio" | "input");
    assert!(
        sg.wires.iter().any(|w| w.source_node == n_fx_nid
            && w.target_node == n_fx_fid
            && is_audio_in(&w.target_port))
            && sg.wires.iter().any(|w| {
                w.source_node == n_fx_fid
                    && w.target_node == chorus_nid
                    && is_audio_in(&w.target_port)
            }),
        "`n_fx_filter` must be spliced directly between `n_fx` and `Chorus`: wires={:?}",
        sg.wires
    );
    assert_eq!(count_mod_paths_to_port(&sg, w1, n_fx_fid, "drive"), 1);
    assert_eq!(count_mod_paths_to_port(&sg, w2, n_fx_fid, "drive"), 1);
    assert_eq!(count_mod_paths_to_port(&sg, w1, n_fx_fid, "cutoff"), 1);
    assert_eq!(count_mod_paths_to_port(&sg, w2, n_fx_fid, "res"), 1);

    let dist_nid = ids
        .iter()
        .find(|(k, _)| k.contains("distortion"))
        .map_or_else(
            || panic!("Missing Distortion tail for `lead_dist`"),
            |(_, &nid)| nid,
        );
    assert_eq!(count_mod_paths_to_port(&sg, w1, dist_nid, "drive"), 1);
    if let Some(&lead_root) = ids.get("lead_dist") {
        assert_eq!(
            count_mod_paths_to_port(&sg, w1, lead_root, "timbre"),
            0,
            "FX-tail `.drive` must NOT leak onto `lead_dist.timbre`"
        );
    }
}

fn sample_filter_drive_rt(graph: CompiledGraph, frames: usize, filter_node: &str) -> f32 {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_eq!(rt.process_block(frames).0.len(), frames);
    read_live_param(&rt, filter_node, "drive")
}

#[test]
fn test_r45_f02_companion_filter_noise_ramps_param_at_beat_matches_runtime() {
    for curve in ["#lin", "#smooth", "#exp", "#log", "#step"] {
        let src = format!(
            concat!(
                "bpm: 120\nmastering: #raw\nautomix: off\n",
                "n = Noise(#pink, cutoff: 300hz, res: 0.15, drive: 0.5, gain: -8db)\n",
                "#s 1bar {{\n    n [C3:1bar]\n    n.drive 0.5 -> 6.5 {curve} over 1bar\n}}\n",
                "song {{\n    #s\n}}\n",
            ),
            curve = curve
        );
        let g = compile_clean_str(&src, false);
        for (beat, frames) in [
            (BEAT_1_0, FRAMES_ONE_BEAT_120BPM_48K),
            (BEAT_2_0, FRAMES_TWO_BEATS_120BPM_48K),
            (BEAT_3_0, FRAMES_THREE_BEATS_120BPM_48K),
        ] {
            let rt_drv = sample_filter_drive_rt(g.clone(), frames, "n_filter");
            let pq_drv = g
                .param_at_beat("n", "drive", beat)
                .unwrap_or(SENTINEL_MISSING_F64);
            let exp_drv = scale_ladder_filter_drive(pq_drv) as f32;
            let tol = (exp_drv.abs() * RAMP_MATCH_REL_TOL).max(RAMP_MATCH_ABS_TOL);
            assert!(
                (rt_drv - exp_drv).abs() <= tol,
                "Curve `{curve}` @{beat}b mismatch on `n.drive`: runtime={rt_drv:.4}, param_at_beat_scaled={exp_drv:.4} (raw={pq_drv:.4})"
            );
        }
    }

    let lane_override_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "n = Noise(#pink, cutoff: 300hz, res: 0.15, drive: 0.5, gain: -8db)\n",
        "#s 1bar {\n    n [C3:1bar]\n    n.drive 0.5 -> 6.5 #lin over 1bar\n}\n",
        "song {\n    #s\n    n.drive 1: 1.0 2: 5.0 #lin\n}\n",
    );
    let g_lane = compile_clean_str(lane_override_src, true);
    let pq_lane = g_lane
        .param_at_beat("n", "drive", BEAT_2_0)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (pq_lane - EXPECTED_LANE_MID_DRIVE).abs() <= QUERY_MATCH_TOL,
        "`song {{}}` lane on `n.drive` must supersede `#s` ramp at beat 2.0 (expected 3.0, got {pq_lane:.4})"
    );
}

#[test]
fn test_r45_f02_fx_chained_synth_drive_param_at_beat_and_update_parameter_live() {
    let fx_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "s_dist = Saw(gain: -6db).distortion(#tube, drive: 0.2, mix: 0.5)\n",
        "n_liv = Noise(#pink, cutoff: 500hz, res: 0.20, drive: 0.25, gain: -9db)\n",
        "#s 1bar {\n",
        "    s_dist [C3:1bar] ; n_liv [C3:1bar]\n",
        "    s_dist.drive 0.2 -> 1.8 #lin over 1bar\n",
        "}\n",
        "song {\n    #s\n}\n",
    );
    let g = compile_clean_str(fx_src, false);
    let pq_mid = g
        .param_at_beat("s_dist", "drive", BEAT_2_0)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (pq_mid - EXPECTED_DIST_MID_DRIVE).abs() <= QUERY_MATCH_TOL,
        "`param_at_beat(\"s_dist\", \"drive\", 2.0)` expected 1.0, got {pq_mid:.4}"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g.clone(), false);
    rt.play();
    rt.update_parameter_live("s_dist", "drive", LIVE_DIST_DRIVE_45);
    rt.update_parameter_live("n_liv", "drive", LIVE_NOISE_DRIVE_625);
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
        FRAMES_HALF_BEAT_120BPM_48K
    );

    let dist_name = rt
        .name_to_node_id
        .keys()
        .find(|k| k.contains("distortion"))
        .cloned()
        .unwrap_or_else(|| panic!("Missing Distortion node in AudioRuntime"));
    let got_dist = read_live_param(&rt, &dist_name, "drive");
    assert!(
        (got_dist - LIVE_DIST_DRIVE_45).abs() <= LIVE_UPDATE_TOL,
        "`update_parameter_live(\"s_dist\", \"drive\", 4.5)` must update `{dist_name}.drive`, got {got_dist:.4}"
    );
    let got_timbre = read_live_param(&rt, "s_dist", "timbre");
    assert!(
        (got_timbre - EXPECTED_SAW_DEFAULT_TIMBRE).abs() <= LIVE_UPDATE_TOL,
        "`update_parameter_live(\"s_dist\", \"drive\", 4.5)` must NOT pollute `s_dist.timbre`: got {got_timbre:.4}"
    );
    let got_noise_drv = read_live_param(&rt, "n_liv_filter", "drive");
    assert!(
        (got_noise_drv - LIVE_NOISE_DRIVE_625).abs() <= LIVE_UPDATE_TOL,
        "`update_parameter_live(\"n_liv\", \"drive\", 6.25)` expected 6.25 on `n_liv_filter.drive`, got {got_noise_drv:.4}"
    );

    let mut rt_pre = AudioRuntime::new(SR_48K);
    rt_pre.load_graph(g, false);
    rt_pre.update_parameter_live("s_dist", "drive", LIVE_DIST_DRIVE_45);
    rt_pre.play();
    assert_eq!(
        rt_pre.process_block(FRAMES_TWO_BEATS_120BPM_48K).0.len(),
        FRAMES_TWO_BEATS_120BPM_48K
    );
    let ramped_mid = read_live_param(&rt_pre, &dist_name, "drive");
    assert!(
        (ramped_mid - (EXPECTED_DIST_MID_DRIVE as f32)).abs() <= LIVE_UPDATE_TOL,
        "Pre-play `update_parameter_live` while stopped must preserve scheduled ramp after `play()`: expected 1.0, got {ramped_mid:.4}"
    );
}

#[test]
fn test_r45_f03_f04_sampler_audio_lpf_pipes_and_drv_constructor_alias_matrix() {
    let guard = TempDirGuard::new("f03_f04_lpf_drv");
    for wav in ["audio/hit.wav", "audio/loop.wav"] {
        write_stereo_multitone_wav(&guard.path.join(wav), FRAMES_FOUR_BEATS_120BPM_48K);
    }
    let vs_path = guard.path.join("lpf_and_drv_matrix.tona");
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "w = Lfo(3hz, shape: #sine)\n",
        "aud_p = Audio(\"loop.wav\", cutoff: 900hz, res: 0.25, drive: 0.5, gain: -9db)\n",
        "smp_p = Sample(\"hit.wav\", cutoff: 900hz, res: 0.25, drive: 0.5, gain: -9db)\n",
        "w * 200hz -> aud_p.lpf\nw * 0.3 -> aud_p.drv\n",
        "w * 200hz -> smp_p.lpf\nw * 0.3 -> smp_p.drv\n",
        "d_fm = Fm(cutoff: 900hz, drv: 2.5, gain: -8db)\n",
        "d_wt = Wavetable(cutoff: 900hz, drv: 2.5, gain: -8db)\n",
        "d_nz = Noise(#pink, cutoff: 900hz, drv: 2.5, gain: -8db)\n",
        "d_sm = Sample(\"hit.wav\", cutoff: 900hz, drv: 2.5, gain: -8db)\n",
        "d_au = Audio(\"loop.wav\", cutoff: 900hz, drv: 2.5, gain: -8db)\n",
        "d_ad = Additive(partials: 6, cutoff: 900hz, drv: 2.5, gain: -8db)\n",
        "d_md = ModalSynth(brightness: 0.5, cutoff: 900hz, drv: 2.5, gain: -8db)\n",
        "#s 1bar {\n",
        "    aud_p \"loop.wav\" ; smp_p [C4:1bar]\n",
        "    d_fm [C4:1bar] ; d_wt [E4:1bar] ; d_nz [C3:1bar] ; d_sm [C4:1bar] ; d_au \"loop.wav\" ; d_ad [G3:1bar] ; d_md [C4:1bar]\n",
        "}\n",
        "song {\n    #s\n}\n",
    );
    if let Err(err) = std::fs::write(&vs_path, src) {
        panic!("write lpf_and_drv_matrix.tona: {err}");
    }
    let graph = compile_file_clean(&vs_path);
    let (sg, ids) = compile_to_serialized_graph(&graph);
    let w_nid = ids
        .get("w")
        .copied()
        .unwrap_or_else(|| panic!("Missing `w` LFO"));
    for filt in ["aud_p_filter", "smp_p_filter"] {
        let fid = ids
            .get(filt)
            .copied()
            .unwrap_or_else(|| panic!("Missing `{filt}`"));
        assert_eq!(count_mod_paths_to_port(&sg, w_nid, fid, "cutoff"), 1);
        assert_eq!(count_mod_paths_to_port(&sg, w_nid, fid, "drive"), 1);
    }

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_EIGHTH_BEAT_120BPM_48K).0.len(),
        FRAMES_EIGHTH_BEAT_120BPM_48K
    );
    for stem in ["d_fm", "d_wt", "d_nz", "d_sm", "d_au", "d_ad", "d_md"] {
        let filter_name = format!("{stem}_filter");
        let got_drv = read_live_param(&rt, &filter_name, "drive");
        assert!(
            (got_drv - EXPECTED_DRV_CTOR_25).abs() <= LIVE_UPDATE_TOL,
            "`{stem}(drv: 2.5)` must set `{filter_name}.drive` = 2.5, got {got_drv:.4}"
        );
    }

    let oob_src = "bpm: 120\nn_bad = Noise(#pink, cutoff: 900hz, drv: 12.0)\n#s 1bar { n_bad [C3:1bar] }\nsong { #s }\n";
    let oob_res = compile(oob_src);
    assert!(
        oob_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("10")),
        "Out-of-bounds `drv: 12.0` must emit a strict bounds error, got: {:?}",
        oob_res.diagnostics
    );
}

#[test]
fn test_r45_f05_infer_parameter_bounds_registry_ssot_across_fx_and_generators() {
    for gen_or_ladder in [
        "Bass",
        "Lead",
        "Pluck",
        "Pad",
        "PolySynth",
        "Synth",
        "Fm",
        "Wavetable",
        "Noise",
        "Sample",
        "Audio",
        "Additive",
        "ModalSynth",
        "LadderFilter",
    ] {
        for alias in ["drive", "drv"] {
            let (min_v, max_v, _, _, _) = infer_parameter_bounds(gen_or_ladder, alias, None);
            assert!(
                (min_v - VIBE_DRIVE_MIN).abs() <= BOUNDS_EPS
                    && (max_v - VIBE_DRIVE_MAX).abs() <= BOUNDS_EPS,
                "`infer_parameter_bounds({gen_or_ladder:?}, {alias:?}, None)` expected 0..=10, got {min_v}..={max_v}"
            );
        }
    }

    for (fx_mod, exp_max) in [
        ("Distortion", FX_DISTORTION_DRIVE_MAX),
        ("Saturation", FX_SATURATION_DRIVE_MAX),
        ("ZdfFilter", ZDF_DRIVE_MAX_DB),
    ] {
        let (min_v, max_v, _, _, _) = infer_parameter_bounds(fx_mod, "drive", None);
        assert!(
            (min_v - VIBE_DRIVE_MIN).abs() <= BOUNDS_EPS && (max_v - exp_max).abs() <= BOUNDS_EPS,
            "`infer_parameter_bounds({fx_mod:?}, \"drive\", None)` expected 0..={exp_max}, got {min_v}..={max_v}"
        );
    }

    let lens_src = concat!(
        "bpm: 120\n",
        "d_fx = Pulse(gain: -8db).distortion(#overdrive, drive: 8.0, mix: 0.5)\n",
        "s_fx = Saw(gain: -8db).saturate(type: #tape, drive: 0.45, mix: 0.5)\n",
        "z_fx = ZdfFilter(mode: #sallen_key, cutoff: 1.4khz, res: 0.4, drive: 12.0)\n",
    );
    let toks = match Lexer::new(lens_src).tokenize() {
        Ok(t) => t,
        Err(err) => panic!("Lexer failed: {err}"),
    };
    let vals = extract_in_code_values(lens_src, &toks);
    for (prefix, exp_max) in [
        ("d_fx", FX_DISTORTION_DRIVE_MAX),
        ("s_fx", FX_SATURATION_DRIVE_MAX),
        ("z_fx", ZDF_DRIVE_MAX_DB),
    ] {
        let lens = vals
            .iter()
            .find(|v| {
                v.kind == InCodeTokenKind::NumberUnit
                    && v.param_name == "drive"
                    && v.owner_id.starts_with(prefix)
            })
            .unwrap_or_else(|| panic!("Missing drive lens for `{prefix}`"));
        assert!(
            (lens.max_value - exp_max).abs() <= BOUNDS_EPS,
            "`{prefix}` lens max expected {exp_max}, got {}",
            lens.max_value
        );
        match apply_value_scrub(
            lens_src,
            lens.span.start_byte,
            lens.span.end_byte,
            lens.max_value,
            lens.unit.as_deref(),
        ) {
            Ok(ed) => assert!(
                ed.new_source
                    .contains(&format!("drive: {}", exp_max as u32)),
                "Scrubbing `{prefix}` to max_value must write `{exp_max}`, got:\n{}",
                ed.new_source
            ),
            Err(err) => panic!("Scrub failed on `{prefix}`: {err}"),
        }
    }
}
