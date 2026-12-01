//! `ML.70c` Round-13 Gate R regression suite covering `R13-F01` .. `R13-F05`:
//! - `R13-F01`: `SynthNode` (`Synth()` / `AnalogMono`) exposes `gain` in its parameter metadata so
//!   runtime `syn.gain` / `syn.vol` / `syn.volume` / `syn.level` automations mute and ramp audio.
//! - `R13-F02`: `Evaluator::eval_song_macro_automation_lane` emits `lane_pre_hold` when
//!   `lane_start > 0` without prior section automation, matching `SPEC.md` §13.4 and `param_at_beat`.
//! - `R13-F03`: Mixed `db` + unitless `song` automation lanes preserve `"unit": "db"` per-dB
//!   interpolation, and `db_to_linear_automation` shares `DB_SILENCE_FLOOR = -80.0 dB`.
//! - `R13-F04`: Positive-dB `#exp` overlap splitting in `resolve_lane_section_overlap` evaluates
//!   cubic-in-dB (`AutomationShape::db_value_at`) matching `AudioRuntime`.
//! - `R13-F05`: `CompiledGraph::param_at_beat` matches `AudioRuntime` across `Drum()` sub-pads,
//!   4-stage FX chains, root-vs-stage disambiguation, post-lane/post-section holds, and `#step` jumps.

use tonalang::{
    automation_shape::{AutomationShape, db_ramp_value_to_linear},
    compile,
    runtime::{AudioRuntime, types::parse_automation_event},
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const HALF_SEC: f32 = 0.5;
const TWO_SECS: f32 = 2.0;
const FOUR_SECS: f32 = 4.0;
const SIX_SECS: f32 = 6.0;

const BEAT_ZERO: f64 = 0.0;
const BEAT_QUARTER: f64 = 0.25;
const BEAT_TWO: f64 = 2.0;
const BEAT_THREE: f64 = 3.0;
const BEAT_POST_LANE: f64 = 3.5;
const BEAT_SEC2_MID: f64 = 5.0;
const BEAT_SEC2_SWEEP_MID: f64 = 6.0;
const BEAT_SEC3_HOLD: f64 = 9.0;
const BEAT_EPSILON: f64 = 1.0e-4;

const SILENCE_RMS_MAX: f32 = 1.0e-4;
const AUDIBLE_SYNTH_RMS_MIN: f32 = 0.01;
const RAMP_GAIN_RATIO_MIN: f32 = 2.5;
const EARLY_WIN_START_S: f32 = 0.05;
const EARLY_WIN_END_S: f32 = 0.35;
const LATE_WIN_START_S: f32 = 1.55;
const LATE_WIN_END_S: f32 = 1.90;

const F0_WIN_START_S: f32 = 0.02;
const F0_WIN_END_S: f32 = 0.35;
const SEC2_F0_START_S: f32 = 2.52;
const SEC2_F0_END_S: f32 = 2.85;
const SEC3_F0_START_S: f32 = 4.52;
const SEC3_F0_END_S: f32 = 4.85;
const F0_SEARCH_MIN_HZ: f64 = 180.0;
const F0_SEARCH_MAX_HZ: f64 = 700.0;
const F0_SEARCH_STEP_HZ: f64 = 0.5;
const C5_FUNDAMENTAL_HZ: f64 = 523.25;
const F0_TOLERANCE_HZ: f64 = 12.0;

const HANN_HALF: f64 = 0.5;
const HANN_NORM_SCALE: f64 = 0.25;
const GOERTZEL_FLOOR: f64 = 1.0e-18;
const MIN_SIGNAL_SAMPLES: usize = 2;

const RATIO_UNITY: f64 = 1.0;
const RATIO_OCTAVE_UP: f64 = 2.0;
const DRUM_PITCH_NEUTRAL: f64 = 0.5;
const DB_MINUS_6_F32: f32 = -6.0;
const DB_MINUS_72_F32: f32 = -72.0;
const POS_DB_EXP_FROM: f32 = 1.0;
const POS_DB_EXP_TO: f32 = 12.0;
const SPLIT_PROGRESS_Q1: f32 = 0.25;
const SPLIT_PROGRESS_Q3: f32 = 0.75;
const EXP_CUBIC_SPLIT_LEFT_DB: f32 = 1.171_875;
const EXP_CUBIC_SPLIT_RIGHT_DB: f32 = 5.640_625;

const RHODES_CUTOFF_HZ: f64 = 2_400.0;
const RHODES_DECAY_SEC: f64 = 0.4;
const MACRO_MID_DECAY_SEC: f64 = 0.5;
const MACRO_MID_CHORUS_MIX: f64 = 0.4;
const MACRO_MID_REVERB_DECAY: f64 = 0.55;
const HPF_MIN_HZ: f64 = 60.0;
const LPF_MIN_HZ: f64 = 500.0;
const DECADE_RATIO: f64 = 10.0;

const TOL_F32: f32 = 1.0e-4;
const TOL_F64: f64 = 1.0e-4;
const TOL_PARAM_F64: f64 = 1.0e-3;
const TOL_DB_MID_F64: f64 = 2.0e-3;
const TOL_FLOOR_F64: f64 = 2.0e-5;
const TOL_HZ_F64: f64 = 2.0;

const EVENT_AUTOMATE: &str = "automate";
const KEY_PARAMETER: &str = "parameter";
const KEY_UNIT: &str = "unit";
const UNIT_DB: &str = "db";

#[must_use]
fn compile_and_render(
    script: &str,
    duration_secs: f32,
    allow_warnings: bool,
) -> (Vec<f32>, Vec<f32>, CompiledGraph, Vec<String>) {
    let res = compile(script);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for diag in &res.diagnostics {
        let formatted = format!("L{}:C{} {}", diag.line, diag.column, diag.message);
        if diag.severity == SEVERITY_ERROR {
            errors.push(formatted);
        } else if diag.severity == SEVERITY_WARNING {
            warnings.push(formatted);
        }
    }
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    if !allow_warnings {
        assert!(
            warnings.is_empty(),
            "Expected 0 compile warnings, got: {warnings:?}\nScript:\n{script}"
        );
    }
    let graph = res.graph.expect("Expected compiled graph");
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, graph, warnings)
}

