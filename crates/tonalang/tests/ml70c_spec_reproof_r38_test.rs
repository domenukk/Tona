//! `ML.70c` Round-38 Gate R regression suite covering `R38-F01` .. `R38-F06`:
//! - `R38-F01`: Multi-cable `ModMap` fan-in sums per-cable zero-centered modulation deltas around a
//!   single outer `ModMap` center (`(base + offset_sum).clamp(lower, upper)`), and inline additive
//!   multi-modulator `+`/`-` expressions (`pan: Lfo(2hz) * 0.4 + Lfo(5hz) * 0.4`) emit all cables.
//! - `R38-F02`: Track copy-with-overrides (`b2 = b1(cutoff: 4khz)`) synchronizes companion series
//!   `{dst}_filter` (`LadderFilter`) parameters and modulation cables with overridden filter keys.
//! - `R38-F03`: `Granular(resample(...))` and `Wavetable(resample(...))` evaluate `resample(...)`
//!   once (`0` orphan `resample_*` nodes) without copying `Sampler`-only `"type": "sample"`.
//! - `R38-F04`: `.vocoder(carrier: resample(...))` and `.vocoder(resample(...))` rename inline
//!   `resample_*` carriers to stage-owned `{fx_id}_carrier` IDs and inject idle carrier triggers
//!   across downstream active playback windows, including multi-bar tiled carrier loops.
//! - `R38-F05`: Canonical `SPEC.md` §5.1 tie glyph `~` and repeated ties `~*N` in
//!   `resample(..., notes: [...])` sustain the preceding note/chord duration across tied steps.
//! - `R38-F06`: Surgical lenses include `VideoOut(...)` tracks in `extract_document_lens()` and
//!   strip `#<digits>` stage indices (`lead.eq#1.low = -5db`) to report `Eq` (`-24..=24` dB) bounds.

use std::path::{Path, PathBuf};

use tonalang::{
    compile, compile_file,
    lens::{extract_document_lens, values::extract_in_code_values},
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
const FRAMES_THREE_BEATS_120BPM_48K: usize = 72_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const FRAMES_EIGHT_BEATS_120BPM_48K: usize = 192_000;
const INNER_EDGE_SKIP_FRAMES: usize = 1_500;
const BEAT_WINDOW_SKIP_FRAMES: usize = 2_000;
const LFO_WINDOW_FRAMES: usize = 1_500;
const FILTER_WINDOW_FRAMES: usize = 3_000;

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
const TONE_HIGH_4KHZ: f32 = 4_000.0;

const HALF_STEREO_SUM: f32 = 0.5;
const ZERO_F32: f32 = 0.0;
const ZERO_F64: f64 = 0.0;
const MIN_RMS_DENOM: f32 = 1.0e-6;
const MIN_POWER_FLOOR: f64 = 1.0e-18;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_CABLE_DIFF: f32 = 1.0e-3;
const PAN_LR_RATIO_SWING_MIN: f32 = 1.35;
const PAN_LEFT_BIAS_MIN: f32 = 1.15;
const EXPECTED_CUTOFF_4KHZ: f64 = 4_000.0;
const EXPECTED_RES_NORM: f64 = 0.6;
const EXPECTED_RES_SCALED: f32 = 2.4;
const CUTOFF_TOL_HZ: f64 = 1.0;
const RES_TOL: f64 = 0.05;
const RES_TOL_F32: f32 = 0.05;
const BASS_HARMONIC_GAIN_RATIO_MIN: f64 = 4.0;
const FILTER_MOD_SWING_MIN: f64 = 1.40;
const TIE_SUSTAIN_RATIO_MIN: f32 = 4.0;

const LENS_SECTION_EQ1_LINE: usize = 14;
const LENS_SECTION_EQ2_LINE: usize = 15;
const LENS_SECTION_LPF2_TAG_LINE: usize = 13;
const EQ_MIN_DB: f64 = -24.0;
const EQ_MAX_DB: f64 = 24.0;
const BOUNDS_TOL: f64 = 1.0e-4;

#[must_use]
fn scratch_test_dir(sub: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("tonalang_ml70c_r38_gate_r")
        .join(format!("pid_{}", std::process::id()))
        .join(sub);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clean existing r38 test dir");
    }
    std::fs::create_dir_all(&dir).expect("create r38 test dir");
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
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| (x - y).abs())
        .fold(ZERO_F32, f32::max)
}

