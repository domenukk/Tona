//! `ML.70c` Round-44 Gate R regression suite covering `R44-F01` .. `R44-F04` + blast-radius guards:
//! - `R44-F01`: External `SPEC.md` §10 modulation pipes (`lfo * depth -> track.{drive, cutoff, lpf, res, drv}`)
//!   mirror onto companion `{track}_filter` (`LadderFilter`) across `PolySynth` archetypes, inline FX chains,
//!   and companion-filtered generators (`Noise`, `Sample`, `Additive`, `ModalSynth`), while preserving FX-tail
//!   `Distortion`/`Saturation` `.drive` ownership and explicit `timbre:` isolation.
//! - `R44-F02`: `resample(..., notes: [A3 ~*3, <C4 E4 G4> ~ _ _])` and nested sub-step polyrhythms schedule
//!   comma-separated polyrhythm layers in parallel over the shared window instead of flattening sequentially.
//! - `R44-F03`: `resample(..., notes: [A3 ~/2 _/2 C4])` evaluates `notes:` in pattern-step context and preserves
//!   fractional `/N` step spans (`0.5`, `0.25`) instead of clamping up to `1.0`.
//! - `R44-F04`: In-code value lenses, `infer_parameter_bounds`, and `set_track_drive_in_source` enforce the
//!   `[0.0 ..= 10.0]` `drive` SSOT while keeping native `0.0 ..= 1.0` on `Distortion`/`Saturation` and
//!   `0.0 ..= 36.0` on `ZdfFilter`.

use std::path::{Path, PathBuf};

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile, compile_file,
    lens::{
        track_stems::set_track_drive_in_source,
        values::{
            InCodeTokenKind, apply_value_scrub, extract_in_code_values, infer_parameter_bounds,
        },
    },
    lexer::Lexer,
    runtime::{AudioRuntime, SampleBuffer},
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const FRAMES_EIGHTH_BEAT_120BPM_48K: usize = 3_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const LFO_SAMPLE_STEPS: usize = 16;

const WAV_TONE_HZ: f32 = 330.0;
const WAV_AMP_I16: f32 = 6_000.0;
const WAV_RIFF_EXTRA_BYTES: u32 = 36;
const WAV_FMT_PCM_CHUNK: u32 = 16;
const WAV_PCM_FORMAT: u16 = 1;
const WAV_STEREO_CHANNELS: u16 = 2;
const WAV_BLOCK_ALIGN_STEREO_I16: u16 = 4;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_HEADER_BYTES: usize = 44;

const ZERO_F32: f32 = 0.0;
const ZERO_F64: f64 = 0.0;
const SENTINEL_MISSING_F32: f32 = -999.0;
const SENTINEL_MISSING_F64: f64 = -999.0;
const MIN_TAIL_AUDIBLE_RMS: f32 = 2.0e-3;
const MIN_DFT_TONE_MAG: f64 = 1.0e-3;
const PARALLEL_CHORD_EARLY_RATIO: f64 = 2.0;
const LFO_MIN_EXCURSION: f32 = 0.08;
const BOUNDS_EPS: f64 = 1.0e-6;

const VIBE_DRIVE_MIN: f64 = 0.0;
const VIBE_DRIVE_MAX: f64 = 10.0;
const FX_NORM_DRIVE_MAX: f64 = 1.0;
const FX_DISTORTION_DRIVE_MAX: f64 = 20.0;
const ZDF_DRIVE_MAX_DB: f64 = 36.0;
const SCRUB_TEST_DRIVE_25: f64 = 2.5;
const SCRUB_TEST_DRIVE_OVER_MAX: f64 = 12.5;
const SCRUB_TEST_DRIVE_NEG: f64 = -1.5;

const C3_HZ_F64: f64 = 130.812_782_650_299_3;
const A3_HZ_F64: f64 = 220.0;
const C4_HZ_F64: f64 = 261.625_565_300_598_6;
const E4_HZ_F64: f64 = 329.627_556_912_869_9;
const G4_HZ_F64: f64 = 391.995_435_981_749_27;
const B4_HZ_F64: f64 = 493.883_301_256_124_1;