#[must_use]
fn find_automate_event<'a>(
    graph: &'a CompiledGraph,
    target_prefix: &str,
    param_name: &str,
    start_beat: f64,
) -> &'a ScheduledEvent {
    graph
        .events
        .iter()
        .find(|ev| {
            ev.event_type == EVENT_AUTOMATE
                && ev.target_id.starts_with(target_prefix)
                && ev
                    .params
                    .get(KEY_PARAMETER)
                    .and_then(serde_json::Value::as_str)
                    == Some(param_name)
                && (ev.time_in_beats - start_beat).abs() < BEAT_EPSILON
        })
        .unwrap_or_else(|| {
            panic!(
                "Missing automate event for `{target_prefix}.{param_name}` at beat {start_beat}; events: {:?}",
                graph.events
            )
        })
}

#[must_use]
fn window_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let i0 = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let i1 = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if i1 <= i0 {
        return 0.0;
    }
    let slice = &samples[i0..i1];
    let sum_sq: f64 = slice.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (slice.len() as f64)).sqrt() as f32
}

#[must_use]
fn goertzel_magnitude(signal: &[f32], freq_hz: f64) -> f64 {
    let n = signal.len().max(MIN_SIGNAL_SAMPLES) as f64;
    let sr = f64::from(TEST_SAMPLE_RATE);
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &sample) in signal.iter().enumerate() {
        let win = HANN_HALF * (1.0 - (core::f64::consts::TAU * (idx as f64) / (n - 1.0)).cos());
        let angle = core::f64::consts::TAU * freq_hz * (idx as f64) / sr;
        re += f64::from(sample) * win * angle.cos();
        im -= f64::from(sample) * win * angle.sin();
    }
    (re.hypot(im) / (n * HANN_NORM_SCALE)).max(GOERTZEL_FLOOR)
}

#[must_use]
fn peak_frequency_hz(samples: &[f32], start_sec: f32, end_sec: f32) -> f64 {
    let i0 = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let i1 = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let slice = if i1 <= i0 { &[] } else { &samples[i0..i1] };
    let steps =
        (((F0_SEARCH_MAX_HZ - F0_SEARCH_MIN_HZ) / F0_SEARCH_STEP_HZ).round() as usize).max(1);
    let mut best_hz = F0_SEARCH_MIN_HZ;
    let mut best_mag = 0.0_f64;
    for step_idx in 0..=steps {
        let hz = F0_SEARCH_MIN_HZ + (step_idx as f64) * F0_SEARCH_STEP_HZ;
        let mag = goertzel_magnitude(slice, hz);
        if mag > best_mag {
            best_mag = mag;
            best_hz = hz;
        }
    }
    best_hz
}

