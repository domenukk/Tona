//! `ML.70c` Round-41 Gate R regression suite covering `R41-F01` .. `R41-F06`:
//! - `R41-F01`: Method-extended track clones (`b_ext = b(...).reverb(...)`) rename companion
//!   `{tmp}_filter -> {name}_filter`, and clones introducing filter overrides on unfiltered
//!   tracks (`smp0_f = smp0(cutoff: ..., res: ...)`) attach `{name}_filter` and mirror modulation.
//! - `R41-F02`: Runtime `drive` automation lanes, section ramps, and live updates on
//!   `LadderFilter` / `{track}_filter` normalize `[0.0 .. 1.0)` drive via `1.0 + d`.
//! - `R41-F03`: Fractional rest division `_/N` (`_/2`) emits zero phantom `note_on(note <= 0.0)`
//!   events and preserves relative-walk cursor; `+2/2` / `-1/2` evaluate as relative steps.
//! - `R41-F04`: `schedule_looped_clip_events` interpolates `EVENT_AUTOMATE` `"to"` endpoints at
//!   the exact truncation fraction when non-integer `dur:` (`2.5bars`) clips a section ramp.
//! - `R41-F05`: Common `mode` voice parameter (`#poly`, `#mono`, `#legato`) compiles and wires
//!   across `Fm`, `Wavetable` (preserving `unison`), and `Sample`/`Sampler`.
//! - `R41-F06`: Symbol-tag lenses on positional constructors and parameter aliases return
//!   exclusively valid compilation-clean `#tag` candidates.

use std::path::Path;

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile, compile_file, format_script,
    formatter::tona_fmt,
    lens::values::{InCodeTokenKind, apply_tag_selection, extract_in_code_values},
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const R41_TEST_TMP_SUBDIR: &str = "tona_ml70c_r41_test/r41_gate_r";
const SR_48K: f32 = 48_000.0;
const WAV_SR_48K: u32 = 48_000;
const WAV_PCM_BYTES_PER_STEREO_FRAME: u32 = 4;
const WAV_RIFF_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_HEADER_BYTES: usize = 44;
const WAV_FMT_CHUNK_SIZE: u32 = 16;
const WAV_PCM_FORMAT_TAG: u16 = 1;
const WAV_STEREO_CHANNELS: u16 = 2;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_MULTITONE_AMP: f32 = 2_200.0;
const WAV_SINE_AMP: f32 = 8_000.0;

const FRAMES_HALF_BEAT_120BPM_48K: usize = 12_000;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const FRAMES_EIGHT_BEATS_120BPM_48K: usize = 192_000;
const FRAMES_TWELVE_BEATS_120BPM_48K: usize = 288_000;
const BEAT_9_92_FRAMES_120BPM_48K: usize = 9 * FRAMES_ONE_BEAT_120BPM_48K + 22_000;
const INNER_SKIP_FRAMES: usize = 1_500;
const BEAT_SKIP_FRAMES: usize = 2_000;
const FILTER_WIN_FRAMES: usize = 3_000;
const END_RAMP_START_FRAME: usize = 168_000;
const END_RAMP_END_FRAME: usize = 188_000;

const TONE_120HZ: f32 = 120.0;
const BASS_C3_HZ: f32 = 130.813;
const TONE_440HZ: f32 = 440.0;
const BASS_H4_HZ: f32 = 523.251;
const TONE_1KHZ: f32 = 1_000.0;
const BASS_H8_HZ: f32 = 1_046.502;
const TONE_4KHZ: f32 = 4_000.0;

