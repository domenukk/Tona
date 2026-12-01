//! Wave 1B Gate-R regression test suite:
//! - Odd meters (`3/4`, `5/4`, `7/8`), `UNIT_BAR_SCALED_BEATS`, rest scaling, `song { }` meter & macro lanes
//! - Physical time units (`beat`/`bar` on DSP time params; `ms`/`s` on pattern steps)
//! - True microtonality (`tuning:` directive validation, custom `scale: [...]`, all 12 generators, `Tuning(scl_data:)`)
//! - `Sample.slice(#transients)`, `Sample.slice([times])`, and `Looper.record(...)`
//! - Multi-port routing, `#equal_power`, `fn` `let`, `assert_audio` kwargs, `use` isolation/security,
//!   `tona-fmt` `fn`/single-quote safety, autocomplete Appendix B purge, `LyricCountMismatch`, shader errors
//! - DAW Lens hardening (Drum Matrix, Piano Roll, `EqBandId`, `materialize_default_mix_block`)

mod wave_r1;
mod wave_r4;

use core::f64::consts::PI;

use tonalang::{
    compile, compile_with_base_dir,
    completion::get_completions_at,
    evaluator::routing_graph::is_audio_port,
    format_script,
    lens::{
        curves::{EqBandId, extract_track_eq_lens},
        drums::{DrumStepState, update_drum_step_cell},
        extract_document_lens,
        mix::materialize_default_mix_block,
        piano_roll::update_piano_roll_step,
    },
    runtime::AudioRuntime,
    test_runner::{TestRunner, TestRunnerConfig},
    types::{
        CompiledGraph,
        constants::{EVENT_AUTOMATE, EVENT_NOTE_ON, PARAM_NOTE, SEVERITY_ERROR},
    },
};

const SR_48K: f32 = 48_000.0;
const SR_48K_F64: f64 = 48_000.0;
const BEAT_TOL: f64 = 1.0e-3;
const SEC_TOL: f64 = 2.0e-3;
const FREQ_TOL_HZ: f64 = 2.5;
const MIN_AUDIBLE_RMS: f32 = 5.0e-4;
const A4_440_HZ: f64 = 440.0;
const A4_432_HZ: f64 = 432.0;

fn compile_ok(src: &str) -> CompiledGraph {
    let res = compile(src);
    let errs: Vec<&str> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        errs.is_empty(),
        "Expected zero compile errors, got: {errs:?}\n--- SOURCE ---\n{src}"
    );
    res.graph.expect("compiled graph")
}

fn error_messages(src: &str) -> Vec<String> {
    compile(src)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.to_string())
        .collect()
}

fn render_stereo(
    graph: CompiledGraph,
    sample_rate: f32,
    total_frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(sample_rate);
    rt.load_graph(graph, false);
    rt.play();
    rt.process_block(total_frames)
}

fn stereo_rms(left: &[f32], right: &[f32]) -> f32 {
    let ch_rms = |buf: &[f32]| -> f32 {
        if buf.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = buf.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum_sq / (buf.len() as f64)).sqrt() as f32
    };
    ch_rms(left).max(ch_rms(right))
}