const PCT_5: usize = 5;
const PCT_30: usize = 30;
const PCT_45: usize = 45;
const PCT_52: usize = 52;
const PCT_55: usize = 55;
const PCT_64: usize = 64;
const PCT_68: usize = 68;
const PCT_72: usize = 72;
const PCT_74: usize = 74;
const PCT_77: usize = 77;
const PCT_95: usize = 95;
const PCT_100: usize = 100;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(sub: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tona_ml70c_r44_{}_{sub}", std::process::id()));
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

fn write_stereo_sine_wav(path: &Path, frames: usize) {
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
        let sample = (((idx as f32) * WAV_TONE_HZ * core::f32::consts::TAU / SR_48K).sin()
            * WAV_AMP_I16) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    if let Err(err) = std::fs::write(path, bytes) {
        panic!("Failed to write WAV `{}`: {err}", path.display());
    }
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    ((sum_sq / (samples.len() as f64)).sqrt()) as f32
}

#[must_use]
fn dft_mag_ch0(pcm: &[f32], channels: usize, sr: f32, hz: f64, f0: usize, f1: usize) -> f64 {
    let ch = channels.max(1);
    let total_frames = pcm.len() / ch;
    let (start, end) = (f0.min(total_frames), f1.min(total_frames));
    if end <= start {
        return ZERO_F64;
    }
    let omega = core::f64::consts::TAU * hz / f64::from(sr);
    let (mut re, mut im) = (ZERO_F64, ZERO_F64);
    for idx in start..end {
        let s = f64::from(pcm[idx * ch]);
        let phase = omega * (idx as f64);
        re += s * phase.cos();
        im -= s * phase.sin();
    }
    re.hypot(im) / ((end - start) as f64)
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
fn lookup_node_sample_buffer<'a>(graph: &'a CompiledGraph, node_name: &str) -> &'a SampleBuffer {
    let key = graph
        .nodes
        .get(node_name)
        .and_then(|n| n.params.get("sample"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("Node `{node_name}` missing `sample` param"));
    graph
        .sample_buffers
        .get(&key.to_ascii_lowercase())
        .or_else(|| graph.sample_buffers.get(key))
        .unwrap_or_else(|| panic!("Missing SampleBuffer `{key}` for `{node_name}`"))
}

#[test]
fn test_r44_f01_external_modulation_pipes_mirror_onto_companion_auto_filter() {
    let guard = TempDirGuard::new("f01_ext_mod");
    write_stereo_sine_wav(
        &guard.path.join("audio/hit.wav"),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    let vs_path = guard.path.join("ext_mod.tona");
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "wob_ext = Lfo(4hz, shape: #sine)\n",
        "b_ext = Bass(cutoff: 900hz, res: 0.25, drive: 0.5, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        "b_fx = Bass(cutoff: 900hz, res: 0.25, drive: 0.5, filter_env_amount: 0, pitch_drift: 0, gain: -9db).chorus(0.1)\n",
        "n_ext = Noise(#pink, cutoff: 800hz, res: 0.3, drive: 0.5, gain: -9db)\n",
        "n_fx = Noise(#pink, cutoff: 800hz, res: 0.3, drive: 0.5, gain: -9db).chorus(0.1)\n",
        "smp_ext = Sample(\"hit.wav\", cutoff: 900hz, res: 0.25, drive: 0.5, gain: -9db)\n",
        "ad_ext = Additive(partials: 6, cutoff: 900hz, res: 0.25, drive: 0.5, gain: -9db)\n",
        "wob_ext * 0.4 -> b_ext.drive\n",
        "wob_ext * 0.4 -> b_fx.drive\n",
        "wob_ext * 300hz -> b_fx.cutoff\n",
        "wob_ext * 0.2 -> b_fx.res\n",
        "wob_ext * 0.4 -> n_ext.drive\n",
        "wob_ext * 300hz -> n_ext.cutoff\n",
        "wob_ext * 0.2 -> n_ext.res\n",
        "wob_ext * 0.4 -> n_fx.drive\n",
        "wob_ext * 0.4 -> smp_ext.drive\n",
        "wob_ext * 300hz -> smp_ext.cutoff\n",
        "wob_ext * 0.4 -> ad_ext.drive\n",
        r#"#s 1bar {
    b_ext [C3:1bar] ; b_fx [E3:1bar] ; n_ext [C3:1bar] ; n_fx [C3:1bar] ; smp_ext [C4:1bar] ; ad_ext [G3:1bar]
}
"#,
        r#"song {
    #s
}
"#,
    );
    if let Err(err) = std::fs::write(&vs_path, src) {
        panic!("write ext_mod.tona: {err}");
    }
    let graph = compile_file_clean(&vs_path);
    let (sg, ids) = compile_to_serialized_graph(&graph);

    for (node_name, port) in [
        ("b_ext_filter", "drive"),
        ("b_ext", "timbre"),
        ("b_fx_filter", "drive"),
        ("b_fx", "timbre"),
        ("b_fx_filter", "cutoff"),
        ("b_fx_filter", "res"),
        ("n_ext_filter", "drive"),
        ("n_ext_filter", "cutoff"),
        ("n_ext_filter", "res"),
        ("n_fx_filter", "drive"),
        ("smp_ext_filter", "drive"),
        ("smp_ext_filter", "cutoff"),
        ("ad_ext_filter", "drive"),
    ] {
        let wired = ids.get(node_name).is_some_and(|&nid| {
            sg.wires
                .iter()
                .any(|w| w.target_node == nid && w.target_port == port)
        });
        assert!(
            wired,
            "Expected external modulation wire onto `{node_name}.{port}`"
        );
    }

    if let Some(&smp_nid) = ids.get("smp_ext") {
        let leaked_sampler_cutoff = sg
            .wires
            .iter()
            .any(|w| w.target_node == smp_nid && w.target_port == "cutoff");
        assert!(
            !leaked_sampler_cutoff,
            "`Sampler` root `smp_ext` must not receive internal `cutoff` wire once moved to `smp_ext_filter`"
        );
    }

    assert_dynamic_external_drive_lfo_excursion(graph);
}

