//! `ML.70c` Round-33 Gate R regression suite covering `R33-F01` .. `R33-F06`:
//! - `R33-F01`: Sampler slice `.rev(...)` step parameter locks (`1.rev(pitch: choose(...))`) and
//!   `SamplerNode` `pan` port/baseline (`0.0` default, genuine L/R stereo panning, restored on
//!   subsequent unlocked slices with zero `NoBaseline` warnings).
//! - `R33-F02`: Staged filter addressing (`lead.lpf#2.type`, `lead.lpf#1.cutoff`) resolves inline
//!   `ZdfFilter` and `LadderFilter` stages created by `.lpf(..., type: #svf | #ladder)`.
//! - `R33-F03`: Variable-bound step-sequenced parameter automation diagnostics validate target
//!   paths (`lpf#99`), `#tag` enums (`#bogus_wave`, `#not_a_filter`), physical units (`50ms` on
//!   `cutoff`), and numeric ranges (`999khz` on `cutoff`), including `(bad_w * 2)`.
//! - `R33-F04`: `Audio()` clip `from:` slip property in `song {}` and multi-file workspaces seeks
//!   into the loaded sample buffer (`sample_start`) and switches per-event sample paths cleanly.
//! - `R33-F05`: `Audio(gain: 0db)` evaluates to `1.0` unity gain (not `0.0` silence), and `song {}`
//!   clip `gain: -6db` scales linearly once (`~0.5012x`, not cubed `0.1259x`).
//! - `R33-F06`: `compile_file` resolves workspace- and ancestor-relative `use "..."` imports even
//!   when process `cwd` is outside the workspace/repository root.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

use audio_engine::{DataValue, GraphNode, modules::sampler::SamplerNode};
use tonalang::{
    compile, compile_file,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

static CWD_LOCK: Mutex<()> = Mutex::new(());

const REPO_ROOT: &str = env!("CARGO_MANIFEST_DIR");
const SR_48K: f32 = 48_000.0;
const FRAMES_SIXTEENTH_INNER_WINDOW_48K: usize = 4_800;
const FRAMES_HALF_BEAT_120BPM_48K: usize = 12_000;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;

const WAV_CHANNELS_STEREO: u16 = 2;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_BYTES_PER_BYTE: u16 = 8;
const WAV_RIFF_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_HEADER_TOTAL_BYTES: usize = 44;
const WAV_FMT_CHUNK_SIZE_PCM: u32 = 16;
const WAV_AUDIO_FORMAT_PCM: u16 = 1;
const WAV_PEAK_AMPLITUDE_I16: f32 = 14_000.0;
const WAV_SAMPLE_RATE_48K: u32 = 48_000;

const MIN_AUDIBLE_RMS: f32 = 1.0e-3;
const PARAM_TOL_F32: f32 = 1.0e-5;
const QUANTIZE_MILLI_SCALE: f64 = 1_000.0;
const MIN_NOISE_FLOOR_POWER: f64 = 1.0e-15;
const TONE_DOMINANCE_MIN_RATIO: f64 = 20.0;

const TONE_330HZ: f32 = 330.0;
const TONE_440HZ: f32 = 440.0;
const TONE_880HZ: f32 = 880.0;
const TONE_990HZ: f32 = 990.0;
const TONE_1760HZ: f32 = 1_760.0;

const EXPECTED_FOUR_STEPS: usize = 4;
const MIN_EXPECTED_REV_HITS: usize = 4;
const MIN_DISTINCT_STOCHASTIC_OUTCOMES: usize = 2;
const DEFAULT_SAMPLER_VOICES: usize = 8;

const PAN_HARD_LEFT_RATIO_MIN: f32 = 1.8;
const PAN_CENTER_REL_TOL: f32 = 0.12;
const UNITY_GAIN_RATIO_MIN: f32 = 0.94;
const UNITY_GAIN_RATIO_MAX: f32 = 1.06;
const MINUS_6DB_GAIN_RATIO_MIN: f32 = 0.46;
const MINUS_6DB_GAIN_RATIO_MAX: f32 = 0.54;

struct CwdRestoreGuard {
    previous: PathBuf,
}

impl Drop for CwdRestoreGuard {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.previous).expect("restore working directory");
    }
}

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
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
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
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    slice_rms(&stereo.0).max(slice_rms(&stereo.1))
}