fn goertzel_power(samples: &[f32], sample_rate: f64, freq_hz: f64) -> f64 {
    let omega = 2.0 * PI * freq_hz / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    let n = samples.len().max(1) as f64;
    for (i, &sample) in samples.iter().enumerate() {
        let hann = 0.5 * (1.0 - (2.0 * PI * (i as f64) / n).cos());
        let s = f64::from(sample) * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2
}

fn dominant_freq_in_band(
    samples: &[f32],
    sample_rate: f64,
    lo_hz: f64,
    hi_hz: f64,
    step_hz: f64,
) -> f64 {
    let mut best_freq = lo_hz;
    let mut best_power = -1.0_f64;
    let steps = (((hi_hz - lo_hz).max(0.0) / step_hz) + 1.0e-6).floor() as usize;
    for step in 0..=steps {
        let f = lo_hz + (step as f64) * step_hz;
        let p = goertzel_power(samples, sample_rate, f);
        if p > best_power {
            best_power = p;
            best_freq = f;
        }
    }
    best_freq
}

fn write_mono_wav_16bit(path: &std::path::Path, sample_rate: u32, samples: &[f32]) {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36_u32.saturating_add(data_bytes);
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        bytes.extend_from_slice(&clamped.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write wav fixture");
}

fn compile_ok_in_dir(src: &str, base_dir: &std::path::Path) -> CompiledGraph {
    let res = compile_with_base_dir(src, base_dir);
    let errs: Vec<&str> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        errs.is_empty(),
        "Expected zero compile errors, got: {errs:?}\n--- SOURCE ---\n{src}"
    );
    res.graph.expect("compiled graph")
}

fn make_sine_pcm(freq_hz: f64, sample_rate: f32, frames: usize) -> Vec<f32> {
    let sr = f64::from(sample_rate);
    (0..frames)
        .map(|i| (2.0 * PI * freq_hz * (i as f64) / sr).sin() as f32 * 0.7)
        .collect()
}

fn make_multi_burst_pcm(
    sample_rate: f32,
    total_secs: f64,
    bursts: &[(f64, f64, f64)],
    with_percussive_attack: bool,
) -> Vec<f32> {
    let sr = f64::from(sample_rate);
    let total_frames = (total_secs * sr).round() as usize;
    let mut pcm = vec![0.0_f32; total_frames];
    for &(start_sec, dur_sec, freq_hz) in bursts {
        let s_idx = (start_sec * sr).round() as usize;
        let len = (dur_sec * sr).round() as usize;
        for j in 0..len {
            let idx = s_idx + j;
            if idx >= total_frames {
                break;
            }
            let phase = 2.0 * PI * freq_hz * (j as f64) / sr;
            if with_percussive_attack && j < 48 {
                let click = if j % 2 == 0 { 0.95_f32 } else { -0.95_f32 };
                let decay = 1.0 - (j as f32) / 48.0;
                pcm[idx] = click * decay + (phase.sin() as f32) * 0.4;
            } else {
                let env = if j < 48 {
                    (j as f32) / 48.0
                } else if j + 64 > len {
                    ((len - j) as f32) / 64.0
                } else {
                    1.0
                };
                pcm[idx] = (phase.sin() as f32) * 0.85 * env;
            }
        }
    }
    pcm
}

// ============================================================================
// 1. Non-4/4 Meter Timing, Rests, & `song { }` Meter + Macro Lanes
// ============================================================================

#[test]
fn gate_r_non_4_4_meter_step_and_section_durations() {
    let cases = [
        ("3/4", 6.0_f64, 3.0_f64, vec![0.0_f64, 3.0_f64]),
        ("5/4", 10.0_f64, 5.0_f64, vec![0.0_f64, 5.0_f64]),
        ("7/8", 7.0_f64, 3.5_f64, vec![0.0_f64, 3.5_f64]),
    ];
    for (meter, expected_beats, expected_secs, expected_hits) in cases {
        let src = format!(
            "bpm: 120\nmeter: {meter}\nkick = Drum(#kick)\n#a 2bars {{\n    kick [X:1bar]\n}}\n"
        );
        let g = compile_ok(&src);
        let actual_secs = g.loop_length_beats / (g.bpm / 60.0);
        assert!(
            (g.loop_length_beats - expected_beats).abs() < BEAT_TOL
                && (actual_secs - expected_secs).abs() < SEC_TOL,
            "meter {meter}: expected {expected_beats} beats ({expected_secs}s), got {} beats ({actual_secs}s)",
            g.loop_length_beats
        );
        let hit_times: Vec<f64> = g
            .events
            .iter()
            .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
            .map(|e| e.time_in_beats)
            .collect();
        assert_eq!(
            hit_times.len(),
            expected_hits.len(),
            "meter {meter}: expected hits at {expected_hits:?}, got {hit_times:?}"
        );
        for (actual, exp) in hit_times.iter().zip(expected_hits.iter()) {
            assert!(
                (*actual - *exp).abs() < BEAT_TOL,
                "meter {meter}: expected hit at {exp}, got {actual} (all: {hit_times:?})"
            );
        }
    }
}

#[test]
fn gate_r_rest_bar_and_beat_scaling_against_meter_and_grid_divisor() {
    // 1. In 3/4, `[X:1bar _:1bar]` must place the hit at beat 0 and span 2 bars = 6 beats (not 7 or 8).
    let src_3_4 =
        "bpm: 120\nmeter: 3/4\nkick = Drum(#kick)\n#a 4bars {\n    kick [X:1bar _:1bar]\n}\n";
    let g_3_4 = compile_ok(src_3_4);
    let hits_3_4: Vec<f64> = g_3_4
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    assert_eq!(
        hits_3_4.len(),
        2,
        "3/4 [X:1bar _:1bar] over 4bars must hit twice (bars 1 & 3), got {hits_3_4:?}"
    );
    assert!(
        (hits_3_4[0] - 0.0).abs() < BEAT_TOL && (hits_3_4[1] - 6.0).abs() < BEAT_TOL,
        "3/4 [X:1bar _:1bar] hits must land at beats [0.0, 6.0], got {hits_3_4:?}"
    );

    // 2. On `/8` grid (0.5 beats per step), `[X _:1beat X]/8` must put hits at 0.0 and 1.5 beats
    //    (0.5 beat for X + 1.0 beat for _:1beat, NOT 4 * 0.5 = 2.0 beats!).
    let src_div8 = "bpm: 120\nkick = Drum(#kick)\n#a 1bar {\n    kick [X _:1beat X _]/8\n}\n";
    let g_div8 = compile_ok(src_div8);
    let hits_div8: Vec<f64> = g_div8
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    assert!(
        hits_div8.len() >= 2
            && (hits_div8[0] - 0.0).abs() < BEAT_TOL
            && (hits_div8[1] - 1.5).abs() < BEAT_TOL,
        "/8 grid [X _:1beat X _]/8 must place 2nd hit at beat 1.5, got {hits_div8:?}"
    );
}

#[test]
fn gate_r_song_meter_lane_and_macro_lane_bar_durations() {
    let src = r#"bpm: 120
kick = Drum(#kick)
lead = Saw(cutoff: 1khz)
macro filt = 0.0 {
    lead.cutoff: 200hz..4khz
}

#a 1bar {
    kick [X:1bar]
}

song {
    #a x4
    meter 2: 3/4  3: 7/8  4: 4/4
    filt  1: 0.0  2: 0.5  4: 1.0
}
"#;
    let g = compile_ok(src);
    // Bar 1 (4/4 = 4.0) + Bar 2 (3/4 = 3.0) + Bar 3 (7/8 = 3.5) + Bar 4 (4/4 = 4.0) = 14.5 beats = 7.25s at 120 BPM.
    let expected_beats = 14.5_f64;
    let expected_secs = 7.25_f64;
    let actual_secs = g.loop_length_beats / (g.bpm / 60.0);
    assert!(
        (g.loop_length_beats - expected_beats).abs() < BEAT_TOL
            && (actual_secs - expected_secs).abs() < SEC_TOL,
        "Expected song duration {expected_beats} beats ({expected_secs}s), got {} beats ({actual_secs}s)",
        g.loop_length_beats
    );

    let kick_hits: Vec<f64> = g
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    let expected_kick_hits = [0.0_f64, 4.0_f64, 7.0_f64, 10.5_f64];
    assert_eq!(
        kick_hits.len(),
        expected_kick_hits.len(),
        "Expected 4 kick hits at {expected_kick_hits:?}, got {kick_hits:?}"
    );
    for (act, exp) in kick_hits.iter().zip(expected_kick_hits.iter()) {
        assert!(
            (*act - *exp).abs() < BEAT_TOL,
            "Kick hit mismatch: expected {exp}, got {act} (all: {kick_hits:?})"
        );
    }

    // Macro lane `filt` bar 4 lands at beat 10.5 (not 12.0!).
    let cutoff_ends: Vec<f64> = g
        .events
        .iter()
        .filter(|e| {
            e.event_type == EVENT_AUTOMATE
                && e.params.get("parameter").and_then(|v| v.as_str()) == Some("cutoff")
        })
        .filter_map(|e| e.params.get("end_beat").and_then(|v| v.as_f64()))
        .collect();
    assert!(
        cutoff_ends.iter().any(|&eb| (eb - 10.5).abs() < BEAT_TOL),
        "Expected macro lane cutoff ramp ending at bar 4 = beat 10.5, got {cutoff_ends:?}"
    );
}

// ============================================================================
// 2. Physical Time Units (`beat`/`bar` on DSP params; `ms`/`s` on pattern steps)
// ============================================================================

#[test]
fn gate_r_dsp_time_params_convert_beats_and_bars_to_seconds() {
    let check_at_bpm = |bpm: f64| {
        let beat_secs = 60.0 / bpm;
        let bar_secs = 4.0 * beat_secs;
        let src = format!(
            "bpm: {bpm}\n\
             s1 = Synth(attack: 1beat, decay: 0.5beats, release: 1bar)\n\
             s2 = Saw().delay(time: 1beat).ping_pong(time: 1beat).grain_delay(time: 1beat)\n\
             e1 = Adsr(attack: 1beat, decay: 0.5beats, release: 1beat)\n\
             #a 1bar {{\n\
                 s1 [C4:1bar]\n\
                 s2 [C4:1bar]\n\
             }}\n"
        );
        let g = compile_ok(&src);
        let s1 = g.nodes.get("s1").expect("s1 node");
        let att = s1
            .params
            .get("attack")
            .and_then(|v| v.as_f64())
            .expect("attack");
        let dec = s1
            .params
            .get("decay")
            .and_then(|v| v.as_f64())
            .expect("decay");
        let rel = s1
            .params
            .get("release")
            .and_then(|v| v.as_f64())
            .expect("release");
        assert!(
            (att - beat_secs).abs() < SEC_TOL,
            "bpm {bpm}: Synth attack:1beat expected {beat_secs}s, got {att}s"
        );
        assert!(
            (dec - 0.5 * beat_secs).abs() < SEC_TOL,
            "bpm {bpm}: Synth decay:0.5beats expected {}s, got {dec}s",
            0.5 * beat_secs
        );
        assert!(
            (rel - bar_secs).abs() < SEC_TOL,
            "bpm {bpm}: Synth release:1bar expected {bar_secs}s, got {rel}s"
        );

        for mod_name in ["Delay", "PingPongDelay", "GrainDelay"] {
            let fx = g
                .nodes
                .values()
                .find(|n| n.module_type == mod_name)
                .unwrap_or_else(|| panic!("expected {mod_name} node in {:#?}", g.nodes));
            let t = fx
                .params
                .get("time")
                .or_else(|| fx.params.get("delay_time"))
                .and_then(|v| v.as_f64())
                .unwrap_or_else(|| panic!("{mod_name} missing time param: {:?}", fx.params));
            assert!(
                (t - beat_secs).abs() < SEC_TOL,
                "bpm {bpm}: {mod_name} time:1beat expected {beat_secs}s, got {t}s"
            );
        }
    };
    check_at_bpm(120.0);
    check_at_bpm(180.0);
}

#[test]
fn gate_r_pattern_step_ms_and_s_durations_convert_to_beats() {
    let src = "bpm: 120\nlead = Sine()\n#a 1bar {\n    lead [C5:250ms G5:250ms E5:0.5s]\n}\n";
    let g = compile_ok(src);
    let note_times: Vec<f64> = g
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    // At 120 BPM (2 beats/s): 250ms = 0.5 beats, 0.5s = 1.0 beat.
    // Onsets: C5 at 0.0, G5 at 0.5, E5 at 1.0 (cycle length = 2.0 beats, repeats at 2.0, 2.5, 3.0).
    assert!(
        note_times.len() >= 3
            && (note_times[0] - 0.0).abs() < BEAT_TOL
            && (note_times[1] - 0.5).abs() < BEAT_TOL
            && (note_times[2] - 1.0).abs() < BEAT_TOL,
        "Expected [C5:250ms G5:250ms E5:0.5s] at 120 BPM to start at beats [0.0, 0.5, 1.0], got {note_times:?}"
    );
}

// ============================================================================
// 3. True Microtonality Across All 12 Generators & `Tuning(scl_data:)`
// ============================================================================

#[test]
fn gate_r_tuning_directive_validation_custom_scale_and_tuning_module() {
    for valid_tuning in [
        "#12edo", "#19edo", "#24edo", "#31edo", "#just", "432hz", "220hz", "880hz",
    ] {
        let src = format!(
            "bpm: 120\ntuning: {valid_tuning}\nlead = Sine()\n#a 1bar {{\n    lead [A4:1bar]\n}}\n"
        );
        let _g = compile_ok(&src);
    }

    for invalid_tuning in ["#banana", "100hz", "1200hz"] {
        let src = format!(
            "bpm: 120\ntuning: {invalid_tuning}\nlead = Sine()\n#a 1bar {{\n    lead [A4:1bar]\n}}\n"
        );
        let errs = error_messages(&src);
        assert!(
            !errs.is_empty(),
            "Invalid tuning '{invalid_tuning}' must emit a compile error, got zero errors"
        );
    }

    // Custom interval array scale: [0 1 4 5 7 8 11] (Double Harmonic Major)
    let scale_src = "bpm: 120\nroot: C4\nscale: [0 1 4 5 7 8 11]\nlead = Sine()\n#a 2bars {\n    lead [1 2 3 4 5 6 7]/4\n}\n";
    let g_scale = compile_ok(scale_src);
    let midis: Vec<f64> = g_scale
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .take(7)
        .filter_map(|e| e.params.get(PARAM_NOTE).and_then(|v| v.as_f64()))
        .collect();
    assert_eq!(
        midis,
        vec![60.0, 61.0, 64.0, 65.0, 67.0, 68.0, 71.0],
        "Custom scale: [0 1 4 5 7 8 11] must resolve degrees 1..=7 to [60,61,64,65,67,68,71], got {midis:?}"
    );

    // Tuning(scl_data: "...") must compile cleanly with scl_data registered in ModuleRegistry.
    let scl = "! 19-EDO\n19-EDO\n19\n63.158\n126.316\n189.474\n252.632\n315.789\n378.947\n442.105\n505.263\n568.421\n631.579\n694.737\n757.895\n821.053\n884.211\n947.368\n1010.526\n1073.684\n1136.842\n2/1\n";
    let tuning_mod_src = format!(
        "bpm: 120\ntf = Tuning(scl_data: \"\"\"\n{scl}\"\"\")\nlead = Sine()\n#a 1bar {{\n    lead [A4:1bar]\n}}\n"
    );
    let _g_tf = compile_ok(&tuning_mod_src);
}

#[test]
fn gate_r_microtonality_a4_432hz_and_edo_across_all_12_generators() {
    let tmp = tempfile::tempdir().expect("tempdir for microtonal sample");
    let sample_pcm = make_sine_pcm(261.6256, SR_48K, 48_000); // C4 (MIDI 60) reference sine
    let wav_path = tmp.path().join("ref_c4.wav");
    write_mono_wav_16bit(&wav_path, 48_000, &sample_pcm);
    let generators: [(&str, &str); 12] = [
        ("Sample", "g = Sample(\"ref_c4.wav\")"),
        ("Additive", "g = Additive()"),
        ("Modal", "g = Modal()"),
        ("Waveguide", "g = Waveguide(decay: 0.99, damping: 0.05)"),
        ("Osc", "g = Osc(#sine)"),
        ("Resonator", "g = Resonator(decay: 0.98, brightness: 0.8)"),
        ("Wavetable", "g = Wavetable()"),
        (
            "Granular",
            "g = Granular(sample: \"ref_c4.wav\", size: 500ms, density: 2, spray: 0, pitch_spray: 0, pan_spray: 0)",
        ),
        ("PolySynth", "g = PolySynth(waveform: #sine, cutoff: 12khz)"),
        ("Fm", "g = Fm(mod_index: 0.0)"),
        ("Synth", "g = Synth(waveform: #sine, cutoff: 12khz)"),
        ("TinePiano", "g = TinePiano(cutoff: 12khz)"),
    ];

    let measure_gen_a4_freq = |decl: &str, tuning: &str| -> (f32, f64) {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\ntuning: {tuning}\n{decl}\n#a 1bar {{\n    g [A4:1bar]\n}}\n"
        );
        let graph = compile_ok_in_dir(&src, tmp.path());
        let mut rt = AudioRuntime::new(SR_48K);
        rt.register_sample("ref_c4.wav", sample_pcm.clone(), SR_48K, 1);
        rt.register_sample(
            wav_path.to_string_lossy().as_ref(),
            sample_pcm.clone(),
            SR_48K,
            1,
        );
        rt.load_graph(graph, false);
        rt.play();
        let (l, r) = rt.process_block(24_000); // 0.5s
        // Skip first 1024 samples of attack transient
        let window = &l[1_024..17_408];
        let rms = stereo_rms(window, &r[1_024..17_408]);
        let peak_hz = dominant_freq_in_band(window, SR_48K_F64, 418.0, 452.0, 0.5);
        (rms, peak_hz)
    };

    for (label, decl) in generators {
        let (rms_440, f_440) = measure_gen_a4_freq(decl, "440hz");
        let (rms_432, f_432) = measure_gen_a4_freq(decl, "432hz");
        assert!(
            rms_440 > MIN_AUDIBLE_RMS && rms_432 > MIN_AUDIBLE_RMS,
            "Generator {label} was silent (rms_440={rms_440}, rms_432={rms_432})"
        );
        assert!(
            (f_440 - A4_440_HZ).abs() <= FREQ_TOL_HZ,
            "Generator {label} at 440hz expected ~440Hz, measured {f_440}Hz"
        );
        assert!(
            (f_432 - A4_432_HZ).abs() <= FREQ_TOL_HZ,
            "Generator {label} at 432hz expected ~432Hz, measured {f_432}Hz (delta from 440 = {}Hz)",
            f_440 - f_432
        );
    }

    // Also verify #19edo shifts A#4 (MIDI 70, 1 step above A4) to ~440 * 2^(1/19) = 456.35 Hz (vs 466.16 Hz in 12-EDO).
    let src_19 = "bpm: 120\nmastering: #raw\nautomix: off\ntuning: #19edo\ng = Additive()\n#a 1bar {\n    g [A#4:1bar]\n}\n";
    let (l19, r19) = render_stereo(compile_ok(src_19), SR_48K, 24_000);
    assert!(stereo_rms(&l19[1_024..17_408], &r19[1_024..17_408]) > MIN_AUDIBLE_RMS);
    let f19 = dominant_freq_in_band(&l19[1_024..17_408], SR_48K_F64, 445.0, 475.0, 0.5);
    let expected_19edo_asharp4 = 440.0 * 2.0_f64.powf(1.0 / 19.0);
    assert!(
        (f19 - expected_19edo_asharp4).abs() <= FREQ_TOL_HZ,
        "#19edo A#4 on Additive expected ~{expected_19edo_asharp4:.2}Hz, got {f19:.2}Hz"
    );
}

