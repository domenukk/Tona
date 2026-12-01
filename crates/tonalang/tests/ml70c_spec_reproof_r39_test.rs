//! `ML.70c` Round-39 Gate R regression suite covering `R39-F01` .. `R39-F06`:
//! - `R39-F01`: Companion series `{track}_filter` (`LadderFilter`) syncs across `#section` ramps,
//!   `#section` snaps, `song {}` automation lanes, and `AudioRuntime::update_parameter_live`.
//! - `R39-F02`: Direct archetype (`Bass`/`Pluck`/`Lead`/`Pad`) and auto-filtered (`Noise`)
//!   constructors mirror inline `cutoff`/`res`/`drive` modulation onto `{name}_filter` and prune
//!   unmodulatable source copies on generators without native filter modulation ports.
//! - `R39-F03`: Glued tie-repeat `~*N` (`[C4 ~*3]`, `resample(..., notes: [A4 ~*3, ...])`) parses
//!   as canonical `SPEC.md` §5.1 pattern tie `~` followed by postfix step modifiers.
//! - `R39-F04`: `song {}` pattern clips (`vox 1 riff dur: 4bars`) loop at the pattern's natural
//!   beat span, and `loop: <dur>` audio clips tile playback triggers across `dur:`.
//! - `R39-F05`: Track copy-with-overrides (`vox2 = vox1(...)`) clones secondary audio routing
//!   (`carrier`, `sidechain`, `sc`, `modulator`) and replaces them cleanly when overridden.
//! - `R39-F06`: `VideoOut` symbol-tag lenses return exact `VideoOut` `#tag` vocabularies where
//!   every returned candidate compiles cleanly with `0` diagnostics.

use std::path::{Path, PathBuf};

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile, compile_file,
    lens::values::{InCodeTokenKind, apply_tag_selection, extract_in_code_values},
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const FRAMES_EIGHT_BEATS_120BPM_48K: usize = 192_000;
const FRAMES_SIXTEEN_BEATS_120BPM_48K: usize = 384_000;
const INNER_EDGE_SKIP_FRAMES: usize = 1_500;
const BEAT_EDGE_SKIP_FRAMES: usize = 2_000;
const FILTER_WINDOW_FRAMES: usize = 3_000;
const RAMP_END_START_FRAME: usize = 168_000;
const RAMP_END_STOP_FRAME: usize = 188_000;
const SECTION2_SNAP_START_FRAME: usize = 100_000;
const SECTION2_SNAP_STOP_FRAME: usize = 120_000;

const WAV_CHANNELS_STEREO: u16 = 2;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_BYTES_PER_BYTE: u16 = 8;
const WAV_RIFF_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_HEADER_TOTAL_BYTES: usize = 44;
const WAV_FMT_CHUNK_SIZE_PCM: u32 = 16;
const WAV_AUDIO_FORMAT_PCM: u16 = 1;
const WAV_SAMPLE_RATE_48K: u32 = 48_000;
const WAV_MULTITONE_AMP_I16: f32 = 2_000.0;

const TONE_LOW_120HZ: f32 = 120.0;
const BASS_C3_F0_HZ: f32 = 130.813;
const BASS_C3_H4_HZ: f32 = 523.251;
const TONE_MID_1KHZ: f32 = 1_000.0;
const BASS_C3_H8_HZ: f32 = 1_046.502;
const TONE_HIGH_4KHZ: f32 = 4_000.0;

const HALF_STEREO_SUM: f32 = 0.5;
const ZERO_F32: f32 = 0.0;
const ZERO_F64: f64 = 0.0;
const COEFF_TWO: f64 = 2.0;
const MIN_RMS_DENOM: f32 = 1.0e-6;
const MIN_POWER_FLOOR: f64 = 1.0e-18;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const LIVE_CUTOFF_4000_HZ: f32 = 4_000.0;
const EXPECTED_SNAP_CUTOFF_4KHZ: f64 = 4_000.0;
const CUTOFF_TOL_HZ: f64 = 1.0;
const AUTO_FILTER_OPEN_FRACTION_MIN: f64 = 0.25;
const FILTER_MOD_SWING_MIN: f64 = 1.40;
const NOISE_MOD_SWING_MIN: f64 = 1.25;
const MIN_NOISE_MOD_WIRES: usize = 3;
const TIE_SUSTAIN_RATIO_MIN: f32 = 4.0;
const BAR_COUNT_FOUR: usize = 4;
const MIN_VIDEO_TAG_OPTIONS: usize = 4;

