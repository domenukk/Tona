//! `ML.70c` Round-43 Gate R regression suite covering `R43-F01` .. `R43-F06`:
//! - `R43-F01`: $C^0$-continuous strictly monotonic `drive` `[0.0 ..= 10.0]` across `LadderFilter`,
//!   companion-filtered archetypes, section ramps, macros, and `PolySynth.timbre`.
//! - `R43-F02`: Top-level `SPEC.md` §5.1 comma polyrhythm `[a b, c d e]` (`drums [kick snare, hat hat hat]`)
//!   emits parallel polyrhythm layers while keeping `[1, 2, 3]` / `[[0, 1], [2, 3]]` as plain arrays.
//! - `R43-F03`: Numeric slice fractional step division `N/D` (`1/2`, `2/2`, `0/2`) in sampler slice
//!   patterns (`smp [0 ~/2 _/2 1/2 2/2]` and `smp [0 ~/2 _/2, 1/2 2/2]`).
//! - `R43-F04`: `song_overlap.rs` preserves exact original curve coordinates (`orig_start_beat`,
//!   `orig_from`, `orig_end_beat`, `orig_to`) when splitting `#smooth` / `#log` section ramps.
//! - `R43-F05`: Companion-filtered generators (`Noise`, `Additive`, `ModalSynth`, `Sample`, `Audio`,
//!   `Wavetable`, `Fm`) enforce `[0.0 ..= 10.0]` `drive` range diagnostics.
//! - `R43-F06`: Inline LFO modulation on `drive:` (`Bass(drive: 0.5 + Lfo(2hz)*0.4)` and clones)
//!   mirrors onto companion `{name}_filter.drive` without affecting explicit `timbre:` modulation.

use std::path::{Path, PathBuf};

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile, compile_file, format_script,
    formatter::tona_fmt,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const FRAMES_HALF_BEAT_120BPM_48K: usize = 12_000;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const BEAT_8_5_FRAMES_120BPM_48K: usize =
    8 * FRAMES_ONE_BEAT_120BPM_48K + FRAMES_HALF_BEAT_120BPM_48K;
const BEAT_9_5_FRAMES_120BPM_48K: usize =
    9 * FRAMES_ONE_BEAT_120BPM_48K + FRAMES_HALF_BEAT_120BPM_48K;

const ZERO_F32: f32 = 0.0;
const HALF_F32: f32 = 0.5;
const SENTINEL_MISSING_F32: f32 = -999.0;
const SENTINEL_MISSING_F64: f64 = -999.0;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const PCM_FMT_TOL: f32 = 1.0e-6;
const PARAM_TOL_F32: f32 = 0.04;
const PARAM_TOL_F64: f64 = 1.0e-4;
const RAMP_ABS_TOL_F32: f32 = 0.012;
const QUERY_ABS_TOL_F64: f64 = 0.012;
const ONSET_TOL_BEATS: f64 = 1.0e-3;
const STEP_DUR_TOL_BEATS: f64 = 1.0e-3;
const MONOTONIC_MIN_STEP_F32: f32 = 1.0e-4;
const MONOTONIC_MIN_STEP_F64: f64 = 1.0e-4;

const WAV_TONE_HZ: f32 = 330.0;
const WAV_AMP_I16: f32 = 6_000.0;
const EXPECTED_LFO_BASELINE_DRIVE_150: f32 = 1.50;
const EXPECTED_POLYSYNTH_TIMBRE_AT_25: f64 = 0.875;
const EXPLICIT_TIMBRE_90: f64 = 0.90;
const EXPECTED_POST_LANE_MIX_85: f32 = 0.85;
const EXPECTED_POST_LANE_MIX_85_F64: f64 = 0.85;
const EXPECTED_HALF_STEP_GATED_DUR: f64 = 0.1125;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(sub: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tona_ml70c_r43_{}_{sub}", std::process::id()));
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
    let data_bytes = (frames * 4) as u32;
    let mut bytes = Vec::with_capacity(44 + data_bytes as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36_u32 + data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&WAV_SR_48K.to_le_bytes());
    bytes.extend_from_slice(&(WAV_SR_48K * 4).to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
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

fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    ((sum_sq / (samples.len() as f64)).sqrt()) as f32
}

fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_F32 * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

fn max_abs_diff(lhs: &[f32], rhs: &[f32]) -> f32 {
    lhs.iter()
        .zip(rhs)
        .map(|(&a, &b)| (a - b).abs())
        .fold(ZERO_F32, f32::max)
}

fn compile_filtered(src: &str, allow_overlap: bool) -> CompiledGraph {
    let res = compile(src);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING
                    && !d.message.contains("W011:")
                    && !(allow_overlap && d.message.contains("Overlapping automation for")))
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

fn render_stereo(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|x| x.is_finite()),
        "Rendered non-finite audio samples"
    );
    stereo
}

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