// ============================================================================
// 4. `Sample.slice(#transients)`, `Sample.slice([times])`, & `Looper.record(...)`
// ============================================================================

#[test]
fn gate_r_sample_slice_transients_and_explicit_timestamps() {
    let tmp = tempfile::tempdir().expect("tempdir for slice wavs");
    // Construct a 1.0s buffer with 4 crisp bursts at exact millisecond timestamps:
    // burst 0 @ 0ms (220Hz), burst 1 @ 200ms (440Hz), burst 2 @ 500ms (660Hz), burst 3 @ 750ms (880Hz)
    let transient_pcm = make_multi_burst_pcm(
        SR_48K,
        1.0,
        &[
            (0.00, 0.12, 220.0),
            (0.20, 0.12, 440.0),
            (0.50, 0.12, 660.0),
            (0.75, 0.12, 880.0),
        ],
        true,
    );
    let trans_wav = tmp.path().join("trans_buf.wav");
    write_mono_wav_16bit(&trans_wav, 48_000, &transient_pcm);

    // 4A. Transient slicing must detect real onsets from PCM and emit non-equal SetSlices.
    let src_trans = "bpm: 120\nmastering: #raw\nautomix: off\ns = Sample(\"trans_buf.wav\").slice(#transients)\n#a 1bar {\n    s [1:1bar]\n}\n";
    let mut rt_trans = AudioRuntime::new(SR_48K);
    rt_trans.register_sample("trans_buf.wav", transient_pcm.clone(), SR_48K, 1);
    rt_trans.register_sample(
        trans_wav.to_string_lossy().as_ref(),
        transient_pcm,
        SR_48K,
        1,
    );
    rt_trans.load_graph(compile_ok_in_dir(src_trans, tmp.path()), false);
    rt_trans.play();
    let (lt, rt_r) = rt_trans.process_block(12_000);
    let rms_t = stereo_rms(&lt[512..6_000], &rt_r[512..6_000]);
    assert!(
        rms_t > MIN_AUDIBLE_RMS,
        "Sample.slice(#transients) slice 1 must be audible, got rms={rms_t}"
    );
    let f_trans_slice1 = dominant_freq_in_band(&lt[256..5_500], SR_48K_F64, 180.0, 950.0, 2.0);
    assert!(
        (f_trans_slice1 - 440.0).abs() <= 15.0,
        "Sample.slice(#transients) slice 1 should hit the 200ms (440Hz) transient, got {f_trans_slice1}Hz"
    );

    // 4B. Explicit millisecond timestamps [150ms 200ms 250ms 300ms] on a 2.0s sample:
    // Put distinct tones right at 150ms (330Hz), 200ms (550Hz), 250ms (770Hz), 300ms (990Hz).
    // (If bug treated [0.15, 0.20, ...] as ratios of 2.0s, slice 1 would land at 400ms silence!)
    let timed_pcm = make_multi_burst_pcm(
        SR_48K,
        2.0,
        &[
            (0.15, 0.048, 330.0),
            (0.20, 0.048, 550.0),
            (0.25, 0.048, 770.0),
            (0.30, 0.048, 990.0),
        ],
        false,
    );
    let timed_wav = tmp.path().join("timed_buf.wav");
    write_mono_wav_16bit(&timed_wav, 48_000, &timed_pcm);
    let src_times = "bpm: 120\nmastering: #raw\nautomix: off\ns = Sample(\"timed_buf.wav\").slice([150ms 200ms 250ms 300ms])\n#a 1bar {\n    s [1:1bar]\n}\n";
    let mut rt_times = AudioRuntime::new(SR_48K);
    rt_times.register_sample("timed_buf.wav", timed_pcm.clone(), SR_48K, 1);
    rt_times.register_sample(timed_wav.to_string_lossy().as_ref(), timed_pcm, SR_48K, 1);
    rt_times.load_graph(compile_ok_in_dir(src_times, tmp.path()), false);
    rt_times.play();
    let (lm, rm) = rt_times.process_block(2_400);
    let rms_m = stereo_rms(&lm[100..2_000], &rm[100..2_000]);
    assert!(
        rms_m > MIN_AUDIBLE_RMS,
        "Sample.slice([150ms 200ms 250ms 300ms]) slice 1 must play the 200ms burst, got silence rms={rms_m}"
    );
    let f_timed = dominant_freq_in_band(&lm[100..2_000], SR_48K_F64, 250.0, 1_100.0, 5.0);
    assert!(
        (f_timed - 550.0).abs() <= 25.0,
        "Expected slice 1 at 200ms to play 550Hz burst, got {f_timed}Hz"
    );
}