fn assert_dynamic_external_drive_lfo_excursion(graph: CompiledGraph) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let targets = ["b_ext_filter", "b_fx_filter", "n_ext_filter", "n_fx_filter"];
    let mut mins = [f32::INFINITY; 4];
    let mut maxs = [f32::NEG_INFINITY; 4];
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
fn test_r44_f01_blast_radius_fx_tail_drive_and_explicit_timbre_isolation() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "wob = Lfo(3hz, shape: #sine)\n",
        "lead_dist = Saw(cutoff: 1.2khz, gain: -8db).distortion(#tube, drive: 0.3, mix: 0.5)\n",
        "lead_sat = Saw(cutoff: 1.2khz, gain: -8db).saturate(type: #tape, drive: 0.4, mix: 0.5)\n",
        "b_drv = Bass(cutoff: 900hz, res: 0.25, drive: 0.5, gain: -8db).chorus(0.1)\n",
        "b_tim_in = Bass(timbre: 0.4 + Lfo(2hz, shape: #sine) * 0.2, cutoff: 1khz, res: 0.25, gain: -8db)\n",
        "b_tim_ext = Bass(timbre: 0.4, cutoff: 1khz, res: 0.25, gain: -8db)\n",
        "b_in_cut = Bass(cutoff: 900hz + Lfo(2hz, shape: #sine) * 200hz, res: 0.25, drive: 0.4, gain: -8db)\n",
        "wob * 0.35 -> lead_dist.drive\n",
        "wob * 0.30 -> lead_sat.drive\n",
        "wob * 0.40 -> b_drv.drv\n",
        "wob * 0.20 -> b_tim_ext.timbre\n",
        r#"#s 1bar {
    lead_dist [C4:1bar] ; lead_sat [E4:1bar] ; b_drv [C3:1bar] ; b_tim_in [G3:1bar] ; b_tim_ext [A3:1bar] ; b_in_cut [C3:1bar]
}
"#,
        r#"song {
    #s
}
"#,
    );
    let graph = compile_clean_str(src);
    let (sg, ids) = compile_to_serialized_graph(&graph);

    let dist_stage = ids
        .iter()
        .find(|(k, _)| k.contains("distortion"))
        .map_or_else(
            || panic!("Missing Distortion tail node for `lead_dist`: {ids:?}"),
            |(_, &nid)| nid,
        );
    let sat_stage = ids.iter().find(|(k, _)| k.contains("saturat")).map_or_else(
        || panic!("Missing Saturation tail node for `lead_sat`: {ids:?}"),
        |(_, &nid)| nid,
    );

    assert!(
        sg.wires
            .iter()
            .any(|w| w.target_node == dist_stage && w.target_port == "drive"),
        "`wob -> lead_dist.drive` must target Distortion tail `.drive`"
    );
    assert!(
        sg.wires
            .iter()
            .any(|w| w.target_node == sat_stage && w.target_port == "drive"),
        "`wob -> lead_sat.drive` must target Saturation tail `.drive`"
    );
    for root_synth in ["lead_dist", "lead_sat"] {
        if let Some(&root_nid) = ids.get(root_synth) {
            assert!(
                !sg.wires
                    .iter()
                    .any(|w| w.target_node == root_nid && w.target_port == "timbre"),
                "FX tail `.drive` must NOT be stolen onto `{root_synth}.timbre`"
            );
        }
    }

    let drv_filter_nid = ids
        .get("b_drv_filter")
        .copied()
        .unwrap_or_else(|| panic!("Missing `b_drv_filter`"));
    assert!(
        sg.wires
            .iter()
            .any(|w| w.target_node == drv_filter_nid && w.target_port == "drive"),
        "`wob -> b_drv.drv` on FX-chained Bass must mirror onto `b_drv_filter.drive`"
    );

    for iso_filter in ["b_tim_in_filter", "b_tim_ext_filter"] {
        if let Some(&fid) = ids.get(iso_filter) {
            assert!(
                !sg.wires
                    .iter()
                    .any(|w| w.target_node == fid && w.target_port == "drive"),
                "Explicit `timbre` modulation must NOT wire onto `{iso_filter}.drive`"
            );
        }
    }

    let in_cut_fid = ids
        .get("b_in_cut_filter")
        .copied()
        .unwrap_or_else(|| panic!("Missing `b_in_cut_filter`"));
    let cut_wire_count = sg
        .wires
        .iter()
        .filter(|w| w.target_node == in_cut_fid && w.target_port == "cutoff")
        .count();
    assert_eq!(
        cut_wire_count, 1,
        "Inline `cutoff:` LFO must wire exactly 1 cable into `b_in_cut_filter.cutoff`, got {cut_wire_count}"
    );
}