const ZERO_F32: f32 = 0.0;
const ZERO_F64: f64 = 0.0;
const HALF_F32: f32 = 0.5;
const COEFF_TWO: f64 = 2.0;
const MIN_POWER_FLOOR: f64 = 1.0e-18;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MAX_BLEED_RMS: f32 = 1.5e-4;
const PCM_FMT_TOL: f32 = 1.0e-6;
const OPEN_FRAC_MIN: f64 = 0.25;
const FALLBACK_MIN_OPEN_HL: f64 = 0.02;
const NOISE_SWING_MIN: f64 = 1.20;
const LIVE_RES_075: f32 = 0.75;
const EXPECTED_LIVE_RES_SCALED: f32 = 3.00;
const LIVE_DRIVE_050: f32 = 0.50;
const EXPECTED_LIVE_DRIVE_SCALED: f32 = 1.50;
const EXPECTED_UNITY_DRIVE: f32 = 1.00;
const EXPECTED_LANE_DRIVE_025: f32 = 1.25;
const EXPECTED_RAMP_MID_DRIVE_030: f32 = 1.30;
const EXPECTED_RAMP_END_DRIVE_060: f32 = 1.60;
const EXPECTED_LANE_CUTOFF_4KHZ: f32 = 4_000.0;
const EXPECTED_LANE_RES_040_SCALED: f32 = 1.60;
const PARAM_TOL: f32 = 0.05;
const RAMP_DRIVE_TOL: f32 = 0.08;
const CUTOFF_HZ_TOL: f32 = 5.0;
// SPEC §11: #exp on 250hz -> 4khz (ratio 16) uses p^2 in log-Hz: at p=0.5, 250 * 16^0.25 = 500 Hz.
const TRUNCATED_EXP_MIDPOINT_HZ: f64 = 500.0;
const TRUNCATED_EXP_EVENT_TOL_HZ: f64 = 1.0;
const MAX_CUTOFF_AT_9_92_HZ: f32 = 540.0;
const MIN_CUTOFF_AT_9_92_HZ: f32 = 430.0;
const EXPECTED_SCURVE_QUARTER_VAL: f64 = 0.156_25;
const SCURVE_EVENT_TOL: f64 = 1.0e-4;
const EXPECTED_WAVETABLE_UNISON_4: f32 = 4.0;
const MONO_ACTIVE_VOICES: u32 = 1;
const CHORD_3_ACTIVE_VOICES: u32 = 3;

fn cleanup_dir(path: &Path) {
    if path.exists()
        && let Err(err) = std::fs::remove_dir_all(path)
    {
        panic!("Failed to clean `{}`: {err}", path.display());
    }
}

fn write_text_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        panic!("Failed to create `{}`: {err}", parent.display());
    }
    if let Err(err) = std::fs::write(path, contents) {
        panic!("Failed to write `{}`: {err}", path.display());
    }
}

fn write_stereo_wav(path: &Path, frames: &[(i16, i16)]) {
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        panic!("Failed to create `{}`: {err}", parent.display());
    }
    let data_bytes = (frames.len() as u32) * WAV_PCM_BYTES_PER_STEREO_FRAME;
    let riff_size = WAV_RIFF_HEADER_EXTRA_BYTES + data_bytes;
    let byte_rate = WAV_SR_48K * WAV_PCM_BYTES_PER_STEREO_FRAME;
    let block_align = WAV_PCM_BYTES_PER_STEREO_FRAME as u16;
    let mut bytes = Vec::with_capacity(WAV_HEADER_BYTES + data_bytes as usize);
    for chunk in [
        b"RIFF".as_slice(),
        &riff_size.to_le_bytes(),
        b"WAVEfmt ".as_slice(),
        &WAV_FMT_CHUNK_SIZE.to_le_bytes(),
        &WAV_PCM_FORMAT_TAG.to_le_bytes(),
        &WAV_STEREO_CHANNELS.to_le_bytes(),
        &WAV_SR_48K.to_le_bytes(),
        &byte_rate.to_le_bytes(),
        &block_align.to_le_bytes(),
        &WAV_BITS_PER_SAMPLE_16.to_le_bytes(),
        b"data".as_slice(),
        &data_bytes.to_le_bytes(),
    ] {
        bytes.extend_from_slice(chunk);
    }
    for &(left, right) in frames {
        bytes.extend_from_slice(&left.to_le_bytes());
        bytes.extend_from_slice(&right.to_le_bytes());
    }
    if let Err(err) = std::fs::write(path, bytes) {
        panic!("Failed to write WAV `{}`: {err}", path.display());
    }
}

fn write_multitone_wav(path: &Path, frame_count: usize) {
    let frames: Vec<(i16, i16)> = (0..frame_count)
        .map(|idx| {
            let phase = (idx as f32) * core::f32::consts::TAU / SR_48K;
            let sample = (((phase * TONE_120HZ).sin()
                + (phase * TONE_1KHZ).sin()
                + (phase * TONE_4KHZ).sin())
                * WAV_MULTITONE_AMP) as i16;
            (sample, sample)
        })
        .collect();
    write_stereo_wav(path, &frames);
}

