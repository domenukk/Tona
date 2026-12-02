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
            r#"bpm: 120
meter: {meter}
kick = Drum(#kick)
#a 2bars {{
    kick [X:1bar]
}}
"#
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
    let src_3_4 = r#"bpm: 120
meter: 3/4
kick = Drum(#kick)
#a 4bars {
    kick [X:1bar _:1bar]
}
"#;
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
    let src_div8 = r#"bpm: 120
kick = Drum(#kick)
#a 1bar {
    kick [X _:1beat X _]/8
}
"#;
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
            r#"bpm: {bpm}
s1 = Synth(attack: 1beat, decay: 0.5beats, release: 1bar)
s2 = Saw().delay(time: 1beat).ping_pong(time: 1beat).grain_delay(time: 1beat)
e1 = Adsr(attack: 1beat, decay: 0.5beats, release: 1beat)
#a 1bar {{
s1 [C4:1bar]
s2 [C4:1bar]
}}
"#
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
    let src = r#"bpm: 120
lead = Sine()
#a 1bar {
    lead [C5:250ms G5:250ms E5:0.5s]
}
"#;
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
            r#"bpm: 120
tuning: {valid_tuning}
lead = Sine()
#a 1bar {{
    lead [A4:1bar]
}}
"#
        );
        let _g = compile_ok(&src);
    }

    for invalid_tuning in ["#banana", "100hz", "1200hz"] {
        let src = format!(
            r#"bpm: 120
tuning: {invalid_tuning}
lead = Sine()
#a 1bar {{
    lead [A4:1bar]
}}
"#
        );
        let errs = error_messages(&src);
        assert!(
            !errs.is_empty(),
            "Invalid tuning '{invalid_tuning}' must emit a compile error, got zero errors"
        );
    }

    // Custom interval array scale: [0 1 4 5 7 8 11] (Double Harmonic Major)
    let scale_src = r#"bpm: 120
root: C4
scale: [0 1 4 5 7 8 11]
lead = Sine()
#a 2bars {
    lead [1 2 3 4 5 6 7]/4
}
"#;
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
        r#"bpm: 120
tf = Tuning(scl_data: """
{scl}""")
lead = Sine()
#a 1bar {{
    lead [A4:1bar]
}}
"#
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
            r#"bpm: 120
mastering: #raw
automix: off
tuning: {tuning}
{decl}
#a 1bar {{
    g [A4:1bar]
}}
"#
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
    let src_19 = r#"bpm: 120
mastering: #raw
automix: off
tuning: #19edo
g = Additive()
#a 1bar {
    g [A#4:1bar]
}
"#;
    let (l19, r19) = render_stereo(compile_ok(src_19), SR_48K, 24_000);
    assert!(stereo_rms(&l19[1_024..17_408], &r19[1_024..17_408]) > MIN_AUDIBLE_RMS);
    let f19 = dominant_freq_in_band(&l19[1_024..17_408], SR_48K_F64, 445.0, 475.0, 0.5);
    let expected_19edo_asharp4 = 440.0 * 2.0_f64.powf(1.0 / 19.0);
    assert!(
        (f19 - expected_19edo_asharp4).abs() <= FREQ_TOL_HZ,
        "#19edo A#4 on Additive expected ~{expected_19edo_asharp4:.2}Hz, got {f19:.2}Hz"
    );
}

mod runtime_and_fmt;