fn collect_note_events(
    graph: &CompiledGraph,
    target: &str,
    max_beat: f64,
) -> Vec<(f64, i32, f64, f64)> {
    let mut events: Vec<(f64, i32, f64, f64)> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == target && e.event_type == "note_on" && e.time_in_beats < max_beat
        })
        .map(|e| {
            let midi = e
                .params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(-1.0)
                .round() as i32;
            let dur = e
                .params
                .get("duration_beats")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let vel = e
                .params
                .get("velocity")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            (e.time_in_beats, midi, dur, vel)
        })
        .collect();
    events.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    events
}

fn expected_c0_ladder_drive(d: f32) -> f32 {
    if d <= 0.0 {
        1.0
    } else if d <= 1.0 {
        1.0 + d
    } else if d < 2.5 {
        2.0 + (d - 1.0) / 3.0
    } else {
        d
    }
}

#[test]
fn test_r43_f01_c0_continuous_strictly_monotonic_drive_across_ladder_filter_and_polysynth_timbre() {
    let drive_points: [f32; 9] = [0.0, 0.25, 0.75, 1.0, 1.25, 1.75, 2.5, 6.0, 10.0];
    let mut prev_ladder = -1.0_f32;
    let mut prev_timbre = -1.0_f64;

    for d in drive_points {
        let src = format!(
            concat!(
                r#"bpm: 120
mastering: #raw
automix: off
"#,
                "b = Bass(cutoff: 900hz, res: 0.25, drive: {d}, filter_env_amount: 0, pitch_drift: 0, gain: -8db)\n",
                "ps = PolySynth(#saw, cutoff: 900hz, res: 0.25, drive: {d}, gain: -8db)\n",
                "ps_exp = PolySynth(#saw, cutoff: 900hz, res: 0.25, timbre: 0.90, gain: -8db)\n",
                r#"lf = LadderFilter(cutoff: 900hz, res: 0.25, drive: {d})
s_in = Saw(gain: -8db)
s_in -> lf -> out
"#,
                r#"#s 1bar {{ b [C3:1bar] ; ps [E3:1bar] ; ps_exp [G3:1bar] ; s_in [C3:1bar] }}
song {{ #s }}
"#,
            ),
            d = d
        );
        let graph = compile_filtered(&src, false);
        let ps_timbre = graph
            .nodes
            .get("ps")
            .and_then(|n| n.params.get("timbre"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(SENTINEL_MISSING_F64);
        assert!(
            ps_timbre > prev_timbre + MONOTONIC_MIN_STEP_F64,
            "PolySynth(drive: {d}) timbre must strictly increase: got {ps_timbre:.4} after {prev_timbre:.4}"
        );
        if (d - 2.5).abs() <= 1.0e-5 {
            assert!(
                (ps_timbre - EXPECTED_POLYSYNTH_TIMBRE_AT_25).abs() <= PARAM_TOL_F64,
                "Expected PolySynth timbre=0.875 at drive=2.5, got {ps_timbre:.5}"
            );
        }
        let explicit_timbre = graph
            .nodes
            .get("ps_exp")
            .and_then(|n| n.params.get("timbre"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(SENTINEL_MISSING_F64);
        assert!(
            (explicit_timbre - EXPLICIT_TIMBRE_90).abs() <= PARAM_TOL_F64,
            "Explicit `timbre: 0.90` must remain 1:1, got {explicit_timbre:.5}"
        );
        prev_timbre = ps_timbre;

        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(graph, false);
        rt.play();
        assert_eq!(
            rt.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
            FRAMES_HALF_BEAT_120BPM_48K
        );
        let exp_lad = expected_c0_ladder_drive(d);
        for node_id in ["b_filter", "lf"] {
            let got = read_live_param(&rt, node_id, "drive");
            assert!(
                (got - exp_lad).abs() <= PARAM_TOL_F32,
                "drive={d} `{node_id}` expected {exp_lad:.4}, got {got:.4}"
            );
        }
        let cur_lad = read_live_param(&rt, "b_filter", "drive");
        assert!(
            cur_lad > prev_ladder + MONOTONIC_MIN_STEP_F32,
            "LadderFilter drive must strictly increase at d={d}: got {cur_lad:.4} after {prev_ladder:.4}"
        );
        prev_ladder = cur_lad;
    }

    assert_continuous_drive_ramp_and_macro_monotonic();
}

fn assert_continuous_drive_ramp_and_macro_monotonic() {
    let ramp_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "b_rmp = Bass(cutoff: 900hz, res: 0.25, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -8db)\n",
        "b_mac = Bass(cutoff: 900hz, res: 0.25, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -8db)\n",
        "macro heat = 0.0 { b_mac.drive: 0.0..2.5 }\n",
        r#"#s 1bar {
    b_rmp [G3:1bar] ; b_rmp.drive 0.0 -> 2.5 #lin over 1bar
    b_mac [E3:1bar]
}
"#,
        r#"song {
    #s
    heat 1: 0.0 2: 1.0 #lin
}
"#,
    );
    let graph = compile_filtered(ramp_src, false);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let mut rmp_trace = Vec::new();
    let mut mac_trace = Vec::new();
    let mut poly_trace = Vec::new();
    for _ in 0..8 {
        assert_eq!(
            rt.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
            FRAMES_HALF_BEAT_120BPM_48K
        );
        rmp_trace.push(read_live_param(&rt, "b_rmp_filter", "drive"));
        mac_trace.push(read_live_param(&rt, "b_mac_filter", "drive"));
        poly_trace.push(read_live_param(&rt, "b_rmp", "timbre"));
    }
    assert!(
        rmp_trace
            .windows(2)
            .all(|w| w[1] > w[0] + MONOTONIC_MIN_STEP_F32),
        "`b_rmp.drive 0.0 -> 2.5 #lin` must be strictly increasing, got: {rmp_trace:?}"
    );
    assert!(
        mac_trace
            .windows(2)
            .all(|w| w[1] > w[0] + MONOTONIC_MIN_STEP_F32),
        "`macro heat {{ b_mac.drive: 0.0..2.5 }}` must be strictly increasing, got: {mac_trace:?}"
    );
    assert!(
        poly_trace
            .windows(2)
            .all(|w| w[1] > w[0] + MONOTONIC_MIN_STEP_F32),
        "`b_rmp` PolySynth.timbre must be strictly increasing across 0.0..2.5, got: {poly_trace:?}"
    );
}

#[test]
fn test_r43_f02_top_level_comma_polyrhythm_layers_per_spec_section_5_1() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "plain = [1, 2, 3]\n",
        "nested = [[0, 1], [2, 3]]\n",
        "assert_eq(plain[0], 1)\n",
        "assert_eq(plain[2], 3)\n",
        "assert_eq(nested[0][1], 1)\n",
        "assert_eq(nested[1][1], 3)\n",
        "drums = Drum(kit: #punchy_dance, gain: -4db)\n",
        r#"#s 1bar {
    drums [kick snare, hat hat hat]
}
"#,
        r#"song {
    #s
}
"#,
    );
    let fmt1 = format_script(src);
    assert_eq!(
        format_script(&fmt1),
        fmt1,
        "format_script must be idempotent"
    );
    assert_eq!(tona_fmt(src), fmt1, "tona_fmt must match format_script");

    let g_orig = compile_filtered(src, false);
    let g_fmt = compile_filtered(&fmt1, false);
    let events = collect_note_events(&g_orig, "drums", 0.25);
    let pitches: Vec<i32> = events.iter().map(|e| e.1).collect();
    assert_eq!(
        pitches,
        vec![36, 42, 42, 38, 42],
        "Top-level `[kick snare, hat hat hat]` must fire 2-over-3 polyrhythm in <0.25 beats, got {events:?}"
    );

    let st_orig = render_stereo(g_orig, FRAMES_FOUR_BEATS_120BPM_48K);
    let st_fmt = render_stereo(g_fmt, FRAMES_FOUR_BEATS_120BPM_48K);
    assert!(stereo_rms(&st_orig) > MIN_AUDIBLE_RMS);
    let diff = max_abs_diff(&st_orig.0, &st_fmt.0).max(max_abs_diff(&st_orig.1, &st_fmt.1));
    assert!(diff <= PCM_FMT_TOL, "Formatter PCM drift: {diff:.6}");
}