#[must_use]
fn scratch_test_dir(sub: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("tonalang_ml70c_r39_gate_r")
        .join(format!("pid_{}", std::process::id()))
        .join(sub);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clean existing r39 test dir");
    }
    std::fs::create_dir_all(&dir).expect("create r39 test dir");
    dir
}

#[must_use]
fn compile_clean_str(src: &str) -> CompiledGraph {
    let res = compile(src);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected clean compilation, got diagnostics: {issues:?}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected CompiledGraph"))
}

#[must_use]
fn compile_file_clean_graph(path: &Path) -> CompiledGraph {
    let res = compile_file(path);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings for `{}`, got: {issues:?}",
        path.display()
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph for `{}`", path.display()))
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_STEREO_SUM * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

#[must_use]
fn goertzel_power(samples: &[f32], sample_rate_hz: f32, target_hz: f32) -> f64 {
    if samples.is_empty() {
        return ZERO_F64;
    }
    let omega = core::f64::consts::TAU * f64::from(target_hz) / f64::from(sample_rate_hz);
    let coeff = COEFF_TWO * omega.cos();
    let mut s_prev = ZERO_F64;
    let mut s_prev2 = ZERO_F64;
    for &sample in samples {
        let s = f64::from(sample) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2;
    let n = samples.len() as f64;
    power.max(ZERO_F64) / (n * n)
}

#[must_use]
fn bass_hl_ratio(samples: &[f32]) -> f64 {
    let p_hi = goertzel_power(samples, SR_48K, BASS_C3_H4_HZ)
        + goertzel_power(samples, SR_48K, BASS_C3_H8_HZ);
    let p_lo = goertzel_power(samples, SR_48K, BASS_C3_F0_HZ).max(MIN_POWER_FLOOR);
    p_hi / p_lo
}

#[must_use]
fn measure_bass_hl_swing(stereo: &(Vec<f32>, Vec<f32>), frames: usize) -> f64 {
    let mut min_hl = f64::MAX;
    let mut max_hl = ZERO_F64;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + FILTER_WINDOW_FRAMES <= frames.saturating_sub(INNER_EDGE_SKIP_FRAMES) {
        let hl = bass_hl_ratio(&stereo.0[pos..pos + FILTER_WINDOW_FRAMES]);
        min_hl = min_hl.min(hl);
        max_hl = max_hl.max(hl);
        pos += FILTER_WINDOW_FRAMES;
    }
    max_hl / min_hl.max(MIN_POWER_FLOOR)
}

#[must_use]
fn measure_noise_hl_swing(stereo: &(Vec<f32>, Vec<f32>), frames: usize) -> f64 {
    let mut min_hl = f64::MAX;
    let mut max_hl = ZERO_F64;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + FILTER_WINDOW_FRAMES <= frames.saturating_sub(INNER_EDGE_SKIP_FRAMES) {
        let seg = &stereo.0[pos..pos + FILTER_WINDOW_FRAMES];
        let p_hi = goertzel_power(seg, SR_48K, TONE_MID_1KHZ)
            + goertzel_power(seg, SR_48K, TONE_HIGH_4KHZ);
        let p_lo = goertzel_power(seg, SR_48K, TONE_LOW_120HZ).max(MIN_POWER_FLOOR);
        let hl = p_hi / p_lo;
        min_hl = min_hl.min(hl);
        max_hl = max_hl.max(hl);
        pos += FILTER_WINDOW_FRAMES;
    }
    max_hl / min_hl.max(MIN_POWER_FLOOR)
}

#[must_use]
fn render_stereo_finite(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|s| s.is_finite()),
        "Rendered stereo buffer contained non-finite samples"
    );
    stereo
}