#[test]
fn gate_r_looper_record_keeps_kick_audible_and_replays_bar_2() {
    let src = r#"bpm: 120
mastering: #raw
automix: off
kick = Drum(#kick)
drum_loop = Looper(bars: 1)

#rec 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    drum_loop.record(kick)
}

#replay 1bar {
}
"#;
    let g = compile_ok(src);
    let one_bar_frames = 96_000; // 2.0s at 48kHz, 120 BPM
    let (l, r) = render_stereo(g, SR_48K, one_bar_frames * 2);
    let bar1_rms = stereo_rms(&l[..one_bar_frames], &r[..one_bar_frames]);
    let bar2_rms = stereo_rms(&l[one_bar_frames..], &r[one_bar_frames..]);
    assert!(
        bar1_rms > 0.01,
        "Looper bar 1 (recording) must keep kick audible, got bar1_rms={bar1_rms}"
    );
    assert!(
        bar2_rms > 0.01,
        "Looper bar 2 (replay with silent kick) must replay recorded loop audio, got bar2_rms={bar2_rms}"
    );
}

// ============================================================================
// 5. Multi-Port Routing, `#equal_power`, `fn let`, `assert_audio`, `use`, `tona-fmt`,
//    Autocomplete, `LyricCountMismatch`, & Shader Error Formatting
// ============================================================================