#[must_use]
fn dft_bin_power(samples: &[f32], freq_hz: f32, sample_rate: f32) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate);
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &s) in samples.iter().enumerate() {
        let ang = omega * (idx as f64);
        re += f64::from(s) * ang.cos();
        im -= f64::from(s) * ang.sin();
    }
    let n = samples.len() as f64;
    (re * re + im * im) / (n * n)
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

fn write_two_tone_wav(path: &Path, freq_a_hz: f32, freq_b_hz: f32, half_frames: usize) {
    let mut frames = Vec::with_capacity(half_frames * 2);
    for idx in 0..half_frames {
        let phase =
            (idx as f32) * freq_a_hz * core::f32::consts::TAU / (WAV_SAMPLE_RATE_48K as f32);
        let s = (phase.sin() * WAV_PEAK_AMPLITUDE_I16) as i16;
        frames.push((s, s));
    }
    for idx in 0..half_frames {
        let phase =
            (idx as f32) * freq_b_hz * core::f32::consts::TAU / (WAV_SAMPLE_RATE_48K as f32);
        let s = (phase.sin() * WAV_PEAK_AMPLITUDE_I16) as i16;
        frames.push((s, s));
    }
    write_pcm_stereo_wav(path, &frames);
}

#[test]
fn r33_f01_sampler_slice_reverse_step_locks_and_stereo_pan_baseline() {
    let sampler = SamplerNode::new(DEFAULT_SAMPLER_VOICES);
    match sampler.get_parameter("pan") {
        Some(DataValue::Control(pan_default)) => {
            assert!(
                pan_default.abs() <= PARAM_TOL_F32,
                "Expected SamplerNode `pan` default 0.0, got {pan_default}"
            );
        }
        other => {
            panic!("Expected SamplerNode::get_parameter(\"pan\") == Control(0.0), got {other:?}")
        }
    }

    let tmp = tempfile::tempdir().expect("create r33_f01 tempdir");
    let ws = tmp.path();
    write_two_tone_wav(
        &ws.join("audio/chop_loop.wav"),
        TONE_330HZ,
        TONE_990HZ,
        FRAMES_TWO_BEATS_120BPM_48K,
    );

    let vs_src = "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\n\
        brk = Sample(\"chop_loop.wav\", release: 5ms).slice(4)\n\
        #s 8bars {\n\
            brk [0(pan: -0.85, gain: choose([-6db, 0db], [0.5, 0.5])) 1.rev(pitch: choose([-3semitones, +3semitones], [0.5, 0.5])) 2 3]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let main_vs = ws.join("main.tona");
    std::fs::write(&main_vs, vs_src).expect("write r33_f01 main.tona");
    let graph = compile_file_clean_graph(&main_vs);

    let mut gains = BTreeSet::new();
    let mut pitches = BTreeSet::new();
    let mut rev_count = 0_usize;
    for ev in graph
        .events
        .iter()
        .filter(|e| e.target_id == "brk" && e.event_type == "note_on")
    {
        if let Some(g) = ev.params.get("gain").and_then(serde_json::Value::as_f64) {
            gains.insert((g * QUANTIZE_MILLI_SCALE).round() as i64);
        }
        if let Some(pt) = ev.params.get("pitch").and_then(serde_json::Value::as_f64) {
            pitches.insert((pt * QUANTIZE_MILLI_SCALE).round() as i64);
        }
        if ev
            .params
            .get("reverse")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            rev_count += 1;
        }
    }
    assert!(
        gains.len() >= MIN_DISTINCT_STOCHASTIC_OUTCOMES
            && pitches.len() >= MIN_DISTINCT_STOCHASTIC_OUTCOMES
            && rev_count >= MIN_EXPECTED_REV_HITS,
        "Expected `.rev(pitch: choose(...))` to preserve reverse & stochastic pitch rolls: gains={gains:?}, pitches={pitches:?}, rev_count={rev_count}"
    );

    let stereo = render_stereo_finite(graph, FRAMES_FOUR_BEATS_120BPM_48K);
    let step0_l = slice_rms(&stereo.0[..FRAMES_SIXTEENTH_INNER_WINDOW_48K]);
    let step0_r = slice_rms(&stereo.1[..FRAMES_SIXTEENTH_INNER_WINDOW_48K]);
    assert!(
        step0_l > MIN_AUDIBLE_RMS && step0_l > step0_r * PAN_HARD_LEFT_RATIO_MIN,
        "Slice 0 `pan: -0.85` did not pan left: step0_l={step0_l:.4}, step0_r={step0_r:.4}"
    );

    let step2_start = FRAMES_HALF_BEAT_120BPM_48K;
    let step2_end = step2_start + FRAMES_SIXTEENTH_INNER_WINDOW_48K;
    let step2_l = slice_rms(&stereo.0[step2_start..step2_end]);
    let step2_r = slice_rms(&stereo.1[step2_start..step2_end]);
    assert!(
        step2_l > MIN_AUDIBLE_RMS && (step2_l - step2_r).abs() <= step2_l * PAN_CENTER_REL_TOL,
        "Unlocked slice 2 did not restore `pan` baseline 0.0: step2_l={step2_l:.4}, step2_r={step2_r:.4}"
    );
}