fn write_sine_wav(path: &Path, hz: f32, frame_count: usize) {
    let frames: Vec<(i16, i16)> = (0..frame_count)
        .map(|idx| {
            let phase = (idx as f32) * hz * core::f32::consts::TAU / SR_48K;
            let sample = (phase.sin() * WAV_SINE_AMP) as i16;
            (sample, sample)
        })
        .collect();
    write_stereo_wav(path, &frames);
}

#[must_use]
fn blocking_diagnostics(diags: &[tonalang::types::Diagnostic]) -> Vec<String> {
    diags
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} [{}] {}", d.line, d.column, d.severity, d.message))
        .collect()
}

#[must_use]
fn compile_clean_str(src: &str) -> CompiledGraph {
    let res = compile(src);
    let issues = blocking_diagnostics(&res.diagnostics);
    assert!(
        issues.is_empty(),
        "Expected zero errors/warnings, got: {issues:?}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected CompiledGraph"))
}

#[must_use]
fn compile_clean_file(path: &Path) -> CompiledGraph {
    let res = compile_file(path);
    let issues = blocking_diagnostics(&res.diagnostics);
    assert!(
        issues.is_empty(),
        "Expected zero errors/warnings for `{}`, got: {issues:?}",
        path.display()
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected CompiledGraph for `{}`", path.display()))
}

#[must_use]
fn render_stereo_clean(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|s| s.is_finite()),
        "Rendered stereo contains non-finite samples"
    );
    stereo
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_F32 * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| (x - y).abs())
        .fold(ZERO_F32, f32::max)
}

#[must_use]
fn goertzel_power(samples: &[f32], sr: f32, hz: f32) -> f64 {
    if samples.is_empty() {
        return ZERO_F64;
    }
    let coeff = COEFF_TWO * (core::f64::consts::TAU * f64::from(hz) / f64::from(sr)).cos();
    let mut s1 = ZERO_F64;
    let mut s2 = ZERO_F64;
    for &sample in samples {
        let s = f64::from(sample) + coeff * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    let n = samples.len() as f64;
    (s2 * s2 + s1 * s1 - coeff * s1 * s2).max(ZERO_F64) / (n * n)
}

#[must_use]
fn bass_hl_ratio(samples: &[f32]) -> f64 {
    (goertzel_power(samples, SR_48K, BASS_H4_HZ) + goertzel_power(samples, SR_48K, BASS_H8_HZ))
        / goertzel_power(samples, SR_48K, BASS_C3_HZ).max(MIN_POWER_FLOOR)
}

#[must_use]
fn measure_noise_swing(samples: &[f32]) -> f64 {
    let mut lo = f64::MAX;
    let mut hi = ZERO_F64;
    let mut pos = INNER_SKIP_FRAMES;
    while pos + FILTER_WIN_FRAMES <= samples.len().saturating_sub(INNER_SKIP_FRAMES) {
        let win = &samples[pos..pos + FILTER_WIN_FRAMES];
        let hl = (goertzel_power(win, SR_48K, TONE_1KHZ) + goertzel_power(win, SR_48K, TONE_4KHZ))
            / goertzel_power(win, SR_48K, TONE_120HZ).max(MIN_POWER_FLOOR);
        lo = lo.min(hl);
        hi = hi.max(hl);
        pos += FILTER_WIN_FRAMES;
    }
    hi / lo.max(MIN_POWER_FLOOR)
}

#[must_use]
fn read_live_param(rt: &AudioRuntime, name: &str, param: &str) -> Option<f32> {
    let nid = *rt.name_to_node_id.get(name)?;
    let dense = *rt.context.state.node_id_to_dense.get(&nid)?;
    rt.context
        .state
        .nodes
        .get(dense)?
        .as_deref()?
        .get_parameter(param)?
        .as_control()
}

#[must_use]
fn read_active_voices(rt: &AudioRuntime, name: &str) -> Option<u32> {
    let nid = *rt.name_to_node_id.get(name)?;
    let dense = *rt.context.state.node_id_to_dense.get(&nid)?;
    Some(
        rt.context
            .state
            .nodes
            .get(dense)?
            .as_deref()?
            .active_voices(),
    )
}

#[must_use]
fn collect_sorted_pitches(graph: &CompiledGraph, target: &str, max_beat: f64) -> Vec<i32> {
    let mut notes: Vec<(f64, i32)> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == target && e.event_type == "note_on" && e.time_in_beats < max_beat
        })
        .map(|e| {
            let m = e
                .params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(-1.0)
                .round() as i32;
            (e.time_in_beats, m)
        })
        .collect();
    notes.sort_by(|a, b| a.0.total_cmp(&b.0));
    notes.into_iter().map(|(_, m)| m).collect()
}