#[test]
fn gate_r_multi_port_routing_equal_power_fn_let_and_assert_audio() {
    for port in [
        "vocals",
        "drums",
        "bass",
        "melody",
        "gate_out",
        "midi_in",
        "midi_out",
        "param_mod_in",
    ] {
        assert!(
            is_audio_port(port),
            "is_audio_port must accept multi-port name '{port}'"
        );
    }

    // `#equal_power` curve in `song {}` must compile cleanly, and invalid curve error must mention
    // `#log`, `#sine`, and `#equal_power`.
    let ep_src = "bpm: 120\nlead = Saw()\n#a 2bars {\n    lead [C4:1bar]\n}\nsong {\n    #a\n    lead.gain 1: -6db  2: 0db #equal_power\n}\n";
    let _g_ep = compile_ok(ep_src);

    let bad_curve_src = "bpm: 120\nlead = Saw()\n#a 2bars {\n    lead [C4:1bar]\n}\nsong {\n    #a\n    lead.gain 1: -6db  2: 0db #totally_bogus\n}\n";
    let bad_errs = error_messages(bad_curve_src);
    assert!(
        bad_errs
            .iter()
            .any(|m| m.contains("#log") && m.contains("#sine") && m.contains("#equal_power")),
        "Unknown curve hint must list #log, #sine, #equal_power, got: {bad_errs:?}"
    );

    // `let x = e` inside user `fn` bodies must be allowed (no RemovedSpelling error).
    let fn_let_src = "bpm: 120\nfn twice(x) {\n    let doubled = x * 2\n    return doubled\n}\nlead = Saw(cutoff: twice(400hz))\n#a 1bar {\n    lead [C4:1bar]\n}\n";
    let _g_fn = compile_ok(fn_let_src);

    // `assert_audio` with misspelled kwarg `rms_mn` must fail loudly.
    let assert_src = "bpm: 120\nlead = Saw()\n#a 1bar {\n    lead [C4:1bar]\n}\ntest \"typo_kwarg\" {\n    assert_audio(master, rms_mn: 0.001)\n}\n";
    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("typo_kwarg.tona", assert_src);
    assert!(
        !report.tests.is_empty() && report.failed > 0,
        "assert_audio with unknown kwarg 'rms_mn' must fail, got: {:?}",
        report.tests
    );
}

