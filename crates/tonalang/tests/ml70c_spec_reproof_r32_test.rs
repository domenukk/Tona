//! `ML.70c` Round-32 Gate R regression suite covering `R32-F01` .. `R32-F06`:
//! - `R32-F01`: Outer chord-cluster stochastic step locks (`<C4 E4 G4>(gain: choose(...))` and
//!   `.follow(harmony, [<1 3 5>(cutoff: choose(...))])`) materialize once per chord trigger so
//!   simultaneous chord voices share coherent node/voice parameters while inner per-voice locks
//!   still roll independently.
//! - `R32-F02`: Multi-parameter lowercase note-letter lambdas (`(a, b) => a + b`), Roman-numeral
//!   `fn` parameters (`fn helper(i, c) { return c[i] }`), and `snake_case` `i_1`/`v_1` bindings
//!   compile cleanly without breaking `fu3` musical binding rejections (`fn i()`, `i = 1`).
//! - `R32-F03`: `Audio()` track clips in both `song { vox 1 "vox_take.wav" }` and
//!   `#verse { vinyl "vinyl_loop.wav" }` resolve `<project_dir>/audio/` via
//!   `resolve_relative_sample_path` and render actual audio rather than synthetic fallback tones.
//! - `R32-F04`: Symbolic `#tag` step-sequenced automation (`lead.waveform [#saw #pulse #triangle #sine]`)
//!   resolves canonical module enum indices instead of collapsing to `0.0`.
//! - `R32-F05`: Step-sequencing declared device & modulator parameters (`lead.lpf.type [...]`,
//!   `lead.distortion.mode [...]`, `wob.shape [...]`, `kick.punch [...]`) emits `automate` events
//!   without `unknown method` errors or bogus FX nodes while preserving `drums.kick [X _ X _]`.
//! - `R32-F06`: Variable-bound dB step sequences (`g_pat = [-6db 0db -3db 0db]; pad.gain g_pat`)
//!   preserve `db` unit semantics and convert `0db -> 1.0` unity gain without breaking standalone
//!   dB arithmetic (`assert_eq(-6db, -6.0)`).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use tonalang::{
    compile, compile_file,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_100MS_48K: usize = 4_800;
const FRAMES_HALF_BAR_120BPM_48K: usize = 48_000;
const WAV_TEST_SAMPLES_48K: usize = 48_000;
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
const PARAM_TOL_F64: f64 = 1.0e-3;
const GAIN_TOL_F64: f64 = 1.5e-2;
const BEAT_GROUP_QUANT_SCALE: f64 = 10_000.0;
const QUANTIZE_MILLI_SCALE: f64 = 1_000.0;
const EXPECTED_CHORD_TRIAD_VOICES: usize = 3;
const EXPECTED_FOUR_STEPS: usize = 4;
const MIN_EXPECTED_DISTINCT_ENUMS: usize = 3;
const EXPECTED_FOUR_DISTINCT_ENUMS: usize = 4;

const LINEAR_GAIN_0DB: f64 = 1.0;
const LINEAR_GAIN_MINUS_3DB: f64 = 0.707_945_8;
const LINEAR_GAIN_MINUS_6DB: f64 = 0.501_187_2;
const LINEAR_VAL_0_5: f64 = 0.5;
const LINEAR_VAL_0_7: f64 = 0.7;
const CUTOFF_500HZ: f64 = 500.0;
const CUTOFF_2000HZ: f64 = 2_000.0;

const TEST_TONE_1000HZ: f32 = 1_000.0;
const FALLBACK_KICK_62HZ: f32 = 62.0;
const MIN_NOISE_FLOOR_POWER: f64 = 1.0e-15;
const TONE_DOMINANCE_MIN_RATIO: f64 = 20.0;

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
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    let rms_ch = |samples: &[f32]| -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum_sq / (samples.len() as f64)).sqrt() as f32
    };
    rms_ch(&stereo.0).max(rms_ch(&stereo.1))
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

fn assert_finite_audible_render(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|s| s.is_finite()),
        "Rendered audio contained non-finite samples"
    );
    assert!(
        stereo_rms(&stereo) > MIN_AUDIBLE_RMS,
        "Expected audible render above {MIN_AUDIBLE_RMS}, got RMS={}",
        stereo_rms(&stereo)
    );
    stereo
}