#[test]
fn r33_f02_staged_filter_addressing_resolves_typed_zdf_and_ladder_stages() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        t_pat = [#svf #ladder #diode #sallen_key]\n\
        c_pat = [500hz 900hz 1.4khz 2.2khz]\n\
        lead = Saw(cutoff: 2khz).lpf(1.6khz, type: #svf).lpf(900hz, type: #ladder)\n\
        #s 1bar {\n\
            lead.lpf#1.cutoff c_pat\n\
            lead.lpf#2.type t_pat\n\
            lead [C4 E4 G4 B4]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);

    let lpf2_type_events: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|e| {
            e.event_type == "automate"
                && e.target_id.starts_with("lead_")
                && matches!(
                    e.params
                        .get("parameter")
                        .and_then(serde_json::Value::as_str),
                    Some("filter_type" | "type")
                )
        })
        .collect();
    let lpf2_targets: BTreeSet<&str> = lpf2_type_events
        .iter()
        .map(|e| e.target_id.as_str())
        .collect();
    let lpf2_vals: BTreeSet<i64> = lpf2_type_events
        .iter()
        .filter_map(|e| e.params.get("from").and_then(serde_json::Value::as_f64))
        .map(|v| (v * QUANTIZE_MILLI_SCALE).round() as i64)
        .collect();
    assert!(
        lpf2_type_events.len() == EXPECTED_FOUR_STEPS
            && lpf2_targets.len() == 1
            && lpf2_vals.len() == EXPECTED_FOUR_STEPS,
        "Expected 4 distinct `filter_type` automation steps on 2nd `.lpf(...)` stage, got count={}, targets={lpf2_targets:?}, vals={lpf2_vals:?}",
        lpf2_type_events.len()
    );

    let lpf1_cut_events: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|e| {
            e.event_type == "automate"
                && e.target_id.starts_with("lead_")
                && e.params
                    .get("parameter")
                    .and_then(serde_json::Value::as_str)
                    == Some("cutoff")
        })
        .collect();
    let lpf1_targets: BTreeSet<&str> = lpf1_cut_events
        .iter()
        .map(|e| e.target_id.as_str())
        .collect();
    assert!(
        lpf1_cut_events.len() == EXPECTED_FOUR_STEPS
            && lpf1_targets.len() == 1
            && lpf1_targets != lpf2_targets,
        "Expected `lead.lpf#1.cutoff` and `lead.lpf#2.type` to target distinct 1st and 2nd filter stages: lpf1={lpf1_targets:?}, lpf2={lpf2_targets:?}"
    );

    let stereo = render_stereo_finite(graph, FRAMES_TWO_BEATS_120BPM_48K);
    assert!(stereo_rms(&stereo) > MIN_AUDIBLE_RMS);
}

