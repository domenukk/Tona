//! `ML.70c` Round-35 Gate R regression suite covering `R35-F01` .. `R35-F04`:
//! - `R35-F01`: `Evaluator::eval_builtin_multisample` evaluates `Sample(...)` kwargs via
//!   `eval_node_param_with_inline_modulation` (sorted deterministically by key), converting dB
//!   gain literals (`0db` -> `1.0x`, `-6db` -> `~0.5012x`, `+3db` -> `~1.4125x`, `+6db` ->
//!   `~1.9953x`, `+12db` -> `~3.9811x`) and wiring inline `Lfo(...)` modulation cables.
//! - `R35-F02`: Strict out-of-bounds parameter diagnostics reject `+15db` (`5.6234 > 4.0`) with
//!   `SEVERITY_ERROR` (`out of range`) on `Sample(..., gain: +15db)`, `Audio(gain: +15db)`, slice
//!   step locks, and section/song audio clip calls, while accepting `+12db` (`3.9811 <= 4.0`).
//! - `R35-F03`: `env`-bound lowercase track bindings named after synth archetypes (`lead`, `pad`,
//!   `bass`, `arp`) take precedence over `is_known_audio_module(callee)` in `validate_ctor_call`
//!   and accept audio-clip playback kwargs (`dur`, `from`, `offset`, `fade_in`, `fade_out`,
//!   `gain`, `warp`, `bpm`, `pitch`, `reverse`, `loop`) when bound to `Audio()` / `Sample()`.
//! - `R35-F04`: `tona_fmt_fix` rewrites `> Device(...)` inline pipes to `.device(...)` lowercase
//!   `snake_case` per `SPEC.md` §18 item 8 and Appendix B.

use std::path::Path;