#[test]
fn r13_f01_synth_runtime_gain_vol_volume_level_automation_mutes_and_ramps_audio() {
    let lane_inf_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth()\n\
        #s1 1bar {\n    syn [C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~]\n}\n\
        song {\n\
            #s1\n\
            syn.gain 1: -infdb  2: 0db #lin\n\
        }\n";
    let (l_lane, _, _, _) = compile_and_render(lane_inf_src, TWO_SECS, false);
    let early_rms = window_rms(&l_lane, EARLY_WIN_START_S, EARLY_WIN_END_S);
    let late_rms = window_rms(&l_lane, LATE_WIN_START_S, LATE_WIN_END_S);
    assert!(
        early_rms < SILENCE_RMS_MAX && late_rms > AUDIBLE_SYNTH_RMS_MIN,
        "Synth() song lane `syn.gain 1: -infdb 2: 0db` failed to mute/ramp: early_rms={early_rms:.6}, late_rms={late_rms:.6}"
    );

    let sec_mute_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth()\n\
        #s1 1bar {\n\
            syn.gain = -infdb\n\
            syn [C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (l_mute, _, _, _) = compile_and_render(sec_mute_src, HALF_SEC, false);
    let sec_mute_rms = window_rms(&l_mute, EARLY_WIN_START_S, EARLY_WIN_END_S);
    assert!(
        sec_mute_rms < SILENCE_RMS_MAX,
        "Synth() section `syn.gain = -infdb` failed to mute: rms={sec_mute_rms:.6}"
    );

    let gain_ramp_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth()\n\
        #s1 1bar {\n\
            syn.gain -18db -> 0db over 1bar #lin\n\
            syn [C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (_, _, base_ramp_graph, _) = compile_and_render(gain_ramp_src, HALF_SEC, false);
    for alias in ["gain", "vol", "volume", "level"] {
        let mut alias_graph = base_ramp_graph.clone();
        for ev in &mut alias_graph.events {
            if ev.event_type == EVENT_AUTOMATE {
                ev.params
                    .insert(KEY_PARAMETER.to_string(), serde_json::Value::from(alias));
            }
        }
        let mut rt = AudioRuntime::new(TEST_SAMPLE_RATE);
        rt.load_graph(alias_graph, false);
        let (l_alias, _) = rt.render_offline(TWO_SECS);
        let alias_early = window_rms(&l_alias, EARLY_WIN_START_S, EARLY_WIN_END_S);
        let alias_late = window_rms(&l_alias, LATE_WIN_START_S, LATE_WIN_END_S);
        assert!(
            alias_early > SILENCE_RMS_MAX && alias_late > alias_early * RAMP_GAIN_RATIO_MIN,
            "Synth() runtime `syn.{alias} -18db -> 0db` did not ramp: early={alias_early:.5}, late={alias_late:.5}"
        );
    }
}

#[test]
fn r13_f02_macro_song_automation_lane_emits_pre_hold_matching_spec_and_param_at_beat() {
    let macro_pitch_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro bend_m = 0.5 {\n    r.pitch: -12st..12st\n}\n\
        r = TinePiano()\n\
        #s1 1bar {\n    r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n\
        song {\n\
            #s1\n\
            bend_m 1.3: 1.0  2: 0.0 #lin\n\
        }\n";
    let (l_pitch, _, g_pitch, _) = compile_and_render(macro_pitch_src, HALF_SEC, false);
    let queried_pitch = g_pitch
        .param_at_beat("r", "pitch", BEAT_QUARTER)
        .expect("param_at_beat during macro lane pre-hold");
    let rendered_f0_hz = peak_frequency_hz(&l_pitch, F0_WIN_START_S, F0_WIN_END_S);
    assert!(
        (queried_pitch - RATIO_OCTAVE_UP).abs() < TOL_F64
            && (rendered_f0_hz - C5_FUNDAMENTAL_HZ).abs() < F0_TOLERANCE_HZ,
        "Macro song lane pre-hold mismatch: param_at_beat={queried_pitch:.4} (exp 2.0), AudioRuntime f0={rendered_f0_hz:.1} Hz (exp ~523.25 Hz C5)"
    );

    let macro_db_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro gm = 1.0 {\n    syn.gain: -infdb..0db\n}\n\
        syn = Synth()\n\
        #s1 1bar {\n    syn [C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~]\n}\n\
        song {\n\
            #s1\n\
            gm 1.3: 0.0  2: 1.0 #lin\n\
        }\n";
    let (l_db, _, g_db, _) = compile_and_render(macro_db_src, TWO_SECS, false);
    let pre_gain = g_db
        .param_at_beat("syn", "gain", BEAT_QUARTER)
        .expect("macro dB pre-hold gain");
    let db_early_rms = window_rms(&l_db, EARLY_WIN_START_S, EARLY_WIN_END_S);
    let db_late_rms = window_rms(&l_db, LATE_WIN_START_S, LATE_WIN_END_S);
    assert!(
        pre_gain.abs() < TOL_F64
            && db_early_rms < SILENCE_RMS_MAX
            && db_late_rms > AUDIBLE_SYNTH_RMS_MIN,
        "Macro dB song lane pre-hold failed: param_at_beat={pre_gain:.6}, early_rms={db_early_rms:.6}, late_rms={db_late_rms:.6}"
    );
}

#[test]
fn r13_f03_mixed_db_and_unitless_song_lanes_and_silence_floor_parity() {
    let mixed_lanes_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        src_s = Sine(cutoff: 20khz, gain: 0.4)\n\
        amp = Amplifier(gain: 0db)\n\
        src_s > amp > out\n\
        drums = Drum()\n\
        r = TinePiano()\n\
        syn = Synth()\n\
        #s1 1bar {\n\
            src_s [A4:4 _ _ _]\n\
            drums.tom [X _ _ _]\n\
            r [C4 _ _ _]\n\
            syn [C4:4 _ _ _]\n\
        }\n\
        song {\n\
            #s1\n\
            syn.gain 1: 0.2511886  2: 0db #lin\n\
            amp.gain 1: -12db  2: 1.0 #lin\n\
            r.gain 1: -12db  2: 1.0 #lin\n\
            drums.tom.gain 1: -12db  2: 1.0 #lin\n\
        }\n";
    let (_, _, g_mix, _) = compile_and_render(mixed_lanes_src, HALF_SEC, false);
    let syn_ev = find_automate_event(&g_mix, "syn", "gain", BEAT_ZERO);
    assert_eq!(
        syn_ev
            .params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_DB),
        "Mixed unitless+dB song lane must emit unit=\"db\""
    );
    let exp_m6_lin = f64::from(db_ramp_value_to_linear(DB_MINUS_6_F32));
    for (target, param) in [
        ("syn", "gain"),
        ("amp", "gain"),
        ("r", "gain"),
        ("drums", "tom.gain"),
    ] {
        let mid_val = g_mix
            .param_at_beat(target, param, BEAT_TWO)
            .unwrap_or_else(|| panic!("Missing midpoint value for {target}.{param}"));
        assert!(
            (mid_val - exp_m6_lin).abs() < TOL_DB_MID_F64,
            "Mixed dB+unitless song lane `{target}.{param}` midpoint expected {exp_m6_lin:.5} (-6 dB), got {mid_val:.5}"
        );
    }

    let single_72_src = "bpm: 120\nmastering: #raw\nautomix: off\nsyn = Synth()\n\
        #s1 1bar {\n    syn [C4:4 _ _ _]\n}\n\
        song {\n    #s1\n    syn.gain 1: -72db\n}\n";
    let two_pt_72_src = "bpm: 120\nmastering: #raw\nautomix: off\nsyn = Synth()\n\
        #s1 1bar {\n    syn [C4:4 _ _ _]\n}\n\
        song {\n    #s1\n    syn.gain 1: -72db  2: 0db #lin\n}\n";
    let (_, _, g_single, _) = compile_and_render(single_72_src, HALF_SEC, false);
    let (_, _, g_two_pt, _) = compile_and_render(two_pt_72_src, HALF_SEC, false);
    let single_b0 = g_single
        .param_at_beat("syn", "gain", BEAT_ZERO)
        .expect("1-pt -72db gain");
    let two_pt_b0 = g_two_pt
        .param_at_beat("syn", "gain", BEAT_ZERO)
        .expect("2-pt -72db gain");
    let exp_m72_lin = f64::from(db_ramp_value_to_linear(DB_MINUS_72_F32));
    assert!(
        (single_b0 - exp_m72_lin).abs() < TOL_FLOOR_F64
            && (two_pt_b0 - exp_m72_lin).abs() < TOL_FLOOR_F64,
        "-72dB silence floor mismatch: 1-pt={single_b0:.7}, 2-pt={two_pt_b0:.7}, exp={exp_m72_lin:.7}"
    );
}