#[test]
fn r33_f03_variable_bound_step_sequence_diagnostics_catch_bad_tags_units_ranges_and_paths() {
    let invalid_cases = [
        (
            "bad_w = [#saw #bogus_wave]; lead.waveform bad_w",
            "bpm: 120\nlead = Saw()\nbad_w = [#saw #bogus_wave]\n#s 1bar {\n    lead.waveform bad_w\n}\nsong {\n    #s\n}\n",
        ),
        (
            "bad_t = [#svf #not_a_filter]; lead.lpf#2.type bad_t",
            "bpm: 120\nlead = Saw().lpf(1.4khz).lpf(900hz)\nbad_t = [#svf #not_a_filter]\n#s 1bar {\n    lead.lpf#2.type bad_t\n}\nsong {\n    #s\n}\n",
        ),
        (
            "bad_u = [400hz 50ms]; lead.cutoff bad_u",
            "bpm: 120\nlead = Saw()\nbad_u = [400hz 50ms]\n#s 1bar {\n    lead.cutoff bad_u\n}\nsong {\n    #s\n}\n",
        ),
        (
            "bad_r = [400hz 999khz]; lead.cutoff bad_r",
            "bpm: 120\nlead = Saw()\nbad_r = [400hz 999khz]\n#s 1bar {\n    lead.cutoff bad_r\n}\nsong {\n    #s\n}\n",
        ),
        (
            "bad_mul = [#saw #bogus_wave]; lead.waveform (bad_mul * 2)",
            "bpm: 120\nlead = Saw()\nbad_mul = [#saw #bogus_wave]\n#s 1bar {\n    lead.waveform (bad_mul * 2)\n}\nsong {\n    #s\n}\n",
        ),
        (
            "t_ok = [#svf #ladder]; lead.lpf#99.type t_ok",
            "bpm: 120\nlead = Saw().lpf(1.2khz)\nt_ok = [#svf #ladder]\n#s 1bar {\n    lead.lpf#99.type t_ok\n}\nsong {\n    #s\n}\n",
        ),
    ];

    for (label, bad_src) in invalid_cases {
        assert!(
            has_error_diagnostic(bad_src),
            "Expected SEVERITY_ERROR diagnostic for `{label}`, but it compiled cleanly"
        );
    }
}