#[test]
fn test_r44_f02_resample_notes_comma_polyrhythm_layers_play_in_parallel() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "src_poly = PolySynth(#sine, attack: 1ms, sustain: 1.0, release: 5ms, gain: -6db)\n",
        "bounced = resample(src_poly, dur: 1bar, notes: [A3 ~*3, <C4 E4 G4> ~ _ _])\n",
        r#"#s 1bar {
    src_poly [_] ; bounced [C3:1bar]
}
"#,
        r#"song {
    #s
}
"#,
    );
    let graph = compile_clean_str(src);
    let sb = lookup_node_sample_buffer(&graph, "bounced");
    let ch = sb.channels.max(1);
    let frames = sb.data.len() / ch;

    let tail_rms =
        slice_rms(&sb.data[(frames * PCT_77 / PCT_100) * ch..(frames * PCT_95 / PCT_100) * ch]);
    assert!(
        tail_rms > MIN_TAIL_AUDIBLE_RMS,
        "`A3 ~*3` layer must sustain across all 4 beats: tail [77%..95%] RMS={tail_rms:.6}"
    );
    let tail_a3 = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        A3_HZ_F64,
        frames * PCT_77 / PCT_100,
        frames * PCT_95 / PCT_100,
    );
    assert!(
        tail_a3 > MIN_DFT_TONE_MAG,
        "`A3 ~*3` fundamental (220 Hz) missing in tail [77%..95%]: mag={tail_a3:.6}"
    );

    let chord_early = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        E4_HZ_F64,
        frames * PCT_5 / PCT_100,
        frames * PCT_45 / PCT_100,
    ) + dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        G4_HZ_F64,
        frames * PCT_5 / PCT_100,
        frames * PCT_45 / PCT_100,
    );
    let chord_late = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        E4_HZ_F64,
        frames * PCT_55 / PCT_100,
        frames * PCT_72 / PCT_100,
    ) + dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        G4_HZ_F64,
        frames * PCT_55 / PCT_100,
        frames * PCT_72 / PCT_100,
    );
    assert!(
        chord_early > MIN_DFT_TONE_MAG && chord_early > chord_late * PARALLEL_CHORD_EARLY_RATIO,
        "`<C4 E4 G4> ~ _ _` must play at beats 0..2 in parallel with `A3`, got early={chord_early:.5}, late={chord_late:.5}"
    );
}