#[test]
fn test_r43_f03_numeric_slice_fractional_step_division_in_sampler_slice_patterns() {
    let guard = TempDirGuard::new("f03_slice_div");
    write_stereo_sine_wav(
        &guard.path.join("audio/chop.wav"),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let flat_path = guard.path.join("flat_slice.tona");
    let flat_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "fracs = [1/2, 3/4]\n",
        "assert_eq(fracs[0], 0.5)\n",
        "assert_eq(fracs[1], 0.75)\n",
        "smp = Sample(\"chop.wav\", gain: -4db).slice(4)\n",
        r#"#s 1bar {
    smp [0 ~/2 _/2 1/2 2/2]
}
"#,
        r#"song {
    #s
}
"#,
    );
    if let Err(err) = std::fs::write(&flat_path, flat_src) {
        panic!("write flat_slice.tona: {err}");
    }
    let g_flat = compile_file_clean(&flat_path);
    let ev_flat = collect_note_events(&g_flat, "smp", 0.75);
    let flat_pitches: Vec<i32> = ev_flat.iter().map(|e| e.1).collect();
    assert_eq!(
        flat_pitches,
        vec![36, 37, 38],
        "Expected slices [0, 1, 2] -> MIDI [36, 37, 38], got {ev_flat:?}"
    );
    for (got, exp_onset) in ev_flat.iter().zip([0.0, 0.50, 0.625]) {
        assert!(
            (got.0 - exp_onset).abs() <= ONSET_TOL_BEATS,
            "Flat slice `/2` onset mismatch: expected {exp_onset}, got {got:?}"
        );
    }
    for slice_ev in &ev_flat[1..] {
        assert!(
            (slice_ev.2 - EXPECTED_HALF_STEP_GATED_DUR).abs() <= STEP_DUR_TOL_BEATS,
            "Expected half-step gated duration ~0.1125, got {slice_ev:?}"
        );
    }

    let poly_path = guard.path.join("poly_slice.tona");
    let poly_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "smp = Sample(\"chop.wav\", gain: -4db).slice(4)\n",
        r#"#s 1bar {
    smp [0 ~/2 _/2, 1/2 2/2]
}
"#,
        r#"song {
    #s
}
"#,
    );
    if let Err(err) = std::fs::write(&poly_path, poly_src) {
        panic!("write poly_slice.tona: {err}");
    }
    let g_poly = compile_file_clean(&poly_path);
    let ev_poly = collect_note_events(&g_poly, "smp", 0.25);
    let poly_pitches: Vec<i32> = ev_poly.iter().map(|e| e.1).collect();
    assert_eq!(
        poly_pitches,
        vec![36, 37, 38],
        "Polyrhythm + slice `/2` expected MIDI [36, 37, 38] in <0.25, got {ev_poly:?}"
    );
    for (got, exp_onset) in ev_poly.iter().zip([0.0, 0.0, 0.125]) {
        assert!(
            (got.0 - exp_onset).abs() <= ONSET_TOL_BEATS,
            "Polyrhythm slice `/2` onset mismatch: expected {exp_onset}, got {got:?}"
        );
    }
}