fn write_three_tone_wav(path: &Path, total_frames: usize) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create wav parent directory");
    }
    let sr = WAV_SAMPLE_RATE_48K as f32;
    let frames: Vec<(i16, i16)> = (0..total_frames)
        .map(|idx| {
            let t = (idx as f32) * core::f32::consts::TAU / sr;
            let sample = (((t * TONE_LOW_120HZ).sin()
                + (t * TONE_MID_1KHZ).sin()
                + (t * TONE_HIGH_4KHZ).sin())
                * WAV_MULTITONE_AMP_I16) as i16;
            (sample, sample)
        })
        .collect();
    let block_align: u16 = WAV_CHANNELS_STEREO * (WAV_BITS_PER_SAMPLE_16 / WAV_BYTES_PER_BYTE);
    let byte_rate: u32 = WAV_SAMPLE_RATE_48K * u32::from(block_align);
    let data_bytes: u32 = (frames.len() * usize::from(block_align)) as u32;
    let riff_size: u32 = WAV_RIFF_HEADER_EXTRA_BYTES + data_bytes;
    let mut bytes = Vec::with_capacity(WAV_HEADER_TOTAL_BYTES + (data_bytes as usize));
    for chunk in [
        b"RIFF".as_slice(),
        &riff_size.to_le_bytes(),
        b"WAVEfmt ".as_slice(),
        &WAV_FMT_CHUNK_SIZE_PCM.to_le_bytes(),
        &WAV_AUDIO_FORMAT_PCM.to_le_bytes(),
        &WAV_CHANNELS_STEREO.to_le_bytes(),
        &WAV_SAMPLE_RATE_48K.to_le_bytes(),
        &byte_rate.to_le_bytes(),
        &block_align.to_le_bytes(),
        &WAV_BITS_PER_SAMPLE_16.to_le_bytes(),
        b"data".as_slice(),
        &data_bytes.to_le_bytes(),
    ] {
        bytes.extend_from_slice(chunk);
    }
    for &(left, right) in &frames {
        bytes.extend_from_slice(&left.to_le_bytes());
        bytes.extend_from_slice(&right.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write three-tone wav fixture");
}

#[test]
fn r39_f01_companion_auto_filter_synced_across_ramps_snaps_lanes_and_live() {
    let ref_4k_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 4khz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 1bar { b [C3:1bar] }\nsong { #s }\n";
    let ref_st = render_stereo_finite(compile_clean_str(ref_4k_src), FRAMES_ONE_BEAT_120BPM_48K);
    let ref_4k_hl = bass_hl_ratio(
        &ref_st.0[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );
    let min_open_hl = ref_4k_hl * AUTO_FILTER_OPEN_FRACTION_MIN;

    let ramp_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 300hz, res: 0.5, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\nb2 = b1(cutoff: 250hz, res: 0.2)\n#s 2bars {\n    b1 [_]\n    b2 [C3:2bars]\n    b2.cutoff 250hz -> 4khz over 2bars\n}\nsong { #s }\n";
    let ramp_st = render_stereo_finite(compile_clean_str(ramp_src), FRAMES_EIGHT_BEATS_120BPM_48K);
    let ramp_end_hl = bass_hl_ratio(&ramp_st.0[RAMP_END_START_FRAME..RAMP_END_STOP_FRAME]);
    assert!(
        ramp_end_hl >= min_open_hl,
        "#section ramp `b2.cutoff 250hz -> 4khz` left `b2_filter` muffled: end_hl={ramp_end_hl:.6} < {min_open_hl:.6}"
    );

    let snap_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 300hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\nb2 = b1(cutoff: 250hz, res: 0.2)\n#s1 1bar {\n    b1 [_]\n    b2 [C3:1bar]\n    b2.cutoff = 4khz\n}\n#s2 1bar {\n    b1 [_]\n    b2 [C3:1bar]\n    b2.cutoff = 4khz\n}\nsong {\n    #s1\n    #s2\n}\n";
    let snap_graph = compile_clean_str(snap_src);
    let static_f_cut = snap_graph
        .nodes
        .get("b2_filter")
        .and_then(|n| n.params.get("cutoff"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(ZERO_F64);
    assert!(
        (static_f_cut - EXPECTED_SNAP_CUTOFF_4KHZ).abs() <= CUTOFF_TOL_HZ,
        "Opening beat-0 snap `b2.cutoff = 4khz` must sync `b2_filter.params[\"cutoff\"]`, got {static_f_cut}"
    );
    let snap_st = render_stereo_finite(snap_graph, FRAMES_EIGHT_BEATS_120BPM_48K);
    let s2_hl = bass_hl_ratio(&snap_st.0[SECTION2_SNAP_START_FRAME..SECTION2_SNAP_STOP_FRAME]);
    assert!(
        s2_hl >= min_open_hl,
        "#s2 snap `b2.cutoff = 4khz` left `b2_filter` muffled: s2_hl={s2_hl:.6} < {min_open_hl:.6}"
    );

    let lane_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 300hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\nb2 = b1(cutoff: 250hz, res: 0.2)\n#s 2bars {\n    b1 [_]\n    b2 [C3:2bars]\n}\nsong {\n    #s\n    b2.cutoff 1: 250hz 3: 4khz\n}\n";
    let lane_st = render_stereo_finite(compile_clean_str(lane_src), FRAMES_EIGHT_BEATS_120BPM_48K);
    let lane_end_hl = bass_hl_ratio(&lane_st.0[RAMP_END_START_FRAME..RAMP_END_STOP_FRAME]);
    assert!(
        lane_end_hl >= min_open_hl,
        "song lane `b2.cutoff 1: 250hz 3: 4khz` left `b2_filter` muffled: end_hl={lane_end_hl:.6} < {min_open_hl:.6}"
    );

    let live_src = "bpm: 120\nmastering: #raw\nautomix: off\nb2 = Bass(cutoff: 250hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 2bars { b2 [C3:2bars] }\nsong { #s }\n";
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(compile_clean_str(live_src), false);
    rt.play();
    let pre = rt.process_block(FRAMES_ONE_BEAT_120BPM_48K);
    assert_eq!(pre.0.len(), FRAMES_ONE_BEAT_120BPM_48K);
    rt.update_parameter_live("b2", "cutoff", LIVE_CUTOFF_4000_HZ);
    let post = rt.process_block(FRAMES_ONE_BEAT_120BPM_48K);
    let live_hl = bass_hl_ratio(
        &post.0[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );
    assert!(
        live_hl >= min_open_hl,
        "`update_parameter_live(\"b2\", \"cutoff\", 4000.0)` left `b2_filter` muffled: post_hl={live_hl:.6} < {min_open_hl:.6}"
    );
}

#[test]
fn r39_f02_direct_archetype_and_noise_constructor_inline_modulation_wires_auto_filter() {
    for arch in ["Bass", "Pluck", "Lead", "Pad"] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\nb1 = {arch}(cutoff: 300hz + Lfo(3hz, shape: #sine) * 200hz, res: 0.5, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\nb2 = b1(res: 0.2)\n#s 1bar {{ b1 [_] ; b2 [C3:1bar] }}\nsong {{ #s }}\n"
        );
        let g = compile_clean_str(&src);
        let b1_f_mod = g
            .connections
            .iter()
            .any(|c| c.is_modulation && c.target_id == "b1_filter");
        let b2_f_mod = g
            .connections
            .iter()
            .any(|c| c.is_modulation && c.target_id == "b2_filter");
        assert!(
            b1_f_mod && b2_f_mod,
            "{arch}: inline cutoff modulation must wire onto both `b1_filter` ({b1_f_mod}) and cloned `b2_filter` ({b2_f_mod})"
        );
        if arch == "Bass" {
            let st = render_stereo_finite(g, FRAMES_TWO_BEATS_120BPM_48K);
            let swing = measure_bass_hl_swing(&st, FRAMES_TWO_BEATS_120BPM_48K);
            assert!(
                swing >= FILTER_MOD_SWING_MIN,
                "Bass `b2_filter` inherited inline LFO swing too low: {swing:.3}"
            );
        }
    }

    let noise_src = "bpm: 120\nmastering: #raw\nautomix: off\nn1 = Noise(gain: -6db, cutoff: 600hz + Lfo(3hz, shape: #sine) * 450hz)\n#s 1bar { n1 [C3:1bar] }\nsong { #s }\n";
    let gn = compile_clean_str(noise_src);
    let n1_f_mod = gn
        .connections
        .iter()
        .any(|c| c.is_modulation && c.target_id == "n1_filter");
    let n1_dangling_mod = gn.connections.iter().any(|c| {
        c.is_modulation && c.target_id == "n1" && c.target_param.as_deref() == Some("cutoff")
    });
    let (sg, _) = compile_to_serialized_graph(&gn);
    let sn = render_stereo_finite(gn, FRAMES_TWO_BEATS_120BPM_48K);
    let noise_swing = measure_noise_hl_swing(&sn, FRAMES_TWO_BEATS_120BPM_48K);
    assert!(
        n1_f_mod
            && !n1_dangling_mod
            && sg.wires.len() >= MIN_NOISE_MOD_WIRES
            && noise_swing >= NOISE_MOD_SWING_MIN,
        "`Noise(cutoff: 600hz + Lfo(...) * 450hz)` must route modulation to `n1_filter` without dangling `n1.cutoff`: n1_filter_mod={n1_f_mod}, dangling={n1_dangling_mod}, wires={}, swing={noise_swing:.3}",
        sg.wires.len()
    );
}

#[test]
fn r39_f03_glued_tilde_tie_repeat_and_modifiers_parse_and_sustain() {
    let direct_tie_src = "bpm: 120\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\n#s 1bar { s [C4 ~*3] }\nsong { #s }\n";
    let direct_st = render_stereo_finite(
        compile_clean_str(direct_tie_src),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    let direct_b4 = slice_rms(
        &direct_st.0[3 * FRAMES_ONE_BEAT_120BPM_48K + BEAT_EDGE_SKIP_FRAMES
            ..FRAMES_FOUR_BEATS_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );
    assert!(
        direct_b4 > MIN_AUDIBLE_RMS,
        "`s [C4 ~*3]` must sustain C4 across all 4 beats (beat4_rms={direct_b4:.5})"
    );

    let resample_tie_src = "bpm: 120\nmastering: #raw\nautomix: off\nt = Sample(resample(Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: 0db), dur: 2bars, notes: [A4 ~*3 <C4 E4 G4> ~ _ _]))\n#s 2bars { t [C4:2bars] }\nsong { #s }\n";
    let st = render_stereo_finite(
        compile_clean_str(resample_tie_src),
        FRAMES_EIGHT_BEATS_120BPM_48K,
    );
    let b4_rms = slice_rms(
        &st.0[3 * FRAMES_ONE_BEAT_120BPM_48K + BEAT_EDGE_SKIP_FRAMES
            ..4 * FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );
    let b6_rms = slice_rms(
        &st.0[5 * FRAMES_ONE_BEAT_120BPM_48K + BEAT_EDGE_SKIP_FRAMES
            ..6 * FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );
    let b8_rms = slice_rms(
        &st.0[7 * FRAMES_ONE_BEAT_120BPM_48K + BEAT_EDGE_SKIP_FRAMES
            ..8 * FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    )
    .max(MIN_RMS_DENOM);
    assert!(
        b4_rms > MIN_AUDIBLE_RMS
            && b6_rms > MIN_AUDIBLE_RMS
            && b6_rms / b8_rms >= TIE_SUSTAIN_RATIO_MIN,
        "`[A4 ~*3 <C4 E4 G4> ~ _ _]` must sustain through beats 4 and 6 and rest on beat 8: b4={b4_rms:.5}, b6={b6_rms:.5}, b8={b8_rms:.5}"
    );
}

#[test]
fn r39_f04_song_pattern_track_row_loops_natural_length_and_audio_clip_loop_tiles() {
    let ws = scratch_test_dir("f04");
    write_three_tone_wav(&ws.join("audio/multi.wav"), FRAMES_FOUR_BEATS_120BPM_48K);

    let song_pat_vs = ws.join("song_pat.tona");
    std::fs::write(
        &song_pat_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\nriff = [C3:1bar]\nvox = Saw(sustain: 1.0, gain: -3db)\nsong {\n    vox 1 riff dur: 4bars\n}\n",
    )
    .expect("write song_pat.tona");

    let song_aud_vs = ws.join("song_aud.tona");
    std::fs::write(
        &song_aud_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\nvox = Audio()\nsong {\n    vox 1 \"multi.wav\" dur: 4bars loop: 1bar\n}\n",
    )
    .expect("write song_aud.tona");

    let sec_aud_vs = ws.join("sec_aud.tona");
    std::fs::write(
        &sec_aud_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\nvox = Audio()\n#s 4bars {\n    vox(\"multi.wav\", dur: 4bars, loop: 1bar)\n}\nsong {\n    #s\n}\n",
    )
    .expect("write sec_aud.tona");

    for (lbl, path) in [
        ("song_pattern_clip", &song_pat_vs),
        ("song_audio_loop_clip", &song_aud_vs),
        ("section_audio_loop_clip", &sec_aud_vs),
    ] {
        let st = render_stereo_finite(
            compile_file_clean_graph(path),
            FRAMES_SIXTEEN_BEATS_120BPM_48K,
        );
        for bar in 0..BAR_COUNT_FOUR {
            let seg = &st.0[bar * FRAMES_FOUR_BEATS_120BPM_48K + BEAT_EDGE_SKIP_FRAMES
                ..(bar + 1) * FRAMES_FOUR_BEATS_120BPM_48K - BEAT_EDGE_SKIP_FRAMES];
            let rms = slice_rms(seg);
            assert!(
                rms > MIN_AUDIBLE_RMS,
                "{lbl}: went silent on bar {} (rms={rms:.6})",
                bar + 1
            );
        }
    }

    std::fs::remove_dir_all(&ws).expect("cleanup f04 dir");
}

#[test]
fn r39_f05_cloned_track_preserves_secondary_audio_routing_carrier_and_sidechain() {
    let clone_src = concat!(
        "bpm: 120\n",
        "mastering: #raw\n",
        "automix: off\n",
        "car = Saw(sustain: 1.0, gain: 0db)\n",
        "car2 = Pulse(sustain: 1.0, gain: 0db)\n",
        "kick = Drum(#kick, gain: 0db)\n",
        "vox1 = Saw(sustain: 1.0, gain: 0db).vocoder(carrier: car, bands: 16, mix: 1.0)\n",
        "vox2 = vox1(gain: -3db)\n",
        "vox3 = vox1(vocoder.carrier: car2)\n",
        "pad1 = Saw(sustain: 1.0, gain: -3db).compress(sidechain: kick, ratio: 4, thresh: -18db)\n",
        "pad2 = pad1(gain: -6db)\n",
        "#s 1bar {\n",
        "    vox1 [_]\n",
        "    vox2 [C3:1bar]\n",
        "    vox3 [_]\n",
        "    pad1 [_]\n",
        "    pad2 [_]\n",
        "}\n",
        "song { #s }\n",
    );
    let g = compile_clean_str(clone_src);
    let has_vox2_carrier = g.connections.iter().any(|c| {
        !c.is_modulation
            && c.source_id == "car"
            && c.target_param.as_deref() == Some("carrier")
            && c.target_id.starts_with("vox2_vocoder")
    });
    let vox3_carriers: Vec<&str> = g
        .connections
        .iter()
        .filter(|c| {
            !c.is_modulation
                && c.target_param.as_deref() == Some("carrier")
                && c.target_id.starts_with("vox3_vocoder")
        })
        .map(|c| c.source_id.as_str())
        .collect();
    let has_pad2_sc = g.connections.iter().any(|c| {
        !c.is_modulation
            && c.source_id == "kick"
            && matches!(c.target_param.as_deref(), Some("sidechain" | "sc"))
            && c.target_id.starts_with("pad2_compress")
    });
    let has_car_trigger = g.events.iter().any(|e| e.target_id == "car");
    assert!(
        has_vox2_carrier && vox3_carriers == vec!["car2"] && has_pad2_sc && has_car_trigger,
        "Cloned secondary audio routing mismatch: vox2_carrier={has_vox2_carrier}, vox3_carriers={vox3_carriers:?}, pad2_sc={has_pad2_sc}, car_trigger={has_car_trigger}"
    );
    let st = render_stereo_finite(g, FRAMES_TWO_BEATS_120BPM_48K);
    assert!(
        stereo_rms(&st) > MIN_AUDIBLE_RMS,
        "Cloned `vox2` vocoded track rendered silent"
    );
}

#[test]
fn r39_f06_video_out_symbol_tag_lenses_return_valid_compilable_vocabularies() {
    let src = concat!(
        "bpm: 120\n",
        "lead = Saw(gain: -3db)\n",
        "vis = VideoOut(theme: #cyberpunk, scene: #neon_tunnel, transition: #portal, spectrum: #horizon_bars, scope: #full_lissajous, mirror: #horizontal)\n",
        "#s1 1bar {\n",
        "    lead [C3:1bar]\n",
        "    vis.scene = #plasma_aurora\n",
        "}\n",
        "#s2 1bar {\n",
        "    lead [G3:1bar]\n",
        "    vis.morph(#plasma_aurora -> #cyberpunk_spectrum, transition: #vortex)\n",
        "}\n",
        "song {\n",
        "    #s1\n",
        "    #s2\n",
        "}\n",
    );
    let tokens = Lexer::new(src)
        .tokenize()
        .expect("tokenize VideoOut source");
    let vals = extract_in_code_values(src, &tokens);
    let vis_tags: Vec<_> = vals
        .iter()
        .filter(|v| v.owner_id == "vis" && v.kind == InCodeTokenKind::SymbolTag)
        .collect();
    assert!(
        vis_tags.len() >= 7,
        "Expected symbol-tag lenses across VideoOut constructor, snap, and morph, got {}",
        vis_tags.len()
    );

    for lens_val in vis_tags {
        assert!(
            lens_val.allowed_tags.len() >= MIN_VIDEO_TAG_OPTIONS,
            "VideoOut `{}` (L{}) allowed_tags too short: {:?}",
            lens_val.param_name,
            lens_val.span.line,
            lens_val.allowed_tags
        );
        assert!(
            !lens_val
                .allowed_tags
                .iter()
                .any(|t| matches!(t.as_str(), "#overdrive" | "#fuzz" | "#poly")),
            "VideoOut `{}` leaked fallback distortion/synth tags: {:?}",
            lens_val.param_name,
            lens_val.allowed_tags
        );
        for cand in &lens_val.allowed_tags {
            let edited =
                apply_tag_selection(src, lens_val.span.start_byte, lens_val.span.end_byte, cand)
                    .unwrap_or_else(|e| panic!("apply_tag_selection `{cand}` failed: {e:?}"));
            let compiled = compile_clean_str(&edited.new_source);
            assert!(
                compiled.nodes.contains_key("vis"),
                "Candidate `{cand}` on VideoOut `{}` lost `vis` node",
                lens_val.param_name
            );
        }
    }
}
