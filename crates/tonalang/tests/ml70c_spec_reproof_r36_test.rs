//! `ML.70c` Round-36 Gate R regression suite covering `R36-F01` .. `R36-F06`:
//! - `R36-F01`: `Sample({ C4: "tone.wav", ... })` resolves workspace-relative zone paths and
//!   loads real multi-zone PCM buffers into `SamplerNode` with non-overlapping MIDI key ranges and
//!   accurate dB gain scaling (`0db`..`+12db`), never falling back to synthetic `"amen_break"`.
//! - `R36-F02`: `Evaluator::eval_builtin_audio` evaluates `Audio(gain: ...)` via
//!   `eval_node_param_with_inline_modulation`, wiring inline `Lfo(...)` modulation cables.
//! - `R36-F03`: Surgical lenses preserve unary `+` spans (`+6db`), recognize `Audio`/`Multisample`
//!   instruments, expose dB numeric bounds (`-48.0..=12.0412`) on linear-gain parameters when
//!   dB-suffixed, and expose `#ladder` / `#svf` topology tags on filter stages.
//! - `R36-F04`: Strict unit & `<= +12db` (`0.0..=4.0`) gain diagnostics reject out-of-range and
//!   wrong-unit values across `#section` juxtaposition clips, `song {}` clip rows, `song {}`
//!   automation lanes, and `#section` `=` ramp / step-sequence assignments.
//! - `R36-F05`: Invoking `"*.wav"` audio file clips on non-audio tracks (`Bus()`, `Saw()` /
//!   `PolySynth`) via call, juxtaposition, or `song {}` clip row emits `SEVERITY_ERROR`.
//! - `R36-F06`: `tona_fmt_fix` uses acronym-aware `pascal_to_snake` so `> EQ(...)`, `> LPF(...)`,
//!   `> HPF(...)`, `> BPF(...)`, and `> DJFilter(...)` rewrite to `.eq(...)`, `.lpf(...)`,
//!   `.hpf(...)`, `.bpf(...)`, and `.dj_filter(...)`.

use std::path::Path;