#[test]
fn r13_f04_positive_db_exponential_overlap_split_matches_runtime_cubic_db() {
    let pos_db_exp_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth()\n\
        #s1 1bar {\n\
            syn.gain 1db -> 12db over 1bar #exp\n\
            syn [C4:4 _ _ _]\n\
        }\n\
        song {\n\
            #s1\n\
            syn.gain 1.2: 3db  1.4: 6db #lin\n\
        }\n";
    let (_, _, g_split, warns) = compile_and_render(pos_db_exp_src, HALF_SEC, true);
    assert_eq!(
        warns.len(),
        1,
        "Expected exactly 1 overlap warning, got {warns:?}"
    );

    let left_ev = find_automate_event(&g_split, "syn", "gain", BEAT_ZERO);
    let right_ev = find_automate_event(&g_split, "syn", "gain", BEAT_THREE);
    assert_eq!(
        left_ev
            .params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_DB)
    );
    assert_eq!(
        right_ev
            .params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_DB)
    );

    let left_c = parse_automation_event(left_ev).expect("left split dB curve");
    let right_c = parse_automation_event(right_ev).expect("right split dB curve");
    let exp_left_lin = AutomationShape::Exponential.value_at_db_linear_gain(
        POS_DB_EXP_FROM,
        POS_DB_EXP_TO,
        SPLIT_PROGRESS_Q1,
    );
    let exp_right_lin = AutomationShape::Exponential.value_at_db_linear_gain(
        POS_DB_EXP_FROM,
        POS_DB_EXP_TO,
        SPLIT_PROGRESS_Q3,
    );
    let got_left_lin = db_ramp_value_to_linear(left_c.to);
    let got_right_lin = db_ramp_value_to_linear(right_c.from);
    assert!(
        (left_c.to - EXP_CUBIC_SPLIT_LEFT_DB).abs() < TOL_F32
            && (right_c.from - EXP_CUBIC_SPLIT_RIGHT_DB).abs() < TOL_F32
            && (got_left_lin - exp_left_lin).abs() < TOL_F32
            && (got_right_lin - exp_right_lin).abs() < TOL_F32,
        "Positive-dB #exp split mismatch: left.to={:.6}dB (exp {EXP_CUBIC_SPLIT_LEFT_DB:.6}dB), right.from={:.6}dB (exp {EXP_CUBIC_SPLIT_RIGHT_DB:.6}dB)",
        left_c.to,
        right_c.from
    );
}