use tonalang::{
    compile, compile_file, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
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
const INNER_EDGE_SKIP_FRAMES: usize = 1_500;
const FILTER_SETTLE_FRAMES: usize = 4_800;
const LFO_WINDOW_FRAMES: usize = 1_500;

const WAV_CHANNELS_STEREO: u16 = 2;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_BYTES_PER_BYTE: u16 = 8;
const WAV_RIFF_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_HEADER_TOTAL_BYTES: usize = 44;
const WAV_FMT_CHUNK_SIZE_PCM: u32 = 16;
const WAV_AUDIO_FORMAT_PCM: u16 = 1;
const WAV_SAMPLE_RATE_48K: u32 = 48_000;
const WAV_LOW_HEADROOM_AMPLITUDE_I16: f32 = 2_400.0;
const WAV_MULTITONE_PARTIAL_AMPLITUDE_I16: f32 = 2_000.0;

const TONE_LOW_120HZ: f32 = 120.0;
const TONE_440HZ: f32 = 440.0;
const TONE_MID_1KHZ: f32 = 1_000.0;
const TONE_HIGH_8KHZ: f32 = 8_000.0;

const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_POWER_FLOOR: f64 = 1.0e-18;
const BPF_SELECTIVITY_MIN_POWER_RATIO: f64 = 12.0;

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

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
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
        "Expected 0 errors and 0 warnings, got: {issues:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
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
    (power.max(0.0)) / (n * n)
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

fn write_three_tone_wav(path: &Path, total_frames: usize) {
    let mut frames = Vec::with_capacity(total_frames);
    let sr = WAV_SAMPLE_RATE_48K as f32;
    for idx in 0..total_frames {
        let t = (idx as f32) * core::f32::consts::TAU / sr;
        let sum =
            (t * TONE_LOW_120HZ).sin() + (t * TONE_MID_1KHZ).sin() + (t * TONE_HIGH_8KHZ).sin();
        let sample = (sum * WAV_MULTITONE_PARTIAL_AMPLITUDE_I16) as i16;
        frames.push((sample, sample));
    }
    write_pcm_stereo_wav(path, &frames);
}

fn measure_sampler_ctor_rms(ws: &Path, label: &str, gain_kwarg: &str) -> f32 {
    let kw = if gain_kwarg.is_empty() {
        String::new()
    } else {
        format!(", {gain_kwarg}")
    };
    let vs_path = ws.join(format!("{label}.tona"));
    let src = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         brk = Sample(\"headroom_tone.wav\", attack: 1ms, release: 5ms{kw}).slice(4)\n\
         #s 1bar {{ brk [0:4 1:4 2:4 3:4] }}\n\
         song {{ #s }}\n"
    );
    std::fs::write(&vs_path, src).expect("write sampler ctor probe script");
    let stereo = render_stereo_finite(
        compile_file_clean_graph(&vs_path),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    slice_rms(
        &stereo.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES],
    )
}

#[test]
fn r35_f01_sample_constructor_db_gain_unit_conversion_and_inline_lfo_modulation() {
    let tmp = tempfile::tempdir().expect("create r35_f01 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/headroom_tone.wav"),
        TONE_440HZ,
        WAV_LOW_HEADROOM_AMPLITUDE_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let base_rms = measure_sampler_ctor_rms(ws, "base", "");
    assert!(
        base_rms > MIN_AUDIBLE_RMS,
        "Baseline `Sample(...)` must be audible, got {base_rms}"
    );

    for (label, kwarg, min_ratio, max_ratio) in [
        ("ctor_0db", "gain: 0db", UNITY_RATIO_MIN, UNITY_RATIO_MAX),
        (
            "ctor_minus6db",
            "gain: -6db",
            MINUS_6DB_RATIO_MIN,
            MINUS_6DB_RATIO_MAX,
        ),
        (
            "ctor_plus3db",
            "gain: +3db",
            PLUS_3DB_RATIO_MIN,
            PLUS_3DB_RATIO_MAX,
        ),
        (
            "ctor_plus6db",
            "gain: +6db",
            PLUS_6DB_RATIO_MIN,
            PLUS_6DB_RATIO_MAX,
        ),
        (
            "ctor_plus12db",
            "gain: +12db",
            PLUS_12DB_RATIO_MIN,
            PLUS_12DB_RATIO_MAX,
        ),
    ] {
        let rms = measure_sampler_ctor_rms(ws, label, kwarg);
        let ratio = rms / base_rms;
        assert!(
            (min_ratio..=max_ratio).contains(&ratio),
            "`Sample(..., {kwarg})` rendered RMS ratio {ratio:.4} outside [{min_ratio:.2}, {max_ratio:.2}] (rms={rms:.5}, base={base_rms:.5})"
        );
    }

    let inline_lfo_vs = ws.join("inline_lfo.tona");
    std::fs::write(
        &inline_lfo_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         brk = Sample(\"headroom_tone.wav\", attack: 1ms, release: 5ms, gain: 2.2 + Lfo(4hz, shape: #sine) * 0.6).slice(4)\n\
         #s 1bar { brk [0:4 1:4 2:4 3:4] }\n\
         song { #s }\n",
    )
    .expect("write inline_lfo.tona");
    let graph = compile_file_clean_graph(&inline_lfo_vs);
    assert!(
        graph.connections.iter().any(|c| c.is_modulation),
        "Expected inline `Lfo(...)` modulation cable on `Sample(..., gain: 2.2 + Lfo(...) * 0.6)`"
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
        "Inline LFO modulation on `Sample(..., gain: ...)` failed: min_ratio={min_win:.4}, max_ratio={max_win:.4}"
    );
}

#[test]
fn r35_f02_strict_out_of_bounds_diagnostics_on_sample_and_audio_15db_gain() {
    let tmp = tempfile::tempdir().expect("create r35_f02 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/headroom_tone.wav"),
        TONE_440HZ,
        WAV_LOW_HEADROOM_AMPLITUDE_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let ok_12db_vs = ws.join("ok_12db.tona");
    std::fs::write(
        &ok_12db_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         brk = Sample(\"headroom_tone.wav\", gain: +12db).slice(4)\n\
         vox = Audio(gain: +12db)\n\
         #s 1bar {\n\
             brk [0(gain: +12db) 1 2 3]\n\
             vox(\"headroom_tone.wav\", dur: 1bar, gain: +12db)\n\
         }\n\
         song { #s }\n",
    )
    .expect("write ok_12db.tona");
    assert!(!compile_file_clean_graph(&ok_12db_vs).nodes.is_empty());

    let bad_cases = [
        (
            "Sample_ctor_15db",
            "bpm: 120\nbrk = Sample(\"headroom_tone.wav\", gain: +15db)\n#s 1bar { brk [C4] }\nsong { #s }\n",
        ),
        (
            "Audio_ctor_15db",
            "bpm: 120\nvox = Audio(gain: +15db)\n#s 1bar { vox \"headroom_tone.wav\" }\nsong { #s }\n",
        ),
        (
            "slice_lock_15db",
            "bpm: 120\nbrk = Sample(\"headroom_tone.wav\").slice(4)\n#s 1bar { brk [0 1(gain: +15db) 2 3] }\nsong { #s }\n",
        ),
        (
            "section_clip_15db",
            "bpm: 120\nvox = Audio()\n#s 1bar { vox(\"headroom_tone.wav\", dur: 1bar, gain: +15db) }\nsong { #s }\n",
        ),
    ];

    for (label, src) in bad_cases {
        let path = ws.join(format!("{label}.tona"));
        std::fs::write(&path, src).expect("write out-of-bounds fixture");
        let res = compile_file(&path);
        let has_range_err = res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_ERROR && d.message.to_ascii_lowercase().contains("out of range")
        });
        assert!(
            has_range_err,
            "`{label}` (+15db = 5.6234 > 4.0) must emit out-of-range SEVERITY_ERROR, got: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn r35_f03_env_bound_audio_and_sampler_tracks_named_after_synth_archetypes_compile_and_render() {
    let tmp = tempfile::tempdir().expect("create r35_f03 tempdir");
    let ws = tmp.path();
    write_three_tone_wav(
        &ws.join("audio/multitone.wav"),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let lead_audio_vs = ws.join("lead_audio_bpf.tona");
    std::fs::write(
        &lead_audio_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         lead = Audio().bpf(1khz, res: 0.6, type: #ladder)\n\
         pad = Audio().notch(1khz, res: 0.6, type: #svf)\n\
         bass = Audio()\n\
         #s 1bar {\n\
             lead.bpf#1.cutoff = 1khz\n\
             lead(\"multitone.wav\", dur: 1bar)\n\
             pad(\"multitone.wav\", from: 1beat, dur: 2beats, fade_in: 20ms, fade_out: 40ms, gain: -6db, warp: #beats, reverse: false)\n\
             bass(\"multitone.wav\", offset: 1beat, dur: 1beat, bpm: 120, loop: 1beat, gain: -12db)\n\
         }\n\
         song { #s }\n",
    )
    .expect("write lead_audio_bpf.tona");

    let only_lead_vs = ws.join("only_lead_bpf.tona");
    std::fs::write(
        &only_lead_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         lead = Audio().bpf(1khz, res: 0.6, type: #ladder)\n\
         #s 1bar {\n\
             lead.bpf#1.cutoff = 1khz\n\
             lead(\"multitone.wav\", dur: 1bar)\n\
         }\n\
         song { #s }\n",
    )
    .expect("write only_lead_bpf.tona");

    let full_graph = compile_file_clean_graph(&lead_audio_vs);
    assert!(!full_graph.nodes.is_empty());

    let stereo = render_stereo_finite(
        compile_file_clean_graph(&only_lead_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let seg = &stereo.0[FILTER_SETTLE_FRAMES..FRAMES_TWO_BEATS_120BPM_48K];
    let p_120 = goertzel_power(seg, SR_48K, TONE_LOW_120HZ).max(MIN_POWER_FLOOR);
    let p_1k = goertzel_power(seg, SR_48K, TONE_MID_1KHZ);
    let p_8k = goertzel_power(seg, SR_48K, TONE_HIGH_8KHZ).max(MIN_POWER_FLOOR);
    assert!(
        p_1k / p_120 >= BPF_SELECTIVITY_MIN_POWER_RATIO
            && p_1k / p_8k >= BPF_SELECTIVITY_MIN_POWER_RATIO,
        "`lead = Audio().bpf(...)` failed 1kHz selectivity: P1k/P120={:.2}, P1k/P8k={:.2}",
        p_1k / p_120,
        p_1k / p_8k
    );

    let bad_kwarg_path = ws.join("bad_lead_kwarg.tona");
    std::fs::write(
        &bad_kwarg_path,
        "bpm: 120\nlead = Audio()\n#s 1bar { lead(\"multitone.wav\", nonexistent_kwarg: 1) }\nsong { #s }\n",
    )
    .expect("write bad_lead_kwarg.tona");
    let bad_lead_clip = compile_file(&bad_kwarg_path);
    assert!(
        bad_lead_clip
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "Unrecognized kwarg on `lead = Audio()` clip call must still emit SEVERITY_ERROR"
    );
}

#[test]
fn r35_f04_tona_fmt_fix_rewrites_gt_device_pipes_to_lowercase_snake_case_methods() {
    let single_line =
        "let lead = Saw(cut: 1.5.khz, resonance: 0.4, rel: 200.ms) > Distortion(0.2)\n";
    let fixed_line = tona_fmt_fix(single_line);
    assert_eq!(
        fixed_line.trim(),
        "lead = Saw(cutoff: 1.5khz, res: 0.4, release: 200ms).distortion(0.2)"
    );
    assert_eq!(tona_fmt_fix(&fixed_line), fixed_line);
    assert_eq!(tona_fmt(&fixed_line), fixed_line);

    let legacy_song = "tempo: 126\n\
        scale: #minor\n\
        let lead = Saw(cut: 1.5.khz, resonance: 0.4, rel: 200.ms) > Distortion(0.2) > PingPongDelay(250ms, feedback: 0.35) > Chorus(0.25)\n\
        section #main(1.bar) {\n\
            lead.melody([[Eb3 0.76] - [G3, 0.85] !C4])\n\
        }\n\
        arrangement {\n\
            #main\n\
        }\n";
    let fixed_song = tona_fmt_fix(legacy_song);
    assert_eq!(tona_fmt_fix(&fixed_song), fixed_song);
    assert_eq!(format_script(&fixed_song), fixed_song);
    assert!(
        fixed_song.contains(".distortion(0.2)")
            && fixed_song.contains(".ping_pong(250ms, feedback: 0.35)")
            && fixed_song.contains(".chorus(0.25)"),
        "Expected snake_case device chain in `tona_fmt_fix` output:\n{fixed_song}"
    );
    assert!(!compile_clean_graph(&fixed_song).nodes.is_empty());
}