fn write_sine_test_wav(path: &Path, freq_hz: f32, num_samples: usize) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create wav parent directory");
    }
    let block_align: u16 = WAV_CHANNELS_STEREO * (WAV_BITS_PER_SAMPLE_16 / WAV_BYTES_PER_BYTE);
    let byte_rate: u32 = WAV_SAMPLE_RATE_48K * u32::from(block_align);
    let data_bytes: u32 = (num_samples * usize::from(block_align)) as u32;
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

    for idx in 0..num_samples {
        let phase = (idx as f32) * freq_hz * core::f32::consts::TAU / (WAV_SAMPLE_RATE_48K as f32);
        let sample = (phase.sin() * WAV_PEAK_AMPLITUDE_I16) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write sine wav fixture");
}

#[must_use]
fn group_note_events_by_beat<'a>(
    graph: &'a CompiledGraph,
    target_id: &str,
) -> BTreeMap<i64, Vec<&'a ScheduledEvent>> {
    let mut by_beat: BTreeMap<i64, Vec<&'a ScheduledEvent>> = BTreeMap::new();
    for ev in graph
        .events
        .iter()
        .filter(|e| e.target_id == target_id && e.event_type == "note_on")
    {
        let beat_key = (ev.time_in_beats * BEAT_GROUP_QUANT_SCALE).round() as i64;
        by_beat.entry(beat_key).or_default().push(ev);
    }
    by_beat
}

fn assert_coherent_triad_param_rolls(
    by_beat: &BTreeMap<i64, Vec<&ScheduledEvent>>,
    target: &str,
    param_key: &str,
    opt_a: f64,
    opt_b: f64,
    tol: f64,
) {
    let mut hits_a = 0_usize;
    let mut hits_b = 0_usize;
    for (beat_key, evs) in by_beat {
        if evs.len() != EXPECTED_CHORD_TRIAD_VOICES {
            continue;
        }
        let vals: Vec<f64> = evs
            .iter()
            .filter_map(|e| e.params.get(param_key).and_then(serde_json::Value::as_f64))
            .collect();
        assert_eq!(
            vals.len(),
            EXPECTED_CHORD_TRIAD_VOICES,
            "{target} at beat_q={beat_key} missing `{param_key}` on chord voices"
        );
        let first = vals[0];
        assert!(
            vals.iter().all(|&v| (v - first).abs() <= PARAM_TOL_F64),
            "{target} at beat_q={beat_key} split outer `{param_key}` across voices: {vals:?}"
        );
        if (first - opt_a).abs() <= tol {
            hits_a += 1;
        } else if (first - opt_b).abs() <= tol {
            hits_b += 1;
        } else {
            panic!("{target} unexpected `{param_key}`={first} (expected {opt_a} or {opt_b})");
        }
    }
    assert!(
        hits_a > 0 && hits_b > 0,
        "{target} outer `{param_key}` choose failed to roll both options: a={hits_a}, b={hits_b}"
    );
}

#[test]
fn r32_f01_chord_cluster_and_follow_harmony_outer_locks_roll_coherently_per_chord() {
    let src = "bpm: 120\nseed: 41\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\
        harmony [i:1bar  bVI:1bar] * 8\n\
        deg_pat = [1 _ <1 3 5>(cutoff: choose([500hz, 2khz], [0.5, 0.5])) _]\n\
        lead_arr    = Saw(cutoff: 1.8khz)\n\
        lead_walk   = Saw(cutoff: 1.8khz)\n\
        follow_inl  = Saw(cutoff: 1.1khz)\n\
        follow_var  = Saw(cutoff: 1.1khz)\n\
        mpe_inner   = Saw(cutoff: 1.2khz)\n\
        #s 16bars {\n\
            lead_arr   [C4 _ <C4 E4 G4>(gain: choose([0db, -3db], [0.5, 0.5])) _]\n\
            lead_walk  [C4 +2 <C4 E4 G4>(gain: choose([0db, -3db], [0.5, 0.5])) -1]\n\
            follow_inl.follow(harmony, [1 _ <1 3 5>(cutoff: choose([500hz, 2khz], [0.5, 0.5])) _])\n\
            follow_var.follow(harmony, deg_pat)\n\
            mpe_inner.follow(harmony, [<1(gain: choose([0db, -6db], [0.5, 0.5])) 3(gain: choose([0db, -6db], [0.5, 0.5])) 5(gain: choose([0db, -6db], [0.5, 0.5]))>(cutoff: choose([500hz, 2khz], [0.5, 0.5])) _ _ _])\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);

    for target in ["lead_arr", "lead_walk"] {
        let by_beat = group_note_events_by_beat(&graph, target);
        assert_coherent_triad_param_rolls(
            &by_beat,
            target,
            "gain",
            LINEAR_GAIN_0DB,
            LINEAR_GAIN_MINUS_3DB,
            GAIN_TOL_F64,
        );
    }
    for target in ["follow_inl", "follow_var", "mpe_inner"] {
        let by_beat = group_note_events_by_beat(&graph, target);
        assert_coherent_triad_param_rolls(
            &by_beat,
            target,
            "cutoff",
            CUTOFF_500HZ,
            CUTOFF_2000HZ,
            PARAM_TOL_F64,
        );
    }

    let mpe_beats = group_note_events_by_beat(&graph, "mpe_inner");
    let has_independent_inner_voice_gains = mpe_beats.values().any(|evs| {
        let gains: Vec<f64> = evs
            .iter()
            .filter_map(|e| e.params.get("gain").and_then(serde_json::Value::as_f64))
            .collect();
        gains.len() == EXPECTED_CHORD_TRIAD_VOICES
            && gains.iter().any(|&g| (g - gains[0]).abs() > GAIN_TOL_F64)
    });
    assert!(
        has_independent_inner_voice_gains,
        "Per-voice inner MPE locks `<1(gain: choose(...)) 3(gain: choose(...)) 5(...)>` must still roll independently per voice"
    );

    assert_finite_audible_render(graph, FRAMES_HALF_BAR_120BPM_48K);
}