#[test]
fn r13_f05_param_at_beat_matches_runtime_on_drum_subpads_4stage_chains_and_holds() {
    assert_drum_subpads_and_4stage_chain_queries();
    assert_post_lane_section_holds_and_same_beat_step_jump();
}

fn assert_drum_subpads_and_4stage_chain_queries() {
    let drum_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum()\n\
        #s1 1bar {\n    drums.tom [X _ _ _]\n}\n\
        song {\n\
            #s1\n\
            drums.tom.pitch 1: -6st  2: 6st #lin\n\
            drums.tom.gain 1: -12db  2: 0db #lin\n\
        }\n";
    let (_, _, g_drum, _) = compile_and_render(drum_src, HALF_SEC, false);
    let exp_m6_lin = f64::from(db_ramp_value_to_linear(DB_MINUS_6_F32));
    for (tgt, prm, exp) in [
        ("drums", "tom.pitch", DRUM_PITCH_NEUTRAL),
        ("drums.tom", "pitch", DRUM_PITCH_NEUTRAL),
        ("drums", "tom.gain", exp_m6_lin),
        ("drums.tom", "gain", exp_m6_lin),
    ] {
        let got = g_drum
            .param_at_beat(tgt, prm, BEAT_TWO)
            .unwrap_or_else(|| panic!("Expected Some(...) for ({tgt:?}, {prm:?})"));
        assert!(
            (got - exp).abs() < TOL_DB_MID_F64,
            "Drum sub-pad query ({tgt:?}, {prm:?}) expected {exp:.5}, got {got:.5}"
        );
    }

    let chain_macro_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro full_m = 0.5 {\n\
            r.pitch: -12st..12st\n\
            r.decay: 100ms..900ms\n\
            r.hpf.cutoff: 60hz..600hz\n\
            r.lpf.cutoff: 500hz..5000hz\n\
            r.chorus.mix: 0.1..0.7\n\
            r.reverb.decay: 0.2..0.9\n\
        }\n\
        r = PolySynth(waveform: #tine_piano).hpf(120hz).lpf(3000hz).chorus(0.2).reverb(0.3)\n\
        #s1 1bar {\n    r [C4:4 _ _ _]\n}\n\
        song {\n\
            #s1\n\
            full_m 1: 0.0  2: 1.0 #lin\n\
        }\n";
    let (_, _, g_chain, _) = compile_and_render(chain_macro_src, HALF_SEC, false);
    let exp_hpf = HPF_MIN_HZ * DECADE_RATIO.sqrt();
    let exp_lpf = LPF_MIN_HZ * DECADE_RATIO.sqrt();
    let got_pitch = g_chain
        .param_at_beat("r", "pitch", BEAT_TWO)
        .expect("r.pitch");
    let got_decay = g_chain
        .param_at_beat("r", "decay", BEAT_TWO)
        .expect("r.decay");
    let got_hpf = g_chain
        .param_at_beat("r.hpf", "cutoff", BEAT_TWO)
        .expect("r.hpf");
    let got_lpf = g_chain
        .param_at_beat("r.lpf", "cutoff", BEAT_TWO)
        .expect("r.lpf");
    let got_chorus = g_chain
        .param_at_beat("r.chorus", "mix", BEAT_TWO)
        .expect("r.chorus");
    let got_reverb = g_chain
        .param_at_beat("r.reverb", "decay", BEAT_TWO)
        .expect("r.reverb");
    assert!(
        (got_pitch - RATIO_UNITY).abs() < TOL_PARAM_F64
            && (got_decay - MACRO_MID_DECAY_SEC).abs() < TOL_PARAM_F64
            && (got_hpf - exp_hpf).abs() < TOL_HZ_F64
            && (got_lpf - exp_lpf).abs() < TOL_HZ_F64
            && (got_chorus - MACRO_MID_CHORUS_MIX).abs() < TOL_PARAM_F64
            && (got_reverb - MACRO_MID_REVERB_DECAY).abs() < TOL_PARAM_F64,
        "4-stage chain macro param_at_beat mismatch: pitch={got_pitch} (exp {RATIO_UNITY}), decay={got_decay} (exp {MACRO_MID_DECAY_SEC}), hpf={got_hpf} (exp {exp_hpf}), lpf={got_lpf} (exp {exp_lpf}), chorus={got_chorus} (exp {MACRO_MID_CHORUS_MIX}), reverb={got_reverb} (exp {MACRO_MID_REVERB_DECAY})"
    );

    let disambig_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        r = TinePiano(cutoff: 2400hz, decay: 400ms).hpf(120hz).lpf(3000hz).chorus(0.2).reverb(0.3)\n\
        #s1 1bar {\n\
            r.hpf.cutoff 60hz -> 600hz over 1bar #lin\n\
            r.reverb.decay 0.2 -> 0.9 over 1bar #lin\n\
            r [C4 _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (_, _, g_dis, _) = compile_and_render(disambig_src, HALF_SEC, false);
    let root_cut = g_dis
        .param_at_beat("r", "cutoff", BEAT_TWO)
        .expect("root cutoff");
    let root_dec = g_dis
        .param_at_beat("r", "decay", BEAT_TWO)
        .expect("root decay");
    assert!(
        (root_cut - RHODES_CUTOFF_HZ).abs() < TOL_HZ_F64
            && (root_dec - RHODES_DECAY_SEC).abs() < TOL_PARAM_F64,
        "Root query polluted by downstream .hpf/.reverb: root_cut={root_cut}, root_dec={root_dec}"
    );
}

fn assert_post_lane_section_holds_and_same_beat_step_jump() {
    let post_lane_src = "bpm: 120\nmastering: #raw\nautomix: off\nr = TinePiano()\n\
        #s1 1bar {\n    r [C4 _ _ _  _ _ _ _  _ _ _ _  C4 _ _ _]\n}\n\
        #s2 1bar {\n\
            r.pitch -12st -> 12st over 1bar #lin\n\
            r [C4 _ _ _  _ _ _ _  C4 _ _ _  _ _ _ _]\n\
        }\n\
        song {\n\
            #s1\n\
            #s2\n\
            r.pitch 1.2: -6st  1.4: 6st #lin\n\
        }\n";
    let (_, _, g_pl, _) = compile_and_render(post_lane_src, FOUR_SECS, false);
    let held_b35 = g_pl
        .param_at_beat("r", "pitch", BEAT_POST_LANE)
        .expect("post-lane hold before #s2");
    let sweep_b60 = g_pl
        .param_at_beat("r", "pitch", BEAT_SEC2_SWEEP_MID)
        .expect("#s2 sweep midpoint");
    assert!(
        (held_b35 - core::f64::consts::SQRT_2).abs() < TOL_PARAM_F64
            && (sweep_b60 - RATIO_UNITY).abs() < TOL_PARAM_F64,
        "Post-lane hold before #s2 failed: b3.5={held_b35:.5} (exp 1.41421), b6.0={sweep_b60:.5} (exp 1.0)"
    );

    let sec_hold_src = "bpm: 120\nmastering: #raw\nautomix: off\nr = TinePiano()\n\
        #s1 1bar {\n    r [C4 _ _ _]\n}\n\
        #s2 1bar {\n\
            r.pitch = 12st\n\
            r [_ _ _ _  C4 _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n\
        #s3 1bar {\n    r [_ _ _ _  C4 _ _ _  _ _ _ _  _ _ _ _]\n}\n\
        song {\n    #s1\n    #s2\n    #s3\n}\n";
    let (l_sh, _, g_sh, _) = compile_and_render(sec_hold_src, SIX_SECS, false);
    let sh_b5 = g_sh
        .param_at_beat("r", "pitch", BEAT_SEC2_MID)
        .expect("#s2 `=` hold at beat 5.0");
    let sh_b9 = g_sh
        .param_at_beat("r", "pitch", BEAT_SEC3_HOLD)
        .expect("#s3 `=` hold at beat 9.0");
    let f0_b5 = peak_frequency_hz(&l_sh, SEC2_F0_START_S, SEC2_F0_END_S);
    let f0_b9 = peak_frequency_hz(&l_sh, SEC3_F0_START_S, SEC3_F0_END_S);
    assert!(
        (sh_b5 - RATIO_OCTAVE_UP).abs() < TOL_PARAM_F64
            && (sh_b9 - RATIO_OCTAVE_UP).abs() < TOL_PARAM_F64
            && (f0_b5 - C5_FUNDAMENTAL_HZ).abs() < F0_TOLERANCE_HZ
            && (f0_b9 - C5_FUNDAMENTAL_HZ).abs() < F0_TOLERANCE_HZ,
        "Section `=` hold mismatch: param_at_beat=({sh_b5}, {sh_b9}), f0=({f0_b5:.1}Hz, {f0_b9:.1}Hz)"
    );

    let step_jump_src = "bpm: 120\nmastering: #raw\nautomix: off\nsyn = Synth()\n\
        #s1 1bar {\n    syn [C4:16 _ _ _]\n}\n\
        song {\n\
            #s1\n\
            syn.gain 1: -12db  1.3: -6db #lin  1.3: 0db #step  2: 0db #lin\n\
        }\n";
    let (_, _, g_step, _) = compile_and_render(step_jump_src, TWO_SECS, false);
    let step_b2 = g_step
        .param_at_beat("syn", "gain", BEAT_TWO)
        .expect("same-beat #step jump at beat 2.0");
    assert!(
        (step_b2 - RATIO_UNITY).abs() < TOL_PARAM_F64,
        "Same-beat #step jump failed: expected 1.0 unity at beat 2.0, got {step_b2:.5}"
    );
}