#[must_use]
fn ref_min_open_hl() -> f64 {
    let ref_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 4khz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 1bar { b [C3:1bar] }\nsong { #s }\n";
    let st = render_stereo_clean(compile_clean_str(ref_src), FRAMES_ONE_BEAT_120BPM_48K);
    let hl = bass_hl_ratio(&st.0[BEAT_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_SKIP_FRAMES]);
    if hl > ZERO_F64 {
        hl * OPEN_FRAC_MIN
    } else {
        FALLBACK_MIN_OPEN_HL
    }
}

#[test]
fn test_r41_f01_method_extended_and_filter_override_track_clones() {
    let ws = std::env::temp_dir().join(R41_TEST_TMP_SUBDIR).join("f01");
    cleanup_dir(&ws);
    write_multitone_wav(&ws.join("audio/hit.wav"), FRAMES_FOUR_BEATS_120BPM_48K);
    let min_open_hl = ref_min_open_hl();

    let vs_path = ws.join("clones.tona");
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "b = Bass(cutoff: 250hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db).chorus(0.1)\n",
        "b_ext = b(cutoff: 250hz, res: 0.25).reverb(0.05)\n",
        "smp0 = Sample(\"hit.wav\", gain: -3db).reverb(0.15)\n",
        "smp0_f = smp0(cutoff: 500hz + Lfo(3hz, shape: #sine) * 350hz, res: 0.30)\n",
        "#s 2bars { b [_] ; b_ext [C3:2bars] ; b_ext.cutoff 250hz -> 4khz over 2bars ; smp0 [_] ; smp0_f [_] }\n",
        "song { #s }\n",
    );
    write_text_file(&vs_path, src);
    let graph = compile_clean_file(&vs_path);

    assert!(graph.nodes.contains_key("b_ext_filter"));
    assert!(graph.nodes.contains_key("smp0_f_filter"));
    if let Some(smp_node) = graph.nodes.get("smp0_f") {
        assert!(!smp_node.params.contains_key("cutoff") && !smp_node.params.contains_key("res"));
    }
    let (sg, ids) = compile_to_serialized_graph(&graph);
    let smp0_f_fid = *ids
        .get("smp0_f_filter")
        .unwrap_or_else(|| panic!("Missing `smp0_f_filter`"));
    assert!(
        sg.wires
            .iter()
            .any(|w| w.target_node == smp0_f_fid && w.target_port == "cutoff")
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let rendered = rt.process_block(FRAMES_EIGHT_BEATS_120BPM_48K);
    let end_hl = bass_hl_ratio(&rendered.0[END_RAMP_START_FRAME..END_RAMP_END_FRAME]);
    assert!(
        end_hl >= min_open_hl,
        "`b_ext` stayed muffled: end_hl={end_hl:.6} < {min_open_hl:.6}"
    );
    rt.update_parameter_live("b_ext", "res", LIVE_RES_075);
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
        FRAMES_HALF_BEAT_120BPM_48K
    );
    let live_res = read_live_param(&rt, "b_ext_filter", "res").unwrap_or(-1.0);
    assert!((live_res - EXPECTED_LIVE_RES_SCALED).abs() <= PARAM_TOL);

    let smp_mod_path = ws.join("smp0_f_mod.tona");
    write_text_file(
        &smp_mod_path,
        "bpm: 120\nmastering: #raw\nautomix: off\nsmp0 = Sample(\"hit.wav\", gain: 0db).reverb(0.05)\nsmp0_f = smp0(cutoff: 500hz + Lfo(3hz, shape: #sine) * 380hz, res: 0.30)\n#s 1bar { smp0 [_] ; smp0_f [C4:1bar] }\nsong { #s }\n",
    );
    let smp_st = render_stereo_clean(
        compile_clean_file(&smp_mod_path),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    assert!(
        stereo_rms(&smp_st) > MIN_AUDIBLE_RMS && measure_noise_swing(&smp_st.0) >= NOISE_SWING_MIN
    );
    cleanup_dir(&ws);
}

#[test]
fn test_r41_f02_runtime_drive_lanes_and_section_ramps_scale_to_ladder_filter() {
    let lane_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "b1 = Bass(cutoff: 250hz, res: 0.05, filter_env_amount: 0, pitch_drift: 0, gain: -3db).chorus(0.10)\n",
        "b3 = b1(cutoff: 250hz, res: 0.05)\n#s 1bar { b1 [_] ; b3 [C3:1bar] }\n",
        "song {\n    #s x2\n    b3.cutoff 1: 250hz 2: 4khz #step\n    b3.res 1: 0.05 2: 0.40 #step\n    b3.drive 1: 0.0 2: 0.25 #step\n}\n",
    );
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(compile_clean_str(lane_src), false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_ONE_BEAT_120BPM_48K).0.len(),
        FRAMES_ONE_BEAT_120BPM_48K
    );
    let bar1_drive = read_live_param(&rt, "b3_filter", "drive").unwrap_or(-1.0);
    assert!((bar1_drive - EXPECTED_UNITY_DRIVE).abs() <= PARAM_TOL);
    assert_eq!(
        rt.process_block(5 * FRAMES_ONE_BEAT_120BPM_48K).0.len(),
        5 * FRAMES_ONE_BEAT_120BPM_48K
    );
    let bar2_cut = read_live_param(&rt, "b3_filter", "cutoff").unwrap_or(-1.0);
    let bar2_res = read_live_param(&rt, "b3_filter", "res").unwrap_or(-1.0);
    let bar2_drive = read_live_param(&rt, "b3_filter", "drive").unwrap_or(-1.0);
    assert!(
        (bar2_cut - EXPECTED_LANE_CUTOFF_4KHZ).abs() <= CUTOFF_HZ_TOL
            && (bar2_res - EXPECTED_LANE_RES_040_SCALED).abs() <= PARAM_TOL
            && (bar2_drive - EXPECTED_LANE_DRIVE_025).abs() <= PARAM_TOL,
        "Expected (4000.0, 1.60, 1.25), got ({bar2_cut:.1}, {bar2_res:.3}, {bar2_drive:.3})"
    );

    let ramp_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 1bar { b [C3:1bar] ; b.drive 0.0 -> 0.6 #lin over 1bar }\nsong { #s }\n";
    let mut rt_ramp = AudioRuntime::new(SR_48K);
    rt_ramp.load_graph(compile_clean_str(ramp_src), false);
    rt_ramp.play();
    assert_eq!(
        rt_ramp.process_block(FRAMES_TWO_BEATS_120BPM_48K).0.len(),
        FRAMES_TWO_BEATS_120BPM_48K
    );
    let mid_drive = read_live_param(&rt_ramp, "b_filter", "drive").unwrap_or(-1.0);
    assert!((mid_drive - EXPECTED_RAMP_MID_DRIVE_030).abs() <= RAMP_DRIVE_TOL);
    assert_eq!(
        rt_ramp.process_block(FRAMES_TWO_BEATS_120BPM_48K).0.len(),
        FRAMES_TWO_BEATS_120BPM_48K
    );
    let end_drive = read_live_param(&rt_ramp, "b_filter", "drive").unwrap_or(-1.0);
    assert!((end_drive - EXPECTED_RAMP_END_DRIVE_060).abs() <= RAMP_DRIVE_TOL);

    let live_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 1bar { b [C3:1bar] }\nsong { #s }\n";
    let mut rt_live = AudioRuntime::new(SR_48K);
    rt_live.load_graph(compile_clean_str(live_src), false);
    rt_live.play();
    rt_live.update_parameter_live("b", "drive", LIVE_DRIVE_050);
    assert_eq!(
        rt_live.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
        FRAMES_HALF_BEAT_120BPM_48K
    );
    let live_drive = read_live_param(&rt_live, "b_filter", "drive").unwrap_or(-1.0);
    assert!((live_drive - EXPECTED_LIVE_DRIVE_SCALED).abs() <= PARAM_TOL);
}

#[test]
fn test_r41_f03_fractional_rest_no_phantom_note_and_relative_walk_step_division() {
    let walk_rest_src = "bpm: 120\nroot: C4\nscale: #major\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\n#s 1bar {\n    s [C4 +2 ~/2 _/2 -2:2]\n}\nsong {\n    #s\n}\n";
    let g_rest = compile_clean_str(walk_rest_src);
    let phantom: Vec<(f64, f64)> = g_rest
        .events
        .iter()
        .filter(|e| e.target_id == "s" && e.event_type == "note_on")
        .filter_map(|e| {
            let midi = e
                .params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(-1.0);
            (midi <= ZERO_F64).then_some((e.time_in_beats, midi))
        })
        .collect();
    assert!(
        phantom.is_empty(),
        "Fractional rest `_/2` emitted phantom `note_on(note <= 0.0)`: {phantom:?}"
    );
    assert_eq!(collect_sorted_pitches(&g_rest, "s", 1.25), vec![60, 64, 60]);

    let frac_rel_src = "bpm: 120\nroot: C4\nscale: #major\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\n#s 1bar {\n    s [C4 +2/2 _/2 -1/2 _/2]\n}\nsong {\n    #s\n}\n";
    let fmt = format_script(frac_rel_src);
    assert_eq!(format_script(&fmt), fmt);
    assert_eq!(tona_fmt(frac_rel_src), fmt);
    let g_rel = compile_clean_str(frac_rel_src);
    let g_rel_fmt = compile_clean_str(&fmt);
    assert_eq!(collect_sorted_pitches(&g_rel, "s", 0.75), vec![60, 64, 62]);

    let st_orig = render_stereo_clean(g_rel, FRAMES_FOUR_BEATS_120BPM_48K);
    let st_fmt = render_stereo_clean(g_rel_fmt, FRAMES_FOUR_BEATS_120BPM_48K);
    let diff = max_abs_diff(&st_orig.0, &st_fmt.0).max(max_abs_diff(&st_orig.1, &st_fmt.1));
    assert!(diff <= PCM_FMT_TOL && stereo_rms(&st_orig) > MIN_AUDIBLE_RMS);
}

#[test]
fn test_r41_f04_truncated_looped_section_automation_interpolates_endpoint() {
    let song_sub = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "lead = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\n",
        "vox = Bass(cutoff: 250hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n",
        "#sec 1bar { vox [C3:1bar] ; vox.cutoff 250hz -> 4khz #exp over 1bar }\n",
        "#tail 1bar { lead [_] }\n",
        "song { #sec 1 dur: 2.5bars ; #tail 4 }\n",
    );
    let graph = compile_clean_str(song_sub);

    let trunc_cut_to = graph
        .events
        .iter()
        .find(|e| {
            e.event_type == "automate"
                && e.params
                    .get("parameter")
                    .and_then(serde_json::Value::as_str)
                    == Some("cutoff")
                && (e.time_in_beats - 8.0).abs() < 1.0e-4
        })
        .and_then(|e| e.params.get("to"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);
    assert!((trunc_cut_to - TRUNCATED_EXP_MIDPOINT_HZ).abs() <= TRUNCATED_EXP_EVENT_TOL_HZ);

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_eq!(
        rt.process_block(BEAT_9_92_FRAMES_120BPM_48K).0.len(),
        BEAT_9_92_FRAMES_120BPM_48K
    );
    let cut_992 = read_live_param(&rt, "vox_filter", "cutoff").unwrap_or(-1.0);
    assert!((MIN_CUTOFF_AT_9_92_HZ..=MAX_CUTOFF_AT_9_92_HZ).contains(&cut_992));
    let rem = rt.process_block(FRAMES_TWELVE_BEATS_120BPM_48K - BEAT_9_92_FRAMES_120BPM_48K);
    let b11_bleed = slice_rms(&rem.0[FRAMES_ONE_BEAT_120BPM_48K..2 * FRAMES_ONE_BEAT_120BPM_48K]);
    assert!(b11_bleed <= MAX_BLEED_RMS);

    let scurve_quarter = "bpm: 120\nmastering: #raw\nautomix: off\ns = Sine(gain: -6db).reverb(mix: 0.0)\n#sec 1bar { s [C4:1bar] ; s.mix 0.0 -> 1.0 #smooth over 1bar }\nsong { #sec 1 dur: 0.25bars }\n";
    let g_sc = compile_clean_str(scurve_quarter);
    let sc_to = g_sc
        .events
        .iter()
        .find(|e| e.event_type == "automate")
        .and_then(|e| e.params.get("to"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);
    assert!((sc_to - EXPECTED_SCURVE_QUARTER_VAL).abs() <= SCURVE_EVENT_TOL);
}

#[test]
fn test_r41_f05_common_voice_mode_poly_mono_legato_across_fm_wavetable_and_sampler() {
    let ws = std::env::temp_dir().join(R41_TEST_TMP_SUBDIR).join("f05");
    cleanup_dir(&ws);
    write_sine_wav(
        &ws.join("audio/tone440.wav"),
        TONE_440HZ,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let synth_modes_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "fm_p = Fm(mode: #poly, gain: -6db)\nfm_m = Fm(mode: #mono, gain: -6db)\nfm_l = Fm(mode: #legato, glide: 40ms, gain: -6db)\n",
        "wt_m = Wavetable(unison: 4, mode: #mono, gain: -6db)\nwt_l = Wavetable(unison: 3, mode: #legato, glide: 30ms, gain: -6db)\n",
        "#s 1bar { fm_p [<C4 E4 G4>:1bar] ; fm_m [<C4 E4 G4>:1bar] ; fm_l [C4:2beats E4:2beats] ; wt_m [<C4 E4>:1bar] ; wt_l [C4:2beats G4:2beats] }\n",
        "song { #s }\n",
    );
    let mut rt_m = AudioRuntime::new(SR_48K);
    rt_m.load_graph(compile_clean_str(synth_modes_src), false);
    rt_m.play();
    assert_eq!(
        rt_m.process_block(FRAMES_ONE_BEAT_120BPM_48K).0.len(),
        FRAMES_ONE_BEAT_120BPM_48K
    );
    assert_eq!(
        read_active_voices(&rt_m, "fm_p"),
        Some(CHORD_3_ACTIVE_VOICES)
    );
    assert_eq!(read_active_voices(&rt_m, "fm_m"), Some(MONO_ACTIVE_VOICES));
    let wt_unison = read_live_param(&rt_m, "wt_m", "unison").unwrap_or(-1.0);
    assert!((wt_unison - EXPECTED_WAVETABLE_UNISON_4).abs() <= PARAM_TOL);

    let smp_vs = ws.join("sampler_modes.tona");
    let smp_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "smp_poly = Sample(\"tone440.wav\", mode: #poly, gain: -6db)\n",
        "smp_mono = Sample(\"tone440.wav\", mode: #mono, rr_mode: #no_repeat, gain: -6db)\n",
        "smp_leg = Sample(\"tone440.wav\", mode: #legato, attack: 250ms, sustain: 1.0, release: 200ms, gain: -6db)\n",
        "#s 1bar { smp_poly [<C4 E4 G4>:1bar] ; smp_mono [<C4 E4 G4>:1bar] ; smp_leg [C4:3beats, _ E4:3beats] }\n",
        "song { #s }\n",
    );
    write_text_file(&smp_vs, smp_src);
    let mut rt_s = AudioRuntime::new(SR_48K);
    rt_s.load_graph(compile_clean_file(&smp_vs), false);
    rt_s.play();
    let b1 = rt_s.process_block(FRAMES_ONE_BEAT_120BPM_48K);
    assert!(stereo_rms(&b1) > MIN_AUDIBLE_RMS);
    assert_eq!(
        read_active_voices(&rt_s, "smp_poly"),
        Some(CHORD_3_ACTIVE_VOICES)
    );
    assert_eq!(
        read_active_voices(&rt_s, "smp_mono"),
        Some(MONO_ACTIVE_VOICES)
    );
    let b2 = rt_s.process_block(FRAMES_ONE_BEAT_120BPM_48K);
    assert!(stereo_rms(&b2) > MIN_AUDIBLE_RMS);
    assert_eq!(
        read_active_voices(&rt_s, "smp_leg"),
        Some(MONO_ACTIVE_VOICES)
    );
    cleanup_dir(&ws);
}

#[test]
fn test_r41_f06_positional_and_alias_symbol_tag_lenses_compile_cleanly() {
    let snippets: [(&str, &str); 6] = [
        (
            "PolySynth(#saw, mode: #mono, filter_type: #ladder24)",
            "bpm: 120\nps = PolySynth(#saw, mode: #mono, filter_type: #ladder24, gain: -6db)\n#s 1bar { ps [C3:1bar] }\nsong { #s }\n",
        ),
        (
            "Noise(#pink) & Noise(type: #pink)",
            "bpm: 120\nh1 = Noise(#pink, gain: -6db)\nh2 = Noise(type: #pink, gain: -6db)\n#s 1bar { h1 [C3:1bar] ; h2 [C3:1bar] }\nsong { #s }\n",
        ),
        (
            "Distortion(#tube) & Distortion(type: #tube)",
            "bpm: 120\ngrit = Pulse(gain: -6db).distortion(#tube, drive: 0.3)\ndst = Distortion(type: #tube, drive: 0.4)\ns = Saw(gain: -6db)\ns -> dst -> out\n#s 1bar { grit [C3:1bar] ; s [E3:1bar] }\nsong { #s }\n",
        ),
        (
            "Reverb(mode: #hall) & LadderFilter(mode: #lp24)",
            "bpm: 120\nlad = LadderFilter(mode: #lp24, cutoff: 1.2khz)\nrvb = Reverb(mode: #hall, mix: 0.2)\ns = Saw(gain: -6db)\ns -> lad -> rvb -> out\n#s 1bar { s [C3:1bar] }\nsong { #s }\n",
        ),
        (
            "Fm(mode: #poly) & Wavetable(mode: #mono)",
            "bpm: 120\nfm_s = Fm(mode: #poly, gain: -6db)\nwt_s = Wavetable(mode: #mono, gain: -6db)\n#s 1bar { fm_s [C4:1bar] ; wt_s [E4:1bar] }\nsong { #s }\n",
        ),
        (
            "Lfo(2hz, 1.0, #sine) & Lfo(type: #triangle)",
            "bpm: 120\nl1 = Lfo(2hz, 1.0, #sine)\nl2 = Lfo(3hz, type: #triangle)\ns = Saw(cutoff: 800hz + l1 * 200hz + l2 * 100hz, gain: -6db)\n#s 1bar { s [C3:1bar] }\nsong { #s }\n",
        ),
    ];

    for (label, src) in snippets {
        let _initial = compile_clean_str(src);
        let tokens = Lexer::new(src)
            .tokenize()
            .expect("lex snippet for tag lens");
        let values = extract_in_code_values(src, &tokens);
        let tag_lenses: Vec<_> = values
            .iter()
            .filter(|v| v.kind == InCodeTokenKind::SymbolTag)
            .collect();
        assert!(!tag_lenses.is_empty(), "{label}: expected SymbolTag lens");
        for lens in tag_lenses {
            if lens.owner_id == "ps" && lens.raw_text == "#saw" {
                assert!(!lens.allowed_tags.iter().any(|t| t == "#noise"));
            }
            if matches!(lens.owner_id.as_str(), "h1" | "h2") {
                assert!(
                    lens.allowed_tags.iter().any(|t| t == "#pink")
                        && !lens.allowed_tags.iter().any(|t| t == "#kick")
                        && !lens.allowed_tags.iter().any(|t| t == "#overdrive")
                );
            }
            if lens.owner_id == "dst" {
                assert!(!lens.allowed_tags.iter().any(|t| t == "#kick"));
            }
            for cand in &lens.allowed_tags {
                let edit = apply_tag_selection(src, lens.span.start_byte, lens.span.end_byte, cand)
                    .unwrap_or_else(|e| panic!("{label}: `{cand}` failed: {e:?}"));
                let fmt1 = format_script(&edit.new_source);
                assert_eq!(format_script(&fmt1), fmt1);
                let _compiled = compile_clean_str(&edit.new_source);
            }
        }
    }
}