#[must_use]
fn goertzel_power(samples: &[f32], sample_rate_hz: f32, target_hz: f32) -> f64 {
    if samples.is_empty() {
        return ZERO_F64;
    }
    let omega = core::f64::consts::TAU * f64::from(target_hz) / f64::from(sample_rate_hz);
    let coeff = 2.0 * omega.cos();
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

#[must_use]
fn measure_pan_swing(stereo: &(Vec<f32>, Vec<f32>), frames: usize) -> f32 {
    let mut min_lr = f32::MAX;
    let mut max_lr = ZERO_F32;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + LFO_WINDOW_FRAMES <= frames.saturating_sub(INNER_EDGE_SKIP_FRAMES) {
        let lr = slice_rms(&stereo.0[pos..pos + LFO_WINDOW_FRAMES]).max(MIN_RMS_DENOM)
            / slice_rms(&stereo.1[pos..pos + LFO_WINDOW_FRAMES]).max(MIN_RMS_DENOM);
        min_lr = min_lr.min(lr);
        max_lr = max_lr.max(lr);
        pos += LFO_WINDOW_FRAMES;
    }
    max_lr / min_lr.max(MIN_RMS_DENOM)
}

#[must_use]
fn measure_bass_hl_swing(stereo: &(Vec<f32>, Vec<f32>), frames: usize) -> f64 {
    let mut min_hl = f64::MAX;
    let mut max_hl = ZERO_F64;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + FILTER_WINDOW_FRAMES <= frames.saturating_sub(INNER_EDGE_SKIP_FRAMES) {
        let mono: Vec<f32> = stereo.0[pos..pos + FILTER_WINDOW_FRAMES]
            .iter()
            .zip(&stereo.1[pos..pos + FILTER_WINDOW_FRAMES])
            .map(|(&l, &r)| HALF_STEREO_SUM * (l + r))
            .collect();
        let p_hi = goertzel_power(&mono, SR_48K, BASS_C3_H4_HZ)
            + goertzel_power(&mono, SR_48K, TONE_MID_1KHZ);
        let p_lo = goertzel_power(&mono, SR_48K, BASS_C3_F0_HZ).max(MIN_POWER_FLOOR);
        let hl = p_hi / p_lo;
        min_hl = min_hl.min(hl);
        max_hl = max_hl.max(hl);
        pos += FILTER_WINDOW_FRAMES;
    }
    max_hl / min_hl.max(MIN_POWER_FLOOR)
}

#[test]
fn r38_f01_multi_modulator_modmap_fan_in_and_inline_sum_pan() {
    let ws = scratch_test_dir("f01");
    write_three_tone_wav(&ws.join("audio/multi.wav"), FRAMES_FOUR_BEATS_120BPM_48K);

    let w1_vs = ws.join("w1_only.tona");
    let w2_vs = ws.join("w2_only.tona");
    let dual_vs = ws.join("dual_cable.tona");
    let inline_sum_vs = ws.join("inline_sum.tona");
    let inline_offset_diff_vs = ws.join("inline_offset_diff.tona");

    std::fs::write(
        &w1_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\nw1 = Lfo(2hz, shape: #sine)\ns = Sample(\"multi.wav\", pan: -0.3)\nw1 * 0.35 -> s.pan\n#s 1bar { s [C4:1bar] }\nsong { #s }\n",
    )
    .expect("write w1_only.tona");
    std::fs::write(
        &w2_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\nw2 = Lfo(5hz, shape: #triangle)\ns = Sample(\"multi.wav\", pan: -0.3)\nw2 * 0.35 -> s.pan\n#s 1bar { s [C4:1bar] }\nsong { #s }\n",
    )
    .expect("write w2_only.tona");
    std::fs::write(
        &dual_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\nw1 = Lfo(2hz, shape: #sine)\nw2 = Lfo(5hz, shape: #triangle)\ns = Sample(\"multi.wav\", pan: -0.3)\nw1 * 0.35 -> s.pan\nw2 * 0.35 -> s.pan\n#s 1bar { s [C4:1bar] }\nsong { #s }\n",
    )
    .expect("write dual_cable.tona");
    std::fs::write(
        &inline_sum_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\ns = Sample(\"multi.wav\", pan: Lfo(2hz, shape: #sine) * 0.4 + Lfo(5hz, shape: #triangle) * 0.4)\n#s 1bar { s [C4:1bar] }\nsong { #s }\n",
    )
    .expect("write inline_sum.tona");
    std::fs::write(
        &inline_offset_diff_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\ns = Sample(\"multi.wav\", pan: -0.25 + Lfo(2hz, shape: #sine) * 0.35 - Lfo(5hz, shape: #triangle) * 0.25)\n#s 1bar { s [C4:1bar] }\nsong { #s }\n",
    )
    .expect("write inline_offset_diff.tona");

    let st_w1 = render_stereo_finite(
        compile_file_clean_graph(&w1_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let st_w2 = render_stereo_finite(
        compile_file_clean_graph(&w2_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let st_dual = render_stereo_finite(
        compile_file_clean_graph(&dual_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );

    let dual_swing = measure_pan_swing(&st_dual, FRAMES_TWO_BEATS_120BPM_48K);
    let diff_vs_w1 = max_abs_diff(&st_w1.0, &st_dual.0);
    let diff_vs_w2 = max_abs_diff(&st_w2.0, &st_dual.0);
    assert!(
        dual_swing >= PAN_LR_RATIO_SWING_MIN
            && diff_vs_w1 >= MIN_CABLE_DIFF
            && diff_vs_w2 >= MIN_CABLE_DIFF,
        "Multi-cable ModMap fan-in must sum both LFO deltas without dropping w1 or w2: swing={dual_swing:.4}, diff_w1={diff_vs_w1:.6}, diff_w2={diff_vs_w2:.6}"
    );

    let st_inline = render_stereo_finite(
        compile_file_clean_graph(&inline_sum_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let inline_swing = measure_pan_swing(&st_inline, FRAMES_TWO_BEATS_120BPM_48K);
    assert!(
        inline_swing >= PAN_LR_RATIO_SWING_MIN,
        "Inline multi-LFO sum `pan: Lfo(2hz)*0.4 + Lfo(5hz)*0.4` must modulate pan dynamically: swing={inline_swing:.4}"
    );

    let st_off = render_stereo_finite(
        compile_file_clean_graph(&inline_offset_diff_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let off_swing = measure_pan_swing(&st_off, FRAMES_TWO_BEATS_120BPM_48K);
    let l_rms = slice_rms(
        &st_off.0[INNER_EDGE_SKIP_FRAMES..FRAMES_TWO_BEATS_120BPM_48K - INNER_EDGE_SKIP_FRAMES],
    );
    let r_rms = slice_rms(
        &st_off.1[INNER_EDGE_SKIP_FRAMES..FRAMES_TWO_BEATS_120BPM_48K - INNER_EDGE_SKIP_FRAMES],
    )
    .max(MIN_RMS_DENOM);
    assert!(
        off_swing >= PAN_LR_RATIO_SWING_MIN && l_rms / r_rms >= PAN_LEFT_BIAS_MIN,
        "Inline `-0.25 + Lfo(2hz)*0.35 - Lfo(5hz)*0.25` must swing pan with left bias: swing={off_swing:.4}, L/R={:.3}",
        l_rms / r_rms
    );

    std::fs::remove_dir_all(&ws).expect("cleanup f01 dir");
}

#[test]
fn r38_f02_cloned_track_overrides_sync_companion_auto_filter() {
    let b1_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 200hz, pitch_drift: 0, gain: -3db)\n#s 1bar { b1 [C3:1bar] }\nsong { #s }\n";
    let b2_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 200hz, pitch_drift: 0, gain: -3db)\nb2 = b1(cutoff: 4khz, res: 0.6)\n#s 1bar { b1 [_] ; b2 [C3:1bar] }\nsong { #s }\n";
    let b3_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 200hz, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\nb2 = b1(cutoff: 4khz)\nb3 = b2 { cutoff: 1.2khz + Lfo(4hz, shape: #sine) * 0.8 }\n#s 1bar { b1 [_] ; b2 [_] ; b3 [C3:1bar] }\nsong { #s }\n";
    let b4_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 200hz, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\nb2 = b1(cutoff: 4khz)\nb3 = b2 { cutoff: 1.2khz + Lfo(4hz, shape: #sine) * 0.8 }\nb4 = b3(cutoff: 800hz)\n#s 1bar { b1 [_] ; b2 [_] ; b3 [_] ; b4 [C3:1bar] }\nsong { #s }\n";

    let gb1 = compile_clean_str(b1_src);
    let gb2 = compile_clean_str(b2_src);
    let f_cut = gb2
        .nodes
        .get("b2_filter")
        .and_then(|n| n.params.get("cutoff"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(ZERO_F64);
    let f_res = gb2
        .nodes
        .get("b2_filter")
        .and_then(|n| n.params.get("res").or_else(|| n.params.get("resonance")))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(ZERO_F64);
    let (sg, name_to_id) = tonalang::audio_engine_bridge::compile_to_serialized_graph(&gb2);
    let ser_res = name_to_id
        .get("b2_filter")
        .and_then(|nid| sg.nodes.get(nid))
        .and_then(|sn| sn.parameters.get("res"))
        .copied()
        .unwrap_or(ZERO_F32);
    assert!(
        (f_cut - EXPECTED_CUTOFF_4KHZ).abs() <= CUTOFF_TOL_HZ
            && (f_res - EXPECTED_RES_NORM).abs() <= RES_TOL
            && (ser_res - EXPECTED_RES_SCALED).abs() <= RES_TOL_F32,
        "Expected cloned `b2_filter` cutoff=4000Hz, norm_res=0.6, ser_res=2.4, got cutoff={f_cut}, norm_res={f_res}, ser_res={ser_res}"
    );

    let sb1 = render_stereo_finite(gb1, FRAMES_ONE_BEAT_120BPM_48K);
    let sb2 = render_stereo_finite(gb2, FRAMES_ONE_BEAT_120BPM_48K);
    let seg1 = &sb1.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES];
    let seg2 = &sb2.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES];
    let hl1 = (goertzel_power(seg1, SR_48K, BASS_C3_H4_HZ)
        + goertzel_power(seg1, SR_48K, TONE_MID_1KHZ))
        / goertzel_power(seg1, SR_48K, BASS_C3_F0_HZ).max(MIN_POWER_FLOOR);
    let hl2 = (goertzel_power(seg2, SR_48K, BASS_C3_H4_HZ)
        + goertzel_power(seg2, SR_48K, TONE_MID_1KHZ))
        / goertzel_power(seg2, SR_48K, BASS_C3_F0_HZ).max(MIN_POWER_FLOOR);
    assert!(
        hl2 >= hl1 * BASS_HARMONIC_GAIN_RATIO_MIN,
        "Cloned `b2 = b1(cutoff: 4khz)` must open series `b2_filter`: hl1={hl1:.5}, hl2={hl2:.5}"
    );

    let b_ref_src = "bpm: 120\nmastering: #raw\nautomix: off\nb4 = Bass(cutoff: 800hz, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 1bar { b4 [C3:1bar] }\nsong { #s }\n";
    let sb3 = render_stereo_finite(compile_clean_str(b3_src), FRAMES_TWO_BEATS_120BPM_48K);
    let gb4 = compile_clean_str(b4_src);
    assert!(
        !gb4.connections
            .iter()
            .any(|c| c.is_modulation && (c.target_id == "b4" || c.target_id == "b4_filter")),
        "Scalar override `b4 = b3(cutoff: 800hz)` must clear modulation cables on both `b4` and `b4_filter`"
    );
    let sb4 = render_stereo_finite(gb4, FRAMES_TWO_BEATS_120BPM_48K);
    let sb_ref = render_stereo_finite(compile_clean_str(b_ref_src), FRAMES_TWO_BEATS_120BPM_48K);
    let swing_b3 = measure_bass_hl_swing(&sb3, FRAMES_TWO_BEATS_120BPM_48K);
    let b4_vs_ref_diff = max_abs_diff(&sb4.0, &sb_ref.0);
    assert!(
        swing_b3 >= FILTER_MOD_SWING_MIN && b4_vs_ref_diff <= MIN_RMS_DENOM,
        "Cloned `b3` inline LFO must modulate `b3_filter` and `b4` scalar override must match unmodulated `Bass(cutoff: 800hz)`: b3_swing={swing_b3:.3}, b4_vs_ref_diff={b4_vs_ref_diff:.6}"
    );
}

#[test]
fn r38_f03_granular_and_wavetable_resample_no_orphan_nodes_or_type_pollution() {
    for (lbl, decl_stmt, play_stmt) in [
        (
            "Granular_decl",
            "c = Granular(resample(Sine(attack: 1ms, release: 5ms, gain: 0db), dur: 1bar, notes: [A4:4]), density: 40, size: 80)",
            "c [C4:1bar]",
        ),
        (
            "Granular_chained",
            "c = Granular(resample(Sine(attack: 1ms, release: 5ms, gain: 0db), dur: 1bar, notes: [A4:4]), density: 40, size: 80).lpf(cutoff: 4khz)",
            "c [C4:1bar]",
        ),
        (
            "Wavetable_decl",
            "c = Wavetable(resample(Saw(attack: 1ms, release: 5ms, gain: 0db), dur: 1bar, notes: [A3:4]), midi_controlled: 1)",
            "c [A3:1bar]",
        ),
        (
            "Wavetable_chained",
            "c = Wavetable(resample(Saw(attack: 1ms, release: 5ms, gain: 0db), dur: 1bar, notes: [A3:4]), midi_controlled: 1).lpf(cutoff: 4khz)",
            "c [A3:1bar]",
        ),
    ] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n{decl_stmt}\n#s 1bar {{ {play_stmt} }}\nsong {{ #s }}\n"
        );
        let graph = compile_clean_str(&src);
        assert!(
            !graph.nodes.keys().any(|k| k.starts_with("resample_")),
            "{lbl}: left orphan `resample_*` node in CompiledGraph: {:?}",
            graph.nodes.keys().collect::<Vec<_>>()
        );
        let root_node = graph
            .nodes
            .get("c")
            .unwrap_or_else(|| panic!("{lbl}: missing node `c`"));
        assert!(
            root_node
                .params
                .get("sample")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| s.starts_with("@resample/")),
            "{lbl}: expected `@resample/...` sample parameter on `c`, got {:?}",
            root_node.params
        );
        assert!(
            root_node
                .params
                .get("type")
                .and_then(serde_json::Value::as_str)
                != Some("sample"),
            "{lbl}: non-Sampler module `{}` polluted with Sampler `type: \"sample\"`: {:?}",
            root_node.module_type,
            root_node.params
        );
        let stereo = render_stereo_finite(graph, FRAMES_ONE_BEAT_120BPM_48K);
        let rms = stereo_rms(&stereo);
        assert!(
            rms > MIN_AUDIBLE_RMS,
            "{lbl}: rendered silent (rms={rms:.6})"
        );
    }
}

#[test]
fn r38_f04_vocoder_inline_resample_carrier_stage_id_and_audible_render() {
    for (lbl, decl_stmt) in [
        (
            "vocoder_carrier_kw",
            "c = Saw(gain: 0db).vocoder(carrier: resample(Saw(attack: 1ms, release: 5ms, gain: 0db), dur: 1bar, notes: [A4:4]), bands: 16, mix: 1.0)",
        ),
        (
            "vocoder_carrier_pos",
            "c = Saw(gain: 0db).vocoder(resample(Saw(attack: 1ms, release: 5ms, gain: 0db), dur: 1bar, notes: [A4:4]), bands: 16, mix: 1.0)",
        ),
    ] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n{decl_stmt}\n#s 2bars {{ c [C3:2bars] }}\nsong {{ #s }}\n"
        );
        let graph = compile_clean_str(&src);
        assert!(
            !graph.nodes.keys().any(|k| k.starts_with("resample_")),
            "{lbl}: left raw `resample_*` node ID in CompiledGraph: {:?}",
            graph.nodes.keys().collect::<Vec<_>>()
        );
        assert!(
            graph.nodes.keys().any(|k| k.ends_with("_carrier")),
            "{lbl}: expected stage-owned `*_carrier` node in CompiledGraph, got {:?}",
            graph.nodes.keys().collect::<Vec<_>>()
        );

        let stereo = render_stereo_finite(graph, FRAMES_EIGHT_BEATS_120BPM_48K);
        let bar1_rms = slice_rms(
            &stereo.0
                [INNER_EDGE_SKIP_FRAMES..FRAMES_FOUR_BEATS_120BPM_48K - INNER_EDGE_SKIP_FRAMES],
        );
        let bar2_rms = slice_rms(
            &stereo.0[FRAMES_FOUR_BEATS_120BPM_48K + INNER_EDGE_SKIP_FRAMES
                ..FRAMES_EIGHT_BEATS_120BPM_48K - INNER_EDGE_SKIP_FRAMES],
        );
        assert!(
            bar1_rms > MIN_AUDIBLE_RMS && bar2_rms > MIN_AUDIBLE_RMS,
            "{lbl}: vocoder with inline resample(...) carrier must render audibly across both bar 1 and bar 2 (bar1_rms={bar1_rms:.6}, bar2_rms={bar2_rms:.6})"
        );
    }
}

#[test]
fn r38_f05_resample_notes_canonical_tilde_tie_and_repeated_ties() {
    let tie1_src = "bpm: 120\nmastering: #raw\nautomix: off\nt = Sample(resample(Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: 0db), dur: 1bar, notes: [A4 ~ _ _]))\n#s 1bar { t [C4:1bar] }\nsong { #s }\n";
    let tie2_src = "bpm: 120\nmastering: #raw\nautomix: off\nt = Sample(resample(Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: 0db), dur: 1bar, notes: [A4 ~ * 2 _]))\n#s 1bar { t [C4:1bar] }\nsong { #s }\n";

    let st1 = render_stereo_finite(compile_clean_str(tie1_src), FRAMES_FOUR_BEATS_120BPM_48K);
    let b2_rms_1 = slice_rms(
        &st1.0[FRAMES_ONE_BEAT_120BPM_48K + BEAT_WINDOW_SKIP_FRAMES
            ..FRAMES_TWO_BEATS_120BPM_48K - BEAT_WINDOW_SKIP_FRAMES],
    );
    let b3_rms_1 = slice_rms(
        &st1.0[FRAMES_TWO_BEATS_120BPM_48K + BEAT_WINDOW_SKIP_FRAMES
            ..FRAMES_THREE_BEATS_120BPM_48K - BEAT_WINDOW_SKIP_FRAMES],
    )
    .max(MIN_RMS_DENOM);
    let b4_rms_1 = slice_rms(
        &st1.0[FRAMES_THREE_BEATS_120BPM_48K + BEAT_WINDOW_SKIP_FRAMES
            ..FRAMES_FOUR_BEATS_120BPM_48K - BEAT_WINDOW_SKIP_FRAMES],
    )
    .max(MIN_RMS_DENOM);
    assert!(
        b2_rms_1 > MIN_AUDIBLE_RMS
            && b2_rms_1 / b4_rms_1 >= TIE_SUSTAIN_RATIO_MIN
            && b2_rms_1 / b3_rms_1 >= TIE_SUSTAIN_RATIO_MIN,
        "Canonical `[A4 ~ _ _]` must sustain A4 through beat 2 and rest on beats 3-4: b2={b2_rms_1:.5}, b3={b3_rms_1:.5}, b4={b4_rms_1:.5}"
    );

    let st2 = render_stereo_finite(compile_clean_str(tie2_src), FRAMES_FOUR_BEATS_120BPM_48K);
    let b3_rms_2 = slice_rms(
        &st2.0[FRAMES_TWO_BEATS_120BPM_48K + BEAT_WINDOW_SKIP_FRAMES
            ..FRAMES_THREE_BEATS_120BPM_48K - BEAT_WINDOW_SKIP_FRAMES],
    );
    let b4_rms_2 = slice_rms(
        &st2.0[FRAMES_THREE_BEATS_120BPM_48K + BEAT_WINDOW_SKIP_FRAMES
            ..FRAMES_FOUR_BEATS_120BPM_48K - BEAT_WINDOW_SKIP_FRAMES],
    )
    .max(MIN_RMS_DENOM);
    assert!(
        b3_rms_2 > MIN_AUDIBLE_RMS && b3_rms_2 / b4_rms_2 >= TIE_SUSTAIN_RATIO_MIN,
        "Repeated tie `[A4 ~*2 _]` must sustain A4 through beat 3 and rest on beat 4: b3={b3_rms_2:.5}, b4={b4_rms_2:.5}"
    );
}

#[test]
fn r38_f06_surgical_lenses_video_out_track_and_staged_hash_bounds() {
    let lens_src = concat!(
        "bpm: 120\n",
        "lead = Saw(gain: -3db)\n",
        "    .lpf(cutoff: 800hz, type: #svf)\n",
        "    .lpf(cutoff: 2.4khz, type: #ladder)\n",
        "    .eq(low: -3db)\n",
        "    .eq(high: +2db)\n",
        "lp_inst = Looper(bars: 2)\n",
        "grp_bus = Bus(lead).compress(threshold: -14db)\n",
        "vis = VideoOut(theme: #cyberpunk, bloom: 0.6)\n",
        "#s 1bar {\n",
        "    lead [C3:1bar]\n",
        "    lead.lpf#1.cutoff = 650hz\n",
        "    lead.lpf#2.type = #diode\n",
        "    lead.eq#1.low = -5db\n",
        "    lead.eq#2.high = +4db\n",
        "    vis #plasma_aurora\n",
        "}\n",
        "song { #s }\n",
    );

    let doc = extract_document_lens(lens_src);
    for id in ["lead", "lp_inst", "grp_bus", "vis"] {
        assert!(
            doc.instruments.iter().any(|i| i.instrument_id == id),
            "extract_document_lens().instruments missing `{id}` (got {:?})",
            doc.instruments
                .iter()
                .map(|x| &x.instrument_id)
                .collect::<Vec<_>>()
        );
    }

    let tokens = Lexer::new(lens_src)
        .tokenize()
        .expect("tokenize lens_src cleanly");
    let vals = extract_in_code_values(lens_src, &tokens);

    for (lbl, line, pname) in [
        ("lead.eq#1.low = -5db", LENS_SECTION_EQ1_LINE, "low"),
        ("lead.eq#2.high = +4db", LENS_SECTION_EQ2_LINE, "high"),
    ] {
        let v = vals
            .iter()
            .find(|v| v.span.line == line && v.param_name == pname)
            .unwrap_or_else(|| panic!("missing lens value for {lbl}"));
        assert!(
            (v.min_value - EQ_MIN_DB).abs() <= BOUNDS_TOL
                && (v.max_value - EQ_MAX_DB).abs() <= BOUNDS_TOL,
            "{lbl} bounds mismatch: got {}..={} (expected {EQ_MIN_DB}..={EQ_MAX_DB})",
            v.min_value,
            v.max_value
        );
    }

    let tag_v = vals
        .iter()
        .find(|v| v.span.line == LENS_SECTION_LPF2_TAG_LINE && v.param_name == "type")
        .unwrap_or_else(|| panic!("missing symbol tag lens for `lead.lpf#2.type = #diode`"));
    assert!(
        tag_v.allowed_tags.iter().any(|t| t == "#svf")
            && tag_v.allowed_tags.iter().any(|t| t == "#ladder"),
        "Staged `lead.lpf#2.type = #diode` missing filter topology tags: {:?}",
        tag_v.allowed_tags
    );
}