#[test]
fn gate_r_modules_stdlib_strict_diags_selective_isolation_and_traversal() {
    // 1. Nonexistent stdlib path must emit an error.
    let bad_stdlib_errs =
        error_messages("use \"stdlib/instruments/DOES_NOT_EXIST.tona\"\nlead = Saw()\n");
    assert!(
        !bad_stdlib_errs.is_empty(),
        "Nonexistent stdlib path must emit SEVERITY_ERROR"
    );

    let tmp = tempfile::tempdir().expect("create tempdir");
    let root = tmp.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir proj");
    std::fs::write(tmp.path().join("outside_secret.tona"), "SECRET = 999hz\n")
        .expect("write outside_secret");
    std::fs::write(
        root.join("bad_lib.tona"),
        "broken = TotallyFakeModule999()\n",
    )
    .expect("write bad_lib");
    std::fs::write(
        root.join("multi.tona"),
        "a_trk = Saw(cutoff: 1.2khz)\nb_trk = Sine(cutoff: 800hz)\n#unimported_sec 1bar {\n    b_trk [C4:1bar]\n}\n",
    )
    .expect("write multi");

    // 2. Imported file strict diagnostics must surface errors.
    let bad_imp = compile_with_base_dir("use \"bad_lib.tona\"\nlead = Saw()\n", &root);
    assert!(
        bad_imp
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "strict_diagnostics must run on imported files, got: {:?}",
        bad_imp.diagnostics
    );

    // 3. Selective import `use a_trk from "multi.tona"` must NOT leak `b_trk` or `#unimported_sec`.
    let sel = compile_with_base_dir(
        "bpm: 120\nuse a_trk from \"multi.tona\"\n#main 1bar {\n    a_trk [C4:1bar]\n}\n",
        &root,
    );
    let sel_graph = sel.graph.expect("selective import graph");
    assert!(
        sel_graph.nodes.contains_key("a_trk"),
        "Selected import a_trk must exist in graph"
    );
    assert!(
        !sel_graph.nodes.contains_key("b_trk"),
        "Unimported track b_trk must NOT leak into graph: {:?}",
        sel_graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        !sel_graph.sections.contains_key("unimported_sec"),
        "Unimported section #unimported_sec must NOT leak into graph: {:?}",
        sel_graph.sections.keys().collect::<Vec<_>>()
    );

    // 4. Path traversal above project root must be blocked with SEVERITY_ERROR.
    let trav = compile_with_base_dir("use \"../outside_secret.tona\"\nlead = Saw()\n", &root);
    assert!(
        trav.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "Path traversal above project root must emit SEVERITY_ERROR, got: {:?}",
        trav.diagnostics
    );
}