#[test]
fn test_r44_f02_resample_notes_nested_substep_polyrhythm_schedules_parallel_window() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "src_nest = PolySynth(#sine, attack: 1ms, sustain: 1.0, release: 5ms, gain: -6db)\n",
        "bounced_nest = resample(src_nest, dur: 1bar, notes: [C3 [E4 G4, B4 C4 A4]])\n",
        r#"#s 1bar {
    src_nest [_] ; bounced_nest [C3:1bar]
}
"#,
        r#"song {
    #s
}
"#,
    );
    let graph = compile_clean_str(src);
    let sb = lookup_node_sample_buffer(&graph, "bounced_nest");
    let ch = sb.channels.max(1);
    let frames = sb.data.len() / ch;

    let half1_c3 = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        C3_HZ_F64,
        frames * PCT_5 / PCT_100,
        frames * PCT_45 / PCT_100,
    );
    let half2_e4 = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        E4_HZ_F64,
        frames * PCT_52 / PCT_100,
        frames * PCT_64 / PCT_100,
    );
    let half2_b4 = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        B4_HZ_F64,
        frames * PCT_52 / PCT_100,
        frames * PCT_64 / PCT_100,
    );
    let half2_g4_early = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        G4_HZ_F64,
        frames * PCT_52 / PCT_100,
        frames * PCT_64 / PCT_100,
    );
    let half2_e4_late = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        E4_HZ_F64,
        frames * PCT_77 / PCT_100,
        frames * PCT_95 / PCT_100,
    );
    let half2_g4_late = dft_mag_ch0(
        &sb.data,
        ch,
        sb.sample_rate,
        G4_HZ_F64,
        frames * PCT_77 / PCT_100,
        frames * PCT_95 / PCT_100,
    );
    assert!(
        half1_c3 > MIN_DFT_TONE_MAG,
        "Expected outer step 0 `C3` on [0%..50%), got C3 mag={half1_c3:.5}"
    );
    assert!(
        half2_e4 > MIN_DFT_TONE_MAG
            && half2_b4 > MIN_DFT_TONE_MAG
            && half2_e4 > half2_g4_early * PARALLEL_CHORD_EARLY_RATIO
            && half2_g4_late > half2_e4_late * PARALLEL_CHORD_EARLY_RATIO,
        "Nested polyrhythm `[E4 G4, B4 C4 A4]` on [50%..100%) must step `E4 -> G4` in parallel with `B4 -> C4 -> A4`, not play all pitches as a simultaneous chord: early(E4={half2_e4:.5}, B4={half2_b4:.5}, G4={half2_g4_early:.5}), late(G4={half2_g4_late:.5}, E4={half2_e4_late:.5})"
    );
}