#[test]
fn r32_f02_note_letter_multi_param_lambdas_roman_fn_params_and_suffixed_identifiers() {
    let src = "bpm: 120\n\
        add2 = (a, b) => a + b\n\
        sum7 = (a, b, c, d, e, f, g) => a + b + c + d + e + f + g\n\
        sum9 = (a, b, c, d, e, f, g, i, v) => a + b + c + d + e + f + g + i + v\n\
        fn helper(i, c) {\n\
            return c[i]\n\
        }\n\
        fn slice_win(riff, i, v) {\n\
            return (riff[i..(i + v)])[2]\n\
        }\n\
        i_1 = 2\n\
        v_1 = 40\n\
        ii_2 = 10\n\
        assert_eq(add2(19, 23), 42)\n\
        assert_eq(sum7(1, 2, 3, 4, 5, 6, 7), 28)\n\
        assert_eq(sum9(1, 2, 3, 4, 5, 6, 7, 8, 9), 45)\n\
        assert_eq(helper(2, [11, 22, 33, 44]), 33)\n\
        assert_eq(slice_win([5, 15, 25, 35, 45, 55], 1, 4), 35)\n\
        assert_eq(i_1 + v_1 + ii_2, 52)\n\
        mel = [C2, E3, G3, B2, D4].filter(a => a >= C3).map_velocity((i, v) => v * 0.9)\n\
        lead = Saw()\n\
        #s 1bar {\n\
            lead mel\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);
    assert!(graph.nodes.contains_key("lead"));

    assert!(
        has_error_diagnostic("fn i() {\n    return 1\n}\n"),
        "Roman-numeral function name `fn i()` must remain rejected per FU3"
    );
    assert!(
        has_error_diagnostic("i = 1\n"),
        "Bare Roman-numeral top-level binding `i = 1` must remain rejected per FU3"
    );
}