fn sample_reverb_mix_at_frames(graph: CompiledGraph, frames: usize) -> f32 {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_eq!(rt.process_block(frames).0.len(), frames);
    let rev_name = rt
        .name_to_node_id
        .keys()
        .find(|k| k.contains("reverb"))
        .cloned()
        .unwrap_or_else(|| "reverb".to_string());
    read_live_param(&rt, &rev_name, "mix")
}

#[test]
fn test_r43_f04_song_overlap_preserves_exact_nonlinear_curve_coordinates_on_split_section_ramps() {
    let ov1_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "vox = Sine(gain: -4db).reverb(mix: 0.0)\n",
        "#sec 1bar { vox [C3:1bar] ; vox.reverb.mix 0.0 -> 1.0 #smooth over 1bar }\n",
        r#"song {
    #sec
    vox.reverb.mix 1.3: 0.90
}
"#,
    );
    let ref1_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "vox = Sine(gain: -4db).reverb(mix: 0.0)\n",
        "#sec 1bar { vox [C3:1bar] ; vox.reverb.mix 0.0 -> 1.0 #smooth over 1bar }\n",
        "song { #sec }\n",
    );
    let g_ov1 = compile_filtered(ov1_src, true);
    let g_ref1 = compile_filtered(ref1_src, false);
    let rt_b1 = sample_reverb_mix_at_frames(g_ov1.clone(), FRAMES_ONE_BEAT_120BPM_48K);
    let rt_b1_ref = sample_reverb_mix_at_frames(g_ref1.clone(), FRAMES_ONE_BEAT_120BPM_48K);
    let pq_b1 = g_ov1
        .param_at_beat("vox", "reverb.mix", 1.0)
        .unwrap_or(SENTINEL_MISSING_F64);
    let pq_b1_ref = g_ref1
        .param_at_beat("vox", "reverb.mix", 1.0)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (rt_b1 - rt_b1_ref).abs() <= RAMP_ABS_TOL_F32
            && (pq_b1 - pq_b1_ref).abs() <= QUERY_ABS_TOL_F64,
        "1bar `#smooth` split @ beat 1.0 squashed curve: RT={rt_b1:.4} (ref {rt_b1_ref:.4}), query={pq_b1:.4} (ref {pq_b1_ref:.4})"
    );

    let ov25_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "vox = Sine(gain: -4db).reverb(mix: 0.0)\n",
        "#sec 1bar { vox [C3:1bar] ; vox.reverb.mix 0.0 -> 1.0 #smooth over 1bar }\n",
        "#tail 1bar { vox [_] }\n",
        r#"song {
    #sec 1 dur: 2.5bars
    #tail 4
    vox.reverb.mix 3.2: 0.85
}
"#,
    );
    let ref25_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "vox = Sine(gain: -4db).reverb(mix: 0.0)\n",
        "#sec 1bar { vox [C3:1bar] ; vox.reverb.mix 0.0 -> 1.0 #smooth over 1bar }\n",
        "#tail 1bar { vox [_] }\n",
        r#"song {
    #sec 1 dur: 3bars
    #tail 4
}
"#,
    );
    let g_ov25 = compile_filtered(ov25_src, true);
    let g_ref25 = compile_filtered(ref25_src, false);
    let rt_pre = sample_reverb_mix_at_frames(g_ov25.clone(), BEAT_8_5_FRAMES_120BPM_48K);
    let rt_pre_ref = sample_reverb_mix_at_frames(g_ref25.clone(), BEAT_8_5_FRAMES_120BPM_48K);
    let pq_pre = g_ov25
        .param_at_beat("vox", "reverb.mix", 8.5)
        .unwrap_or(SENTINEL_MISSING_F64);
    let pq_pre_ref = g_ref25
        .param_at_beat("vox", "reverb.mix", 8.5)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (rt_pre - rt_pre_ref).abs() <= RAMP_ABS_TOL_F32
            && (pq_pre - pq_pre_ref).abs() <= QUERY_ABS_TOL_F64,
        "dur:2.5bars `#smooth` split @ beat 8.5 squashed curve: RT={rt_pre:.4} (ref {rt_pre_ref:.4}), query={pq_pre:.4} (ref {pq_pre_ref:.4})"
    );
    let rt_post = sample_reverb_mix_at_frames(g_ov25.clone(), BEAT_9_5_FRAMES_120BPM_48K);
    let pq_post = g_ov25
        .param_at_beat("vox", "reverb.mix", 9.5)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (rt_post - EXPECTED_POST_LANE_MIX_85).abs() <= RAMP_ABS_TOL_F32
            && (pq_post - EXPECTED_POST_LANE_MIX_85_F64).abs() <= QUERY_ABS_TOL_F64,
        "Post-lane @ beat 9.5 expected 0.85: RT={rt_post:.4}, query={pq_post:.4}"
    );
    assert_mid_ramp_right_half_preserves_orig_start_and_from();
}