#[test]
fn r33_f04_audio_clip_from_slip_property_offsets_playback_in_song_and_multifile() {
    let tmp = tempfile::tempdir().expect("create r33_f04 tempdir");
    let ws = tmp.path();
    write_two_tone_wav(
        &ws.join("audio/two_tone.wav"),
        TONE_440HZ,
        TONE_1760HZ,
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    write_two_tone_wav(
        &ws.join("audio/second_take.wav"),
        TONE_880HZ,
        TONE_330HZ,
        FRAMES_TWO_BEATS_120BPM_48K,
    );

    let slip_file = ws.join("slip_and_switch.tona");
    std::fs::write(
        &slip_file,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio()\n\
         #s 1bar { }\n\
         song {\n\
             #s x2\n\
             vox  1  \"two_tone.wav\"     from: 2beats  dur: 2beats\n\
             vox  2  \"second_take.wav\"  dur: 2beats\n\
         }\n",
    )
    .expect("write slip_and_switch.tona");

    let graph = compile_file_clean_graph(&slip_file);
    let stereo = render_stereo_finite(graph, FRAMES_FOUR_BEATS_120BPM_48K * 2);

    let bar1_slice = &stereo.0[..FRAMES_ONE_BEAT_120BPM_48K];
    let p1760 = dft_bin_power(bar1_slice, TONE_1760HZ, SR_48K);
    let p440 = dft_bin_power(bar1_slice, TONE_440HZ, SR_48K).max(MIN_NOISE_FLOOR_POWER);
    assert!(
        p1760 / p440 >= TONE_DOMINANCE_MIN_RATIO,
        "Expected `from: 2beats` in bar 1 to slip into 1760 Hz second half, got p1760/p440={:.4}",
        p1760 / p440
    );

    let bar2_start = FRAMES_FOUR_BEATS_120BPM_48K;
    let bar2_slice = &stereo.0[bar2_start..bar2_start + FRAMES_ONE_BEAT_120BPM_48K];
    let p880 = dft_bin_power(bar2_slice, TONE_880HZ, SR_48K);
    let p330 = dft_bin_power(bar2_slice, TONE_330HZ, SR_48K).max(MIN_NOISE_FLOOR_POWER);
    assert!(
        p880 / p330 >= TONE_DOMINANCE_MIN_RATIO,
        "Expected bar 2 unslipped `second_take.wav` to switch sample & reset `sample_start` to 0.0 (880 Hz), got p880/p330={:.4}",
        p880 / p330
    );
}

#[test]
fn r33_f05_audio_track_zero_db_unity_and_song_clip_minus_six_db_exact_linear_scaling() {
    let tmp = tempfile::tempdir().expect("create r33_f05 tempdir");
    let ws = tmp.path();
    write_two_tone_wav(
        &ws.join("audio/two_tone.wav"),
        TONE_440HZ,
        TONE_1760HZ,
        FRAMES_TWO_BEATS_120BPM_48K,
    );

    let base_file = ws.join("base.tona");
    std::fs::write(
        &base_file,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio()\n\
         #verse 2beats {\n\
             vox \"two_tone.wav\"\n\
         }\n\
         song {\n\
             #verse\n\
         }\n",
    )
    .expect("write base.tona");
    let base_stereo = render_stereo_finite(
        compile_file_clean_graph(&base_file),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    let base_rms = stereo_rms(&base_stereo);
    assert!(
        base_rms > MIN_AUDIBLE_RMS,
        "Baseline Audio() must be audible"
    );

    let zero_db_file = ws.join("zero_db.tona");
    std::fs::write(
        &zero_db_file,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio(gain: 0db)\n\
         #verse 2beats {\n\
             vox \"two_tone.wav\"\n\
         }\n\
         song {\n\
             #verse\n\
         }\n",
    )
    .expect("write zero_db.tona");
    let zero_db_stereo = render_stereo_finite(
        compile_file_clean_graph(&zero_db_file),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    let zero_db_ratio = stereo_rms(&zero_db_stereo) / base_rms;
    assert!(
        (UNITY_GAIN_RATIO_MIN..=UNITY_GAIN_RATIO_MAX).contains(&zero_db_ratio),
        "Expected `Audio(gain: 0db)` unity gain (~1.0x), got ratio={zero_db_ratio:.4}"
    );

    let m6db_file = ws.join("minus_6db.tona");
    std::fs::write(
        &m6db_file,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio().hpf(80hz)\n\
         #intro 2beats { }\n\
         song {\n\
             #intro\n\
             vox  1  \"two_tone.wav\"  from: 2beats  dur: 2beats  gain: -6db\n\
         }\n",
    )
    .expect("write minus_6db.tona");
    let m6db_stereo = render_stereo_finite(
        compile_file_clean_graph(&m6db_file),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    let m6db_ratio = stereo_rms(&m6db_stereo) / base_rms;
    assert!(
        (MINUS_6DB_GAIN_RATIO_MIN..=MINUS_6DB_GAIN_RATIO_MAX).contains(&m6db_ratio),
        "Expected `song {{ vox ... gain: -6db }}` exact ~0.5012x linear scaling, got ratio={m6db_ratio:.4}"
    );
}

#[test]
fn r33_f06_compile_file_resolves_workspace_relative_imports_independently_of_cwd() {
    let lock_guard = CWD_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create r33_f06 tempdir");
    let ws = tmp.path().join("project_ws");
    std::fs::create_dir_all(ws.join("tracks")).expect("mkdir project_ws/tracks");
    std::fs::write(
        ws.join("tracks/shared_fx.tona"),
        "preset warm_room = .reverb(mix: 0.2, room: 0.5)\n",
    )
    .expect("write shared_fx.tona");
    let lane_file = ws.join("tracks/lead.tona");
    std::fs::write(
        &lane_file,
        "bpm: 120\n\
         use \"tracks/shared_fx.tona\"\n\
         lead = Saw(cutoff: 1.5khz).warm_room()\n\
         #s 1bar {\n\
             lead [C4 E4 G4 B4]\n\
         }\n\
         song {\n\
             #s\n\
         }\n",
    )
    .expect("write lead.tona");

    let repo_root = Path::new(REPO_ROOT)
        .parent()
        .and_then(Path::parent)
        .expect("resolve workspace root from CARGO_MANIFEST_DIR");
    let director_example = repo_root.join("examples/visuals/13_modular_director_showcase.tona");

    let cwd_outside = tmp.path().join("outside_cwd");
    std::fs::create_dir_all(&cwd_outside).expect("mkdir outside_cwd");
    let prev_cwd = std::env::current_dir().expect("read current_dir");
    let restore = CwdRestoreGuard { previous: prev_cwd };
    std::env::set_current_dir(&cwd_outside).expect("chdir to outside_cwd");

    let ex_graph = compile_file_clean_graph(&director_example);
    assert!(!ex_graph.nodes.is_empty());

    let lane_graph = compile_file_clean_graph(&lane_file);
    assert!(
        lane_graph
            .nodes
            .iter()
            .any(|(id, _)| id.starts_with("lead"))
    );

    drop(restore);
    drop(lock_guard);
}