#[test]
fn test_r44_f03_resample_notes_fractional_step_divisions_preserve_exact_spans() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "src_frac = PolySynth(#sine, attack: 1ms, sustain: 1.0, release: 5ms, gain: -6db)\n",
        "bounced_frac = resample(src_frac, dur: 1bar, notes: [A3 ~/2 _/2 C4])\n",
        "bounced_div = resample(src_frac, dur: 1bar, notes: [A3/2 C4/2 _])\n",
        r#"#s 1bar {
    src_frac [_] ; bounced_frac [C3:1bar] ; bounced_div [C3:1bar]
}
"#,
        r#"song {
    #s
}
"#,
    );
    let graph = compile_clean_str(src);
    let sb_frac = lookup_node_sample_buffer(&graph, "bounced_frac");
    let ch = sb_frac.channels.max(1);
    let frames = sb_frac.data.len() / ch;

    let rest_window_rms = slice_rms(
        &sb_frac.data[(frames * PCT_55 / PCT_100) * ch..(frames * PCT_64 / PCT_100) * ch],
    );
    let c4_onset_mag = dft_mag_ch0(
        &sb_frac.data,
        ch,
        sb_frac.sample_rate,
        C4_HZ_F64,
        frames * PCT_68 / PCT_100,
        frames * PCT_74 / PCT_100,
    );
    assert!(
        c4_onset_mag > MIN_DFT_TONE_MAG,
        "`[A3 ~/2 _/2 C4]` must place `C4` at 66.7% (2/3 bar), got [68%..74%] C4 mag={c4_onset_mag:.5} (rest_rms={rest_window_rms:.5})"
    );

    let sb_div = lookup_node_sample_buffer(&graph, "bounced_div");
    let frames_div = sb_div.data.len() / sb_div.channels.max(1);
    let c4_q2_mag = dft_mag_ch0(
        &sb_div.data,
        sb_div.channels.max(1),
        sb_div.sample_rate,
        C4_HZ_F64,
        frames_div * PCT_30 / PCT_100,
        frames_div * PCT_45 / PCT_100,
    );
    assert!(
        c4_q2_mag > MIN_DFT_TONE_MAG,
        "`[A3/2 C4/2 _]` must place `C4/2` on [25%..50%), got [30%..45%] C4 mag={c4_q2_mag:.5}"
    );
}

#[test]
fn test_r44_f04_lens_and_track_stem_drive_bounds_ssot_with_fx_blast_radius() {
    for module_name in ["Bass", "PolySynth", "Noise", "Sample", "LadderFilter"] {
        let (min_v, max_v, _, _, _) = infer_parameter_bounds(module_name, "drive", None);
        assert!(
            (min_v - VIBE_DRIVE_MIN).abs() <= BOUNDS_EPS
                && (max_v - VIBE_DRIVE_MAX).abs() <= BOUNDS_EPS,
            "`infer_parameter_bounds({module_name:?}, \"drive\", None)` expected 0..=10, got {min_v}..={max_v}"
        );
    }
    for (fx_name, exp_max) in [
        ("Distortion", FX_DISTORTION_DRIVE_MAX),
        ("Saturation", FX_NORM_DRIVE_MAX),
        ("ZdfFilter", ZDF_DRIVE_MAX_DB),
    ] {
        let (min_v, max_v, _, _, _) = infer_parameter_bounds(fx_name, "drive", None);
        assert!(
            (min_v - VIBE_DRIVE_MIN).abs() <= BOUNDS_EPS && (max_v - exp_max).abs() <= BOUNDS_EPS,
            "`infer_parameter_bounds({fx_name:?}, \"drive\", None)` must preserve 0..={exp_max}, got {min_v}..={max_v}"
        );
    }

    let base_src = r#"bpm: 120
b = Bass(cutoff: 900hz)
"#;
    let set_25 = set_track_drive_in_source(base_src, "b", SCRUB_TEST_DRIVE_25);
    assert!(
        set_25.contains("b.drive(2.5)"),
        "`set_track_drive_in_source(..., 2.5)` must emit `b.drive(2.5)`, got: {set_25}"
    );
    let set_clamped_hi = set_track_drive_in_source(&set_25, "b", SCRUB_TEST_DRIVE_OVER_MAX);
    assert!(
        set_clamped_hi.contains("b.drive(10)"),
        "`set_track_drive_in_source(..., 12.5)` must clamp to `10`, got: {set_clamped_hi}"
    );
    let set_clamped_lo = set_track_drive_in_source(&set_clamped_hi, "b", SCRUB_TEST_DRIVE_NEG);
    assert!(
        set_clamped_lo.contains("b.drive(0)"),
        "`set_track_drive_in_source(..., -1.5)` must clamp to `0`, got: {set_clamped_lo}"
    );

    assert_in_code_drive_lens_bounds();
}