fn assert_mid_ramp_right_half_preserves_orig_start_and_from() {
    const BEAT_6_FRAMES_120BPM_48K: usize = 6 * FRAMES_ONE_BEAT_120BPM_48K;
    let mid_ov_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "vox = Sine(gain: -4db).reverb(mix: 0.0)\n",
        "#sec 2bars { vox [C3:2bars] ; vox.reverb.mix 0.0 -> 1.0 #smooth over 2bars }\n",
        r#"song {
    #sec
    vox.reverb.mix 1.3: 0.90 2.1: 0.90
}
"#,
    );
    let mid_ref_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "vox = Sine(gain: -4db).reverb(mix: 0.0)\n",
        "#sec 2bars { vox [C3:2bars] ; vox.reverb.mix 0.0 -> 1.0 #smooth over 2bars }\n",
        "song { #sec }\n",
    );
    let g_mid_ov = compile_filtered(mid_ov_src, true);
    let g_mid_ref = compile_filtered(mid_ref_src, false);
    let rt_b6 = sample_reverb_mix_at_frames(g_mid_ov.clone(), BEAT_6_FRAMES_120BPM_48K);
    let rt_b6_ref = sample_reverb_mix_at_frames(g_mid_ref.clone(), BEAT_6_FRAMES_120BPM_48K);
    let pq_b6 = g_mid_ov
        .param_at_beat("vox", "reverb.mix", 6.0)
        .unwrap_or(SENTINEL_MISSING_F64);
    let pq_b6_ref = g_mid_ref
        .param_at_beat("vox", "reverb.mix", 6.0)
        .unwrap_or(SENTINEL_MISSING_F64);
    assert!(
        (rt_b6 - rt_b6_ref).abs() <= RAMP_ABS_TOL_F32
            && (pq_b6 - pq_b6_ref).abs() <= QUERY_ABS_TOL_F64,
        "2bars `#smooth` right_ev continuation @ beat 6.0 mismatch: RT={rt_b6:.4} (ref {rt_b6_ref:.4}), query={pq_b6:.4} (ref {pq_b6_ref:.4})"
    );
}