use tonalang::{
    compile, compile_file, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
    lens::{
        extract_document_lens,
        values::{
            apply_tag_selection, apply_value_scrub, apply_value_scrub_checked,
            extract_in_code_values,
        },
    },
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const INNER_EDGE_SKIP_FRAMES: usize = 1_500;
const LFO_WINDOW_FRAMES: usize = 1_500;

const WAV_CHANNELS_STEREO: u16 = 2;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_BYTES_PER_BYTE: u16 = 8;
const WAV_RIFF_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_HEADER_TOTAL_BYTES: usize = 44;
const WAV_FMT_CHUNK_SIZE_PCM: u32 = 16;
const WAV_AUDIO_FORMAT_PCM: u16 = 1;
const WAV_SAMPLE_RATE_48K: u32 = 48_000;
const WAV_HEADROOM_AMP_I16: f32 = 1_800.0;
const WAV_STANDARD_AMP_I16: f32 = 8_000.0;

const TONE_SYNTH_KICK_62HZ: f32 = 62.0;
const TONE_LOW_220HZ: f32 = 220.0;
const TONE_440HZ: f32 = 440.0;
const TONE_HIGH_880HZ: f32 = 880.0;

const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_POWER_FLOOR: f64 = 1.0e-18;
const ZONE_TONE_SELECTIVITY_MIN: f64 = 100.0;
const MULTI_ZONE_SELECTIVITY_MIN: f64 = 50.0;

const MINUS_6DB_RATIO_MIN: f32 = 0.46;
const MINUS_6DB_RATIO_MAX: f32 = 0.54;
const UNITY_RATIO_MIN: f32 = 0.94;
const UNITY_RATIO_MAX: f32 = 1.06;
const PLUS_3DB_RATIO_MIN: f32 = 1.33;
const PLUS_3DB_RATIO_MAX: f32 = 1.50;
const PLUS_6DB_RATIO_MIN: f32 = 1.88;
const PLUS_6DB_RATIO_MAX: f32 = 2.12;
const PLUS_12DB_RATIO_MIN: f32 = 3.75;
const PLUS_12DB_RATIO_MAX: f32 = 4.15;
const LFO_MAX_RATIO_MIN: f32 = 2.40;
const LFO_SWING_MIN: f32 = 0.50;

const LENS_EXPECTED_PLUS_6DB: f64 = 6.0;
const LENS_SCRUB_MINUS_3DB: f64 = -3.0;
const LENS_DB_MIN_FLOOR: f64 = -48.0;
const LENS_SAMPLER_MAX_DB_FLOOR: f64 = 12.0;
const LENS_SAMPLER_MAX_LINEAR: f64 = 4.0;
const LENS_BOUNDS_TOL: f64 = 1.0e-5;
const LINE_SAMPLE_PLUS_6DB: usize = 3;
const LINE_AUDIO_MINUS_3DB: usize = 5;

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
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn goertzel_power(samples: &[f32], sample_rate_hz: f32, target_hz: f32) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let omega = core::f64::consts::TAU * f64::from(target_hz) / f64::from(sample_rate_hz);
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    for &sample in samples {
        let s = f64::from(sample) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2;
    let n = samples.len() as f64;
    power.max(0.0) / (n * n)
}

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

fn write_pcm_stereo_wav(path: &Path, frames: &[(i16, i16)]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create wav parent directory");
    }
    let block_align: u16 = WAV_CHANNELS_STEREO * (WAV_BITS_PER_SAMPLE_16 / WAV_BYTES_PER_BYTE);
    let byte_rate: u32 = WAV_SAMPLE_RATE_48K * u32::from(block_align);
    let data_bytes: u32 = (frames.len() * usize::from(block_align)) as u32;
    let riff_size: u32 = WAV_RIFF_HEADER_EXTRA_BYTES + data_bytes;

    let mut bytes = Vec::with_capacity(WAV_HEADER_TOTAL_BYTES + (data_bytes as usize));
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&WAV_FMT_CHUNK_SIZE_PCM.to_le_bytes());
    bytes.extend_from_slice(&WAV_AUDIO_FORMAT_PCM.to_le_bytes());
    bytes.extend_from_slice(&WAV_CHANNELS_STEREO.to_le_bytes());
    bytes.extend_from_slice(&WAV_SAMPLE_RATE_48K.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&WAV_BITS_PER_SAMPLE_16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for &(left, right) in frames {
        bytes.extend_from_slice(&left.to_le_bytes());
        bytes.extend_from_slice(&right.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write pcm stereo wav fixture");
}

fn write_sine_wav_amp(path: &Path, freq_hz: f32, amp_i16: f32, total_frames: usize) {
    let mut frames = Vec::with_capacity(total_frames);
    for idx in 0..total_frames {
        let phase = (idx as f32) * freq_hz * core::f32::consts::TAU / (WAV_SAMPLE_RATE_48K as f32);
        let sample = (phase.sin() * amp_i16) as i16;
        frames.push((sample, sample));
    }
    write_pcm_stereo_wav(path, &frames);
}

fn measure_single_beat_rms(ws: &Path, label: &str, src: &str) -> f32 {
    let vs_path = ws.join(format!("{label}.tona"));
    std::fs::write(&vs_path, src).expect("write probe script");
    let stereo = render_stereo_finite(
        compile_file_clean_graph(&vs_path),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    slice_rms(
        &stereo.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES],
    )
}

#[test]
fn r36_f01_multisample_zone_path_resolution_pitch_split_and_db_gain_rendering() {
    let tmp = tempfile::tempdir().expect("create r36_f01 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/tone.wav"),
        TONE_440HZ,
        WAV_HEADROOM_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    write_sine_wav_amp(
        &ws.join("audio/low_220.wav"),
        TONE_LOW_220HZ,
        WAV_STANDARD_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    write_sine_wav_amp(
        &ws.join("audio/high_880.wav"),
        TONE_HIGH_880HZ,
        WAV_STANDARD_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let base_vs = ws.join("multi_base.tona");
    std::fs::write(
        &base_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         m1 = Sample({ C4: \"tone.wav\" }, attack: 1ms, release: 5ms)\n\
         #s 1bar { m1 [C4:4] }\n\
         song { #s }\n",
    )
    .expect("write multi_base.tona");
    let base_stereo = render_stereo_finite(
        compile_file_clean_graph(&base_vs),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    let seg =
        &base_stereo.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES];
    let p_440 = goertzel_power(seg, SR_48K, TONE_440HZ);
    let p_62 = goertzel_power(seg, SR_48K, TONE_SYNTH_KICK_62HZ).max(MIN_POWER_FLOOR);
    assert!(
        p_440 / p_62 >= ZONE_TONE_SELECTIVITY_MIN,
        "`Sample({{ C4: \"tone.wav\" }})` must render zone WAV rather than synthetic fallback: P440/P62={:.4}",
        p_440 / p_62
    );
    let multi_base = slice_rms(seg);
    assert!(multi_base > MIN_AUDIBLE_RMS);

    for (db_lit, lo, hi) in [
        ("0db", UNITY_RATIO_MIN, UNITY_RATIO_MAX),
        ("-6db", MINUS_6DB_RATIO_MIN, MINUS_6DB_RATIO_MAX),
        ("+3db", PLUS_3DB_RATIO_MIN, PLUS_3DB_RATIO_MAX),
        ("+6db", PLUS_6DB_RATIO_MIN, PLUS_6DB_RATIO_MAX),
        ("+12db", PLUS_12DB_RATIO_MIN, PLUS_12DB_RATIO_MAX),
    ] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             m1 = Sample({{ C4: \"tone.wav\" }}, attack: 1ms, release: 5ms, gain: {db_lit}).hpf(20hz)\n\
             #s 1bar {{ m1 [C4:4] }}\n\
             song {{ #s }}\n"
        );
        let rms = measure_single_beat_rms(ws, &format!("multi_{db_lit}"), &src);
        let ratio = rms / multi_base;
        assert!(
            (lo..=hi).contains(&ratio),
            "`Sample(..., gain: {db_lit})` ratio {ratio:.4} outside [{lo:.2}, {hi:.2}]"
        );
    }

    let c3_vs = ws.join("split_c3.tona");
    std::fs::write(
        &c3_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         m2 = Sample({ C3: \"low_220.wav\", C5: \"high_880.wav\" }, attack: 1ms, release: 5ms)\n\
         #s 1bar { m2 [C3:4] }\nsong { #s }\n",
    )
    .expect("write split_c3.tona");
    let c3_buf = render_stereo_finite(compile_file_clean_graph(&c3_vs), FRAMES_ONE_BEAT_120BPM_48K);
    let c3_seg =
        &c3_buf.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES];
    let c3_ratio = goertzel_power(c3_seg, SR_48K, TONE_LOW_220HZ)
        / goertzel_power(c3_seg, SR_48K, TONE_HIGH_880HZ).max(MIN_POWER_FLOOR);
    assert!(
        c3_ratio >= MULTI_ZONE_SELECTIVITY_MIN,
        "Playing C3 must select low_220.wav zone, got P220/P880={c3_ratio:.2}"
    );

    let c5_vs = ws.join("split_c5.tona");
    std::fs::write(
        &c5_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         m2 = Sample({ C3: \"low_220.wav\", C5: \"high_880.wav\" }, attack: 1ms, release: 5ms)\n\
         #s 1bar { m2 [C5:4] }\nsong { #s }\n",
    )
    .expect("write split_c5.tona");
    let c5_buf = render_stereo_finite(compile_file_clean_graph(&c5_vs), FRAMES_ONE_BEAT_120BPM_48K);
    let c5_seg =
        &c5_buf.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES];
    let c5_ratio = goertzel_power(c5_seg, SR_48K, TONE_HIGH_880HZ)
        / goertzel_power(c5_seg, SR_48K, TONE_LOW_220HZ).max(MIN_POWER_FLOOR);
    assert!(
        c5_ratio >= MULTI_ZONE_SELECTIVITY_MIN,
        "Playing C5 must select high_880.wav zone, got P880/P220={c5_ratio:.2}"
    );
}

#[test]
fn r36_f02_audio_constructor_inline_lfo_modulation_wires_cable_and_swings_amplitude() {
    let tmp = tempfile::tempdir().expect("create r36_f02 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/tone.wav"),
        TONE_440HZ,
        WAV_HEADROOM_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let base_rms = measure_single_beat_rms(
        ws,
        "audio_base",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio()\n\
         #s 1bar { vox(\"tone.wav\", dur: 1bar) }\n\
         song { #s }\n",
    );
    assert!(
        base_rms > MIN_AUDIBLE_RMS,
        "Baseline `Audio()` clip must be audible, got {base_rms}"
    );

    let lfo_vs = ws.join("audio_inline_lfo.tona");
    std::fs::write(
        &lfo_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio(gain: 2.2 + Lfo(4hz, shape: #sine) * 0.6)\n\
         #s 1bar { vox(\"tone.wav\", dur: 1bar) }\n\
         song { #s }\n",
    )
    .expect("write audio_inline_lfo.tona");
    let graph = compile_file_clean_graph(&lfo_vs);
    assert!(
        graph.connections.iter().any(|c| c.is_modulation),
        "Expected inline `is_modulation` cable on `Audio(gain: 2.2 + Lfo(4hz, shape: #sine) * 0.6)`"
    );

    let stereo = render_stereo_finite(graph, FRAMES_TWO_BEATS_120BPM_48K);
    let mut min_win = f32::MAX;
    let mut max_win = 0.0_f32;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + LFO_WINDOW_FRAMES <= FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES {
        let ratio = slice_rms(&stereo.0[pos..pos + LFO_WINDOW_FRAMES]) / base_rms;
        min_win = min_win.min(ratio);
        max_win = max_win.max(ratio);
        pos += LFO_WINDOW_FRAMES;
    }
    assert!(
        max_win >= LFO_MAX_RATIO_MIN && max_win - min_win >= LFO_SWING_MIN,
        "Inline LFO on `Audio(gain: ...)` failed amplitude swing: min_ratio={min_win:.4}, max_ratio={max_win:.4}, swing={:.4}",
        max_win - min_win
    );
}

#[test]
fn r36_f03_surgical_lens_unary_plus_db_scrub_audio_instruments_and_filter_topology_tags() {
    let tmp = tempfile::tempdir().expect("create r36_f03 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/tone.wav"),
        TONE_440HZ,
        WAV_STANDARD_AMP_I16,
        FRAMES_ONE_BEAT_120BPM_48K,
    );

    let lens_src = "bpm: 120\n\
        s_lin = Sample(\"tone.wav\", gain: 0.8)\n\
        s_db = Sample(\"tone.wav\", gain: +6db)\n\
        m_inst = Sample({ C4: \"tone.wav\" }, gain: 0db)\n\
        vox = Audio(gain: -3db).bpf(1khz, res: 0.5, type: #ladder)\n\
        lead = Audio()\n\
        #s 1bar {\n\
            s_lin [C4]\n\
            s_db [C4]\n\
            m_inst [C4]\n\
            vox(\"tone.wav\", dur: 1bar)\n\
            lead(\"tone.wav\", dur: 1bar, gain: -6db)\n\
        }\n\
        song { #s }\n";

    let doc_lens = extract_document_lens(lens_src);
    for inst_id in ["s_lin", "s_db", "m_inst", "vox", "lead"] {
        assert!(
            doc_lens
                .instruments
                .iter()
                .any(|i| i.instrument_id == inst_id),
            "`extract_document_lens().instruments` missing `{inst_id}`"
        );
    }

    let tokens = Lexer::new(lens_src).tokenize().expect("tokenize lens_src");
    let ic_vals = extract_in_code_values(lens_src, &tokens);

    let lin_v = ic_vals
        .iter()
        .find(|v| v.owner_id == "s_lin" && v.param_name == "gain")
        .expect("find s_lin gain lens");
    assert!(
        lin_v.min_value.abs() <= LENS_BOUNDS_TOL
            && (lin_v.max_value - LENS_SAMPLER_MAX_LINEAR).abs() <= LENS_BOUNDS_TOL,
        "Linear `Sample` gain bounds expected 0..=4, got {}..={}",
        lin_v.min_value,
        lin_v.max_value
    );

    let plus6_v = ic_vals
        .iter()
        .find(|v| v.span.line == LINE_SAMPLE_PLUS_6DB && v.raw_text.contains("6db"))
        .expect("find +6db lens on line 3");
    assert_eq!(plus6_v.param_name, "gain");
    assert_eq!(plus6_v.raw_text, "+6db");
    assert!(
        (plus6_v.numeric_value.unwrap_or(0.0) - LENS_EXPECTED_PLUS_6DB).abs() <= LENS_BOUNDS_TOL
    );
    assert!(plus6_v.min_value <= LENS_DB_MIN_FLOOR + LENS_BOUNDS_TOL);
    assert!(plus6_v.max_value >= LENS_SAMPLER_MAX_DB_FLOOR);

    let scrubbed = apply_value_scrub_checked(
        lens_src,
        plus6_v.span.start_byte,
        plus6_v.span.end_byte,
        &plus6_v.raw_text,
        "-3db",
    )
    .expect("apply_value_scrub_checked +6db -> -3db");
    assert!(
        !scrubbed.contains("+-3db") && scrubbed.contains("gain: -3db"),
        "Scrubbed source corrupted `+6db` -> `-3db`:\n{scrubbed}"
    );
    let scrubbed_vs = ws.join("scrubbed.tona");
    std::fs::write(&scrubbed_vs, tona_fmt(&scrubbed)).expect("write scrubbed.tona");
    assert!(!compile_file_clean_graph(&scrubbed_vs).nodes.is_empty());

    let ui_scrub = apply_value_scrub(
        lens_src,
        plus6_v.span.start_byte,
        plus6_v.span.end_byte,
        LENS_SCRUB_MINUS_3DB,
        Some("db"),
    )
    .expect("apply_value_scrub +6db -> -3.0db");
    assert!(
        !ui_scrub.new_source.contains("+-3db") && ui_scrub.new_source.contains("gain: -3db"),
        "apply_value_scrub emitted corrupted unary plus:\n{}",
        ui_scrub.new_source
    );

    let vox_v = ic_vals
        .iter()
        .find(|v| v.span.line == LINE_AUDIO_MINUS_3DB && v.param_name == "gain")
        .expect("find Audio(gain: -3db) lens");
    assert_eq!(vox_v.owner_id, "vox");
    assert!(
        vox_v.min_value <= LENS_SCRUB_MINUS_3DB && vox_v.max_value >= LENS_SAMPLER_MAX_DB_FLOOR,
        "Expected dB bounds covering -3.0..=12.04 on `Audio(gain: -3db)`, got {}..={}",
        vox_v.min_value,
        vox_v.max_value
    );

    let ladder_tag = ic_vals
        .iter()
        .find(|v| v.raw_text == "#ladder")
        .expect("find #ladder tag lens");
    assert!(
        ladder_tag.allowed_tags.iter().any(|t| t == "#ladder")
            && ladder_tag.allowed_tags.iter().any(|t| t == "#svf"),
        "Expected `#ladder` and `#svf` in `.bpf` allowed_tags, got {:?}",
        ladder_tag.allowed_tags
    );
    let tag_edited = apply_tag_selection(
        lens_src,
        ladder_tag.span.start_byte,
        ladder_tag.span.end_byte,
        "#svf",
    )
    .expect("apply_tag_selection #svf");
    let tag_vs = ws.join("tag_edited.tona");
    std::fs::write(&tag_vs, &tag_edited.new_source).expect("write tag_edited.tona");
    assert!(!compile_file_clean_graph(&tag_vs).nodes.is_empty());
}

#[test]
fn r36_f04_strict_gain_unit_and_range_diagnostics_across_juxta_song_lanes_and_ramps() {
    let tmp = tempfile::tempdir().expect("create r36_f04 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/tone.wav"),
        TONE_440HZ,
        WAV_HEADROOM_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let valid_vs = ws.join("valid_gains.tona");
    std::fs::write(
        &valid_vs,
        "bpm: 120\n\
         s1 = Sample(\"tone.wav\", gain: -12db)\n\
         s2 = Sample(\"tone.wav\", gain: +12db)\n\
         vox = Audio(gain: 0db)\n\
         vox_lane = Audio(gain: 0db)\n\
         #s 1bar {\n\
             s1.gain = [0db +12db]\n\
             s1 [C4]\n\
             s2.gain = -12db -> +12db over 1bar\n\
             s2 [C4]\n\
             vox \"tone.wav\" gain: +12db\n\
             vox_lane \"tone.wav\"\n\
         }\n\
         song {\n\
             #s\n\
             vox 2 \"tone.wav\" dur: 1bar gain: +12db\n\
             vox_lane.gain 1: 0db 2: +12db\n\
         }\n",
    )
    .expect("write valid_gains.tona");
    assert!(!compile_file_clean_graph(&valid_vs).nodes.is_empty());

    let bad_cases = [
        (
            "sec_clip_juxta_15db",
            "bpm: 120\nvox = Audio()\n#s 1bar { vox \"tone.wav\" gain: +15db }\nsong { #s }\n",
        ),
        (
            "sec_clip_juxta_neg",
            "bpm: 120\nvox = Audio()\n#s 1bar { vox \"tone.wav\" gain: -0.5 }\nsong { #s }\n",
        ),
        (
            "sec_clip_juxta_500hz",
            "bpm: 120\nvox = Audio()\n#s 1bar { vox \"tone.wav\" gain: 500hz }\nsong { #s }\n",
        ),
        (
            "song_clip_row_15db",
            "bpm: 120\nvox = Audio()\n#s 1bar { }\nsong {\n    #s\n    vox 1 \"tone.wav\" dur: 1bar gain: +15db\n}\n",
        ),
        (
            "song_clip_row_500hz",
            "bpm: 120\nvox = Audio()\n#s 1bar { }\nsong {\n    #s\n    vox 1 \"tone.wav\" dur: 1bar gain: 500hz\n}\n",
        ),
        (
            "song_lane_gain_15db",
            "bpm: 120\nvox = Audio()\n#s 1bar { vox \"tone.wav\" }\nsong {\n    #s\n    vox.gain 1: 0db 2: +15db\n}\n",
        ),
        (
            "song_lane_gain_500hz",
            "bpm: 120\nvox = Audio()\n#s 1bar { vox \"tone.wav\" }\nsong {\n    #s\n    vox.gain 1: 500hz\n}\n",
        ),
        (
            "step_seq_assign_15db",
            "bpm: 120\ns1 = Sample(\"tone.wav\")\n#s 1bar {\n    s1 [C4]\n    s1.gain = [0db +15db]\n}\nsong { #s }\n",
        ),
        (
            "sec_assign_ramp_15db",
            "bpm: 120\ns1 = Sample(\"tone.wav\")\n#s 1bar {\n    s1 [C4]\n    s1.gain = 0db -> +15db over 1bar\n}\nsong { #s }\n",
        ),
        (
            "sec_assign_ramp_500hz",
            "bpm: 120\ns1 = Sample(\"tone.wav\")\n#s 1bar {\n    s1 [C4]\n    s1.gain = 0db -> 500hz over 1bar\n}\nsong { #s }\n",
        ),
    ];

    for (label, src) in bad_cases {
        let p = ws.join(format!("{label}.tona"));
        std::fs::write(&p, src).expect("write invalid gain fixture");
        let res = compile_file(&p);
        assert!(
            res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
            "`{label}` must emit SEVERITY_ERROR, got diagnostics: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn r36_f05_non_audio_bus_and_polysynth_tracks_reject_audio_file_clips() {
    let tmp = tempfile::tempdir().expect("create r36_f05 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/tone.wav"),
        TONE_440HZ,
        WAV_STANDARD_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let ok_audio_vs = ws.join("ok_audio_tracks.tona");
    std::fs::write(
        &ok_audio_vs,
        "bpm: 120\n\
         vox = Audio()\n\
         smp = Sample(\"tone.wav\")\n\
         #s 1bar {\n\
             vox(\"tone.wav\", dur: 1bar)\n\
             smp \"tone.wav\" gain: 0db\n\
         }\n\
         song {\n\
             #s\n\
             vox 2 \"tone.wav\" dur: 1bar\n\
         }\n",
    )
    .expect("write ok_audio_tracks.tona");
    assert!(!compile_file_clean_graph(&ok_audio_vs).nodes.is_empty());

    let bad_cases = [
        (
            "bus_call_audio_file",
            "bpm: 120\nlead = Bus()\n#s 1bar { lead(\"tone.wav\") }\nsong { #s }\n",
        ),
        (
            "bus_juxta_audio_file",
            "bpm: 120\nlead = Bus()\n#s 1bar { lead \"tone.wav\" }\nsong { #s }\n",
        ),
        (
            "bus_song_row_audio_file",
            "bpm: 120\nlead = Bus()\n#s 1bar { }\nsong {\n    #s\n    lead 1 \"tone.wav\" dur: 1bar\n}\n",
        ),
        (
            "polysynth_call_audio_file",
            "bpm: 120\nlead = Saw()\n#s 1bar { lead(\"tone.wav\") }\nsong { #s }\n",
        ),
        (
            "polysynth_juxta_audio_file",
            "bpm: 120\nlead = Saw()\n#s 1bar { lead \"tone.wav\" }\nsong { #s }\n",
        ),
        (
            "polysynth_song_row_audio_file",
            "bpm: 120\nlead = Saw()\n#s 1bar { }\nsong {\n    #s\n    lead 1 \"tone.wav\" dur: 1bar\n}\n",
        ),
    ];

    for (label, src) in bad_cases {
        let p = ws.join(format!("{label}.tona"));
        std::fs::write(&p, src).expect("write non-audio clip fixture");
        let res = compile_file(&p);
        assert!(
            res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
            "`{label}` must reject audio-file clip invocation on non-Audio track with SEVERITY_ERROR, got: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn r36_f06_tona_fmt_fix_acronym_aware_pascal_to_snake_device_pipes() {
    let legacy_src = "tempo: 126\n\
        scale: #minor\n\
        let lead = Saw(cut: 1.5.khz, resonance: 0.4, rel: 200.ms) > LadderFilter(1200.hz, resonance: 0.5) |> PingPongDelay(250.ms, feedback: 0.35) > StereoImager(width: 1.2) |> DynamicEq(freq: 1.khz, q: 1.5) > TapeEffect(drive: 0.3) |> DeEsser(freq: 6.khz) > Reverb(0.25) > out\n\
        let pad = PolySynth(waveform: #pad) > EQ(low: +2.db) |> LPF(1.8.khz) > HPF(120.hz) > BPF(900.hz) > DJFilter(0.5)\n\
        section #main(1.bar) {\n\
            lead.play([<C4 E4 G4>@80% . <D4 F4 A4>@0.7 _])\n\
            pad [<C3 G3 C4>:1bar]\n\
            lead.cutoff ~> 2.4.khz in 1.bar\n\
        }\n\
        arrangement {\n\
            #main\n\
        }\n";

    let fixed = tona_fmt_fix(legacy_src);
    assert_eq!(
        tona_fmt_fix(&fixed),
        fixed,
        "tona_fmt_fix must be idempotent"
    );
    assert_eq!(
        format_script(&fixed),
        fixed,
        "format_script(&fixed) must equal fixed"
    );

    for required in [
        ".ladder_filter(",
        ".ping_pong(",
        ".stereo_imager(",
        ".dynamic_eq(",
        ".tape_effect(",
        ".de_esser(",
        ".reverb(",
        ".eq(",
        ".lpf(",
        ".hpf(",
        ".bpf(",
        ".dj_filter(",
    ] {
        assert!(
            fixed.contains(required),
            "`tona_fmt_fix` missing canonical `{required}` in:\n{fixed}"
        );
    }
    for forbidden in [
        ".e_q(",
        ".l_p_f(",
        ".h_p_f(",
        ".b_p_f(",
        ".d_j_filter(",
        "> out",
    ] {
        assert!(
            !fixed.contains(forbidden),
            "`tona_fmt_fix` emitted mangled `{forbidden}` in:\n{fixed}"
        );
    }

    let res = compile(&fixed);
    let bad_diags: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.code == Some(DiagnosticCode::RemovedSpelling))
        .map(|d| d.message.to_string())
        .collect();
    assert!(
        bad_diags.is_empty(),
        "`tona_fmt_fix` output failed clean compile: {bad_diags:?}\n--- FIXED ---\n{fixed}"
    );
    let stereo = render_stereo_finite(
        res.graph.expect("compiled graph from tona_fmt_fix output"),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    assert!(
        slice_rms(&stereo.0) > MIN_AUDIBLE_RMS,
        "Rendered PCM from `tona_fmt_fix` output was silent"
    );
}