#[test]
fn gate_r_formatter_fn_safety_completions_lyrics_and_shader_errors() {
    // 1. Formatter must NOT strip `> master` / `> out` inside `fn` bodies or corrupt `'...'` strings.
    let fn_src = "fn check(x, master, out) {\n    if x > master {\n        return x > out\n    }\n    let s = 'keep > out'\n    return s\n}\n";
    let formatted = format_script(fn_src);
    assert!(
        formatted.contains("x > master"),
        "tona-fmt stripped `> master` inside fn body:\n{formatted}"
    );
    assert!(
        formatted.contains("x > out"),
        "tona-fmt stripped `> out` inside fn body:\n{formatted}"
    );
    assert!(
        formatted.contains("'keep > out'"),
        "tona-fmt mangled single-quoted string:\n{formatted}"
    );

    // 2. Autocomplete must contain ZERO removed Appendix B tokens.
    let comp_probes = [
        ("kick = Drum(#kick)\nkick [x?", 2, 8),
        ("kick = Drum(#kick)\nkick [x] %", 2, 11),
        ("kick = Drum(#kick)\nkick [x ", 2, 9),
        ("s = Sample(\"a.wav\").slice(8)\ns [0 ", 2, 6),
        ("lead = Saw()\nlead [C4 +", 2, 11),
    ];
    let all_labels: Vec<String> = comp_probes
        .into_iter()
        .flat_map(|(src, line, col)| get_completions_at(src, line, col))
        .map(|item| item.label)
        .collect();
    assert!(
        !all_labels.is_empty(),
        "Expected non-empty bracket/probability/polyrhythm completions"
    );
    for banned in [
        "?50%",
        "?75%",
        "?25%",
        "%2",
        "%4",
        ".",
        "-",
        "+1.octave",
        "-1.octave",
        "+7.semitones",
    ] {
        assert!(
            !all_labels.iter().any(|l| l == banned),
            "Removed Appendix B completion token '{banned}' must be purged from autocomplete: {all_labels:?}"
        );
    }

    // 3. LyricCountMismatch must not duplicate its message text.
    let lyric_src = "bpm: 120\nvox = Voice(lyrics: \"one two\")\n#a 1bar {\n    vox [C4 E4 G4 B4]\n    \"one two\"\n}\n";
    let lyric_diags = compile(lyric_src).diagnostics;
    let mismatch_msgs: Vec<&str> = lyric_diags
        .iter()
        .filter(|d| d.message.contains("syllables") && d.message.contains("notes"))
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        !mismatch_msgs.is_empty(),
        "Expected LyricCountMismatch diagnostic, got: {lyric_diags:?}"
    );
    for msg in &mismatch_msgs {
        assert!(
            !msg.contains("(LyricCountMismatch:"),
            "LyricCountMismatch message must not duplicate itself: {msg}"
        );
    }

    // 4. Visual shader errors must not leak Rust Debug (`Identifier {` / `SourceLocation {`).
    let shader_src = "bpm: 120\nfn bad_shader(p, t) {\n    p\n    return vec3(1.0, 0.0, 0.0)\n}\nv = VideoOut(shader: bad_shader)\n";
    let shader_errs = error_messages(shader_src);
    assert!(
        !shader_errs.is_empty(),
        "Expected shader error for bare expression statement"
    );
    for err in &shader_errs {
        assert!(
            !err.contains("SourceLocation {") && !err.contains("Identifier {"),
            "Shader error leaked Rust Debug representation: {err}"
        );
    }
}

// ============================================================================
// 6. DAW Lens Hardening (Drums, Piano Roll, EQ, Mix)
// ============================================================================