#[test]
fn test_r43_f05_companion_filtered_generators_enforce_zero_to_ten_drive_bounds() {
    let guard = TempDirGuard::new("f05_drive_bounds");
    write_stereo_sine_wav(
        &guard.path.join("audio/hit.wav"),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    write_stereo_sine_wav(
        &guard.path.join("audio/loop.wav"),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let invalid_ctors = [
        (
            "Noise(drive: -0.1)",
            "Noise(#pink, cutoff: 900hz, drive: -0.1)",
        ),
        (
            "Noise(drive: 12.0)",
            "Noise(#pink, cutoff: 900hz, drive: 12.0)",
        ),
        (
            "Additive(drive: -0.1)",
            "Additive(partials: 6, cutoff: 900hz, drive: -0.1)",
        ),
        (
            "Additive(drive: 12.0)",
            "Additive(partials: 6, cutoff: 900hz, drive: 12.0)",
        ),
        (
            "ModalSynth(drive: 12.0)",
            "ModalSynth(brightness: 0.5, cutoff: 900hz, drive: 12.0)",
        ),
        (
            "Sample(drive: -0.1)",
            "Sample(\"hit.wav\", cutoff: 900hz, drive: -0.1)",
        ),
        (
            "Sample(drive: 12.0)",
            "Sample(\"hit.wav\", cutoff: 900hz, drive: 12.0)",
        ),
        (
            "Audio(drive: 12.0)",
            "Audio(\"loop.wav\", cutoff: 900hz, drive: 12.0)",
        ),
        (
            "Wavetable(drive: 12.0)",
            "Wavetable(cutoff: 900hz, drive: 12.0)",
        ),
        ("Fm(drive: 12.0)", "Fm(cutoff: 900hz, drive: 12.0)"),
    ];

    for (idx, (label, ctor)) in invalid_ctors.into_iter().enumerate() {
        let p = guard.path.join(format!("invalid_{idx}.tona"));
        let body = if label.starts_with("Audio(") {
            format!(
                r#"bpm: 120
x = {ctor}
#s 1bar {{ x "loop.wav" }}
song {{ #s }}
"#
            )
        } else {
            format!(
                r#"bpm: 120
x = {ctor}
#s 1bar {{ x [C3:1bar] }}
song {{ #s }}
"#
            )
        };
        if let Err(err) = std::fs::write(&p, body) {
            panic!("write `{}`: {err}", p.display());
        }
        let res = compile_file(&p);
        assert!(
            res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
            "`{label}` must emit an out-of-range error diagnostic, got: {:?}",
            res.diagnostics
        );
    }

    let valid_path = guard.path.join("valid_high_drive.tona");
    let valid_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "nz = Noise(#pink, cutoff: 900hz, res: 0.25, drive: 2.5, gain: -8db)\n",
        "ad = Additive(partials: 6, cutoff: 900hz, res: 0.25, drive: 6.0, gain: -8db)\n",
        "md = ModalSynth(brightness: 0.5, cutoff: 900hz, res: 0.25, drive: 2.5, gain: -8db)\n",
        "sm = Sample(\"hit.wav\", cutoff: 900hz, res: 0.25, drive: 2.5, gain: -8db)\n",
        r#"#s 1bar { nz [C3:1bar] ; ad [E3:1bar] ; md [G3:1bar] ; sm [C4:1bar] }
song { #s }
"#,
    );
    if let Err(err) = std::fs::write(&valid_path, valid_src) {
        panic!("write valid_high_drive.tona: {err}");
    }
    let g_valid = compile_file_clean(&valid_path);
    assert!(!g_valid.nodes.is_empty());
}

#[test]
fn test_r43_f06_inline_lfo_modulation_on_polysynth_drive_mirrors_to_companion_filter_drive() {
    let src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "b_lfo = Bass(cutoff: 900hz, res: 0.25, drive: 0.5 + Lfo(2hz, shape: #sine) * 0.4, filter_env_amount: 0, pitch_drift: 0, gain: -8db)\n",
        "b0 = Bass(cutoff: 900hz, res: 0.25, drive: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -8db).chorus(0.1)\n",
        "b_clone = b0(drive: 0.5 + Lfo(2hz, shape: #sine) * 0.4)\n",
        "ps_timbre = PolySynth(#saw, cutoff: 900hz, res: 0.25, timbre: 0.5 + Lfo(2hz, shape: #sine) * 0.3, gain: -8db)\n",
        "n_lfo = Noise(#pink, cutoff: 800hz, res: 0.3, drive: 0.5 + Lfo(2hz, shape: #sine) * 0.4, gain: -8db)\n",
        r#"#s 1bar {
    b0 [_] ; b_lfo [C3:1bar] ; b_clone [E3:1bar] ; ps_timbre [G3:1bar] ; n_lfo [C3:1bar]
}
"#,
        r#"song {
    #s
}
"#,
    );
    let graph = compile_filtered(src, false);
    let (sg, ids) = compile_to_serialized_graph(&graph);

    for filter_id in ["b_lfo_filter", "b_clone_filter", "n_lfo_filter"] {
        let has_drive_wire = ids.get(filter_id).is_some_and(|&nid| {
            sg.wires
                .iter()
                .any(|w| w.target_node == nid && w.target_port == "drive")
        });
        assert!(
            has_drive_wire,
            "Expected inline `drive:` LFO modulation wire to `{filter_id}.drive`"
        );
    }

    if let Some(&ps_filter_nid) = ids.get("ps_timbre_filter") {
        let spurious_drive_wire = sg
            .wires
            .iter()
            .any(|w| w.target_node == ps_filter_nid && w.target_port == "drive");
        assert!(
            !spurious_drive_wire,
            "Explicit `timbre:` LFO modulation must NOT wire onto `ps_timbre_filter.drive`"
        );
    }

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
        FRAMES_HALF_BEAT_120BPM_48K
    );
    for filter_id in ["b_lfo_filter", "b_clone_filter"] {
        let base_drive = read_live_param(&rt, filter_id, "drive");
        assert!(
            (base_drive - EXPECTED_LFO_BASELINE_DRIVE_150).abs() <= PARAM_TOL_F32,
            "`{filter_id}` baseline drive expected 1.50, got {base_drive:.4}"
        );
    }
}