#[test]
fn r32_f03_audio_track_song_and_section_clips_resolve_project_audio_directory() {
    let tmp = tempfile::tempdir().expect("create temporary workspace directory");
    let ws_dir = tmp.path().join("audio_clip_ws");
    write_sine_test_wav(
        &ws_dir.join("audio/vox_take.wav"),
        TEST_TONE_1000HZ,
        WAV_TEST_SAMPLES_48K,
    );
    write_sine_test_wav(
        &ws_dir.join("audio/vinyl_loop.wav"),
        TEST_TONE_1000HZ,
        WAV_TEST_SAMPLES_48K,
    );

    let song_clip_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        vox = Audio()\n\
        #intro 1bar { }\n\
        song {\n\
            #intro\n\
            vox  1  \"vox_take.wav\"  dur: 1bar\n\
        }\n";
    let song_file = ws_dir.join("main.tona");
    std::fs::write(&song_file, song_clip_src).expect("write song_clip main.tona");
    let graph_song = compile_file_clean_graph(&song_file);
    let vox_sample = graph_song
        .nodes
        .get("vox")
        .and_then(|n| n.params.get("sample"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    assert!(
        Path::new(vox_sample).is_file(),
        "Expected resolved `<ws>/audio/vox_take.wav` file path on `vox`, got `{vox_sample}`"
    );
    let stereo_song = assert_finite_audible_render(graph_song, FRAMES_100MS_48K);
    let ratio_song = dft_bin_power(&stereo_song.0, TEST_TONE_1000HZ, SR_48K)
        / dft_bin_power(&stereo_song.0, FALLBACK_KICK_62HZ, SR_48K).max(MIN_NOISE_FLOOR_POWER);
    assert!(
        ratio_song >= TONE_DOMINANCE_MIN_RATIO,
        "`song {{ vox 1 \"vox_take.wav\" }}` did not render 1 kHz WAV fixture (ratio={ratio_song:.2})"
    );

    let sec_clip_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        vinyl = Audio()\n\
        #verse 1bar {\n\
            vinyl \"vinyl_loop.wav\"\n\
        }\n\
        song {\n\
            #verse\n\
        }\n";
    let sec_file = ws_dir.join("section_audio.tona");
    std::fs::write(&sec_file, sec_clip_src).expect("write section_audio.tona");
    let graph_sec = compile_file_clean_graph(&sec_file);
    let vinyl_sample = graph_sec
        .nodes
        .get("vinyl")
        .and_then(|n| n.params.get("sample"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    assert!(
        Path::new(vinyl_sample).is_file(),
        "Expected resolved `<ws>/audio/vinyl_loop.wav` file path on `vinyl`, got `{vinyl_sample}`"
    );
    let stereo_sec = assert_finite_audible_render(graph_sec, FRAMES_100MS_48K);
    let ratio_sec = dft_bin_power(&stereo_sec.0, TEST_TONE_1000HZ, SR_48K)
        / dft_bin_power(&stereo_sec.0, FALLBACK_KICK_62HZ, SR_48K).max(MIN_NOISE_FLOOR_POWER);
    assert!(
        ratio_sec >= TONE_DOMINANCE_MIN_RATIO,
        "`#verse {{ vinyl \"vinyl_loop.wav\" }}` did not render 1 kHz WAV fixture (ratio={ratio_sec:.2})"
    );

    let in_memory_src = "bpm: 120\n\
        vox = Audio()\n\
        #s 1bar { }\n\
        song {\n\
            #s\n\
            vox  1  \"verse1_take2.wav\"  dur: 1bar\n\
        }\n";
    let mem_graph = compile_clean_graph(in_memory_src);
    assert!(mem_graph.nodes.contains_key("vox"));
}

#[test]
fn r32_f04_symbolic_tag_step_sequence_resolves_waveform_enum_indices() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw(cutoff: 1.8khz)\n\
        #s 1bar {\n\
            lead.waveform [#saw #pulse #triangle #sine]\n\
            lead [C4 E4 G4 B4]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);
    let vals: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| {
            e.event_type == "automate"
                && e.target_id == "lead"
                && e.params
                    .get("parameter")
                    .and_then(serde_json::Value::as_str)
                    == Some("waveform")
        })
        .filter_map(|e| e.params.get("from").and_then(serde_json::Value::as_f64))
        .collect();
    let distinct: BTreeSet<i64> = vals
        .iter()
        .map(|&v| (v * QUANTIZE_MILLI_SCALE).round() as i64)
        .collect();
    assert!(
        vals.len() >= EXPECTED_FOUR_STEPS && distinct.len() >= EXPECTED_FOUR_DISTINCT_ENUMS,
        "`lead.waveform [#saw #pulse #triangle #sine]` collapsed to {vals:?} (distinct={})",
        distinct.len()
    );
    assert_finite_audible_render(graph, FRAMES_HALF_BAR_120BPM_48K);
}

#[must_use]
fn param_str(e: &ScheduledEvent) -> Option<&str> {
    e.params
        .get("parameter")
        .and_then(serde_json::Value::as_str)
}

#[test]
fn r32_f05_declared_device_and_modulator_param_step_sequences_emit_automation() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        kick  = Drum(#kick, punch: 0.6)\n\
        drums = Drum(#kick)\n\
        lead  = Saw(cutoff: 1.8khz).lpf(900hz).distortion(#tube, drive: 0.35)\n\
        wob   = Lfo(rate: 2hz, shape: #sine)\n\
        wob * 200hz -> lead.cutoff\n\
        #s 1bar {\n\
            kick [X _ X _]\n\
            drums.kick [_ X _ X]\n\
            kick.punch [0.4 0.9 0.5 1]\n\
            lead.lpf.type [#svf #ladder #diode #sallen_key]\n\
            lead.distortion.mode [#tube #fold #hard #tape]\n\
            wob.shape [#sine #triangle #saw #square]\n\
            lead [C4 E4 G4 B4]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);
    assert!(
        !graph.nodes.keys().any(|k| k.contains("punch")),
        "`kick.punch [...]` must step-sequence Drum `punch` rather than appending a bogus FX node"
    );
    let drum_notes = graph
        .events
        .iter()
        .filter(|e| e.target_id == "drums" && e.event_type == "note_on")
        .count();
    assert!(
        drum_notes >= 2,
        "`drums.kick [_ X _ X]` must remain a drum-voice pattern trigger, got {drum_notes} notes"
    );

    let assert_four_distinct = |label: &str, pred: &dyn Fn(&ScheduledEvent) -> bool| {
        let vals: Vec<f64> = graph
            .events
            .iter()
            .filter(|e| e.event_type == "automate" && pred(e))
            .filter_map(|e| e.params.get("from").and_then(serde_json::Value::as_f64))
            .collect();
        let distinct: BTreeSet<i64> = vals
            .iter()
            .map(|&v| (v * QUANTIZE_MILLI_SCALE).round() as i64)
            .collect();
        assert!(
            vals.len() >= EXPECTED_FOUR_STEPS && distinct.len() >= MIN_EXPECTED_DISTINCT_ENUMS,
            "`{label}` step sequence collapsed or missing: {vals:?} (distinct={})",
            distinct.len()
        );
    };

    assert_four_distinct("kick.punch", &|e| {
        e.target_id == "kick" && param_str(e) == Some("punch")
    });
    assert_four_distinct("lead.lpf.type", &|e| {
        e.target_id.starts_with("lead_")
            && matches!(param_str(e), Some("type" | "filter_type" | "mode"))
    });
    assert_four_distinct("lead.distortion.mode", &|e| {
        e.target_id.contains("dist") && matches!(param_str(e), Some("mode" | "type"))
    });
    assert_four_distinct("wob.shape", &|e| {
        e.target_id == "wob" && matches!(param_str(e), Some("shape" | "waveform" | "wave"))
    });

    assert_finite_audible_render(graph, FRAMES_HALF_BAR_120BPM_48K);
}

#[test]
fn r32_f06_variable_bound_db_step_sequence_converts_elements_to_linear_gain() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        assert_eq(-6db, -6.0)\n\
        assert_eq(0db, 0.0)\n\
        g_pat   = [-6db 0db -3db 0db]\n\
        lin_pat = [0.5 1.0 0.7 1.0]\n\
        lead = Saw(cutoff: 1.8khz)\n\
        pad  = Saw(cutoff: 1.5khz)\n\
        sub  = Sine()\n\
        #s 1bar {\n\
            lead.gain [-6db 0db -3db 0db]\n\
            pad.gain g_pat\n\
            sub.gain lin_pat\n\
            lead [C4 E4 G4 B4]\n\
            pad  [C3 G3 C4 E4]\n\
            sub  [C2 C2 C2 C2]\n\
        }\n\
        song {\n\
            #s\n\
        }\n";
    let graph = compile_clean_graph(src);
    let gain_steps = |target: &str| -> Vec<f64> {
        graph
            .events
            .iter()
            .filter(|e| {
                e.event_type == "automate"
                    && e.target_id == target
                    && e.params
                        .get("parameter")
                        .and_then(serde_json::Value::as_str)
                        == Some("gain")
            })
            .filter_map(|e| e.params.get("from").and_then(serde_json::Value::as_f64))
            .collect()
    };

    let expected_db_linear = [
        LINEAR_GAIN_MINUS_6DB,
        LINEAR_GAIN_0DB,
        LINEAR_GAIN_MINUS_3DB,
        LINEAR_GAIN_0DB,
    ];
    for target in ["lead", "pad"] {
        let vals = gain_steps(target);
        assert_eq!(
            vals.len(),
            expected_db_linear.len(),
            "`{target}.gain` got {vals:?}"
        );
        for (got, exp) in vals.iter().zip(&expected_db_linear) {
            assert!(
                (got - exp).abs() <= GAIN_TOL_F64,
                "`{target}.gain` dB step mismatch: got {vals:?}, expected {expected_db_linear:?}"
            );
        }
    }

    let expected_linear = [
        LINEAR_VAL_0_5,
        LINEAR_GAIN_0DB,
        LINEAR_VAL_0_7,
        LINEAR_GAIN_0DB,
    ];
    let sub_vals = gain_steps("sub");
    assert_eq!(sub_vals.len(), expected_linear.len());
    for (got, exp) in sub_vals.iter().zip(&expected_linear) {
        assert!(
            (got - exp).abs() <= GAIN_TOL_F64,
            "`sub.gain` unitless step mismatch: got {sub_vals:?}, expected {expected_linear:?}"
        );
    }

    assert_finite_audible_render(graph, FRAMES_HALF_BAR_120BPM_48K);
}