fn assert_in_code_drive_lens_bounds() {
    let lens_src = concat!(
        "bpm: 120\n",
        "b_hd = Bass(cutoff: 900hz, res: 0.25, drive: 2.5, gain: -6db)\n",
        "n_hd = Noise(#pink, cutoff: 800hz, res: 0.25, drive: 6.0, gain: -6db)\n",
        "lf_hd = LadderFilter(cutoff: 900hz, res: 0.25, drive: 6.0)\n",
        "zdf_hd = ZdfFilter(mode: #sallen_key, cutoff: 1.5khz, res: 0.4, drive: 6.0)\n",
        "d_fx = Pulse(gain: -6db).distortion(#tube, drive: 0.35, mix: 0.5)\n",
        "s_fx = Saw(gain: -6db).saturate(type: #tape, drive: 0.4, mix: 0.6)\n",
    );
    let tokens = match Lexer::new(lens_src).tokenize() {
        Ok(toks) => toks,
        Err(err) => panic!("Lexer failed on lens_src: {err}"),
    };
    let values = extract_in_code_values(lens_src, &tokens);

    let find_drive_max = |owner_prefix: &str| -> f64 {
        values
            .iter()
            .find(|v| {
                v.kind == InCodeTokenKind::NumberUnit
                    && v.param_name == "drive"
                    && v.owner_id.starts_with(owner_prefix)
            })
            .map_or(SENTINEL_MISSING_F64, |v| v.max_value)
    };

    for (owner, exp_max) in [
        ("b_hd", VIBE_DRIVE_MAX),
        ("n_hd", VIBE_DRIVE_MAX),
        ("lf_hd", VIBE_DRIVE_MAX),
        ("zdf_hd", ZDF_DRIVE_MAX_DB),
        ("d_fx", FX_DISTORTION_DRIVE_MAX),
        ("s_fx", FX_NORM_DRIVE_MAX),
    ] {
        let got_max = find_drive_max(owner);
        assert!(
            (got_max - exp_max).abs() <= BOUNDS_EPS,
            "Owner `{owner}` drive lens expected max={exp_max}, got {got_max} (lenses: {values:?})"
        );
    }

    let b_lens = values
        .iter()
        .find(|v| v.owner_id == "b_hd" && v.param_name == "drive")
        .unwrap_or_else(|| panic!("Missing `b_hd.drive` lens"));
    match apply_value_scrub(
        lens_src,
        b_lens.span.start_byte,
        b_lens.span.end_byte,
        b_lens.max_value,
        b_lens.unit.as_deref(),
    ) {
        Ok(ed) => assert!(
            ed.new_source.contains("drive: 10"),
            "Scrubbing `b_hd.drive` to max_value must write `10`, got:\n{}",
            ed.new_source
        ),
        Err(err) => panic!("Scrubbing `b_hd.drive` failed: {err}"),
    }
}