#[test]
fn gate_r_daw_lens_hardening_drums_piano_roll_eq_and_mix() {
    // 6A. Drum Matrix single-cell edit preserves `|`, odd-meter steps/bar, `?fill`, param locks,
    //     and emits canonical `x@0.6*4?0.5` ordering.
    let drum_src = "bpm: 120\nmeter: 3/4\nkick = Drum(#kick)\n#a 2bars {\n    kick [X _ _ _  x(cutoff: 800hz) _ _ _  x?fill _ _ _ | X _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let drum_edit = update_drum_step_cell(drum_src, 0, 1, DrumStepState::Hit, 0.6, 0.5, 4)
        .expect("update drum step cell");
    assert!(
        drum_edit.new_source.contains("x@0.6*4?0.5"),
        "Drum cell must use canonical x@0.6*4?0.5 ordering:\n{}",
        drum_edit.new_source
    );
    assert!(
        drum_edit.new_source.contains(" | "),
        "Drum edit must preserve `|` bar line in 3/4 meter:\n{}",
        drum_edit.new_source
    );
    assert!(
        drum_edit.new_source.contains("x?fill"),
        "Drum edit must preserve `?fill` conditional trig:\n{}",
        drum_edit.new_source
    );
    assert!(
        drum_edit.new_source.contains("x(cutoff: 800hz)"),
        "Drum edit must preserve step param locks:\n{}",
        drum_edit.new_source
    );

    // 6B. Piano Roll single-cell edit preserves `|`, odd-meter bars, `?fill`, and param locks.
    let pr_src = "bpm: 120\nmeter: 3/4\nlead = Saw()\n#a 2bars {\n    lead [C4 _ _ _  E4(cutoff: 1.2khz) _ _ _  G4?fill _ _ _ | A4 _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let pr_edit = update_piano_roll_step(pr_src, 0, 1, vec!["D4".to_string()], 0.8, 1.0, 1.0)
        .expect("update piano roll step");
    assert!(
        pr_edit.new_source.contains("D4")
            && pr_edit.new_source.contains(" | ")
            && pr_edit.new_source.contains("E4(cutoff: 1.2khz)")
            && pr_edit.new_source.contains("G4?fill"),
        "Piano roll edit must preserve `|`, param locks, and `?fill`:\n{}",
        pr_edit.new_source
    );

    // 6C. EqBandId default frequencies and consistent 0..=3 index/slug mapping.
    assert!(
        (EqBandId::Mid2.default_freq_hz() - 2_000.0).abs() < 1.0e-6,
        "EqBandId::Mid2 default freq must be 2000 Hz, got {}",
        EqBandId::Mid2.default_freq_hz()
    );
    assert!(
        (EqBandId::High.default_freq_hz() - 5_000.0).abs() < 1.0e-6,
        "EqBandId::High default freq must be 5000 Hz, got {}",
        EqBandId::High.default_freq_hz()
    );
    for (idx, expected) in [
        (0usize, EqBandId::Low),
        (1, EqBandId::Mid1),
        (2, EqBandId::Mid2),
        (3, EqBandId::High),
    ] {
        assert_eq!(EqBandId::from_index(idx), Some(expected));
        assert_eq!(EqBandId::from_wire_slug(&idx.to_string()), Some(expected));
    }
    assert_eq!(EqBandId::from_index(4), None);
    let eq_lens = extract_track_eq_lens("lead = Saw()\n", "lead").expect("eq lens");
    assert!((eq_lens.bands[2].freq_hz - 2_000.0).abs() < 1.0e-6);
    assert!((eq_lens.bands[3].freq_hz - 5_000.0).abs() < 1.0e-6);

    // 6D. `materialize_default_mix_block` excludes shader locals, pattern vars, and OscOut/MidiOut/CvOut,
    //     and inserts `mix { }` BEFORE `#section` and `song { }`.
    let mix_src = r#"bpm: 120

fn viz(p, t) {
    let dist = length(p)
    return vec3(dist, 0.2, 0.5)
}

kick_pat = [X _ _ _  x _ _ _]
pat_rev = kick_pat.rev()

kick = Drum(#kick)
lead = Saw(cutoff: 1.5khz)
osc_tx = OscOut(target: "127.0.0.1:9000")
midi_tx = MidiOut()
cv_tx = CvOut()

#verse 2bars {
    kick kick_pat
    lead [C4 E4 G4 B4]
}

song {
    #verse
}
"#;
    let doc_lens = extract_document_lens(mix_src);
    let materialized = materialize_default_mix_block(mix_src, &doc_lens);
    let mix_pos = materialized.find("mix {").expect("mix block created");
    let sec_pos = materialized.find("#verse").expect("#verse present");
    let song_pos = materialized.find("song {").expect("song present");
    assert!(
        mix_pos < sec_pos && mix_pos < song_pos,
        "mix {{ }} must be inserted before #section and song {{ }}:\n{materialized}"
    );
    let mix_end = materialized[mix_pos..]
        .find('}')
        .map(|i| mix_pos + i + 1)
        .expect("closing brace of mix block");
    let mix_snippet = &materialized[mix_pos..mix_end];
    assert!(
        mix_snippet.contains("kick")
            && mix_snippet.contains("lead")
            && mix_snippet.contains("master"),
        "mix block must contain real tracks + master:\n{mix_snippet}"
    );
    for forbidden in ["dist", "pat_rev", "kick_pat", "osc_tx", "midi_tx", "cv_tx"] {
        assert!(
            !mix_snippet.contains(forbidden),
            "mix block must NOT include non-track '{forbidden}':\n{mix_snippet}"
        );
    }
}
