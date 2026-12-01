//! `ML.70c` Round-11 Gate R regression tests covering `R11-F01` and `R11-F02`:
//! - `R11-F01` (`DrumMachine`): Performance `macro` targets with semitone bounds on drum pad
//!   pitch (`drums.tom.pitch: -6st..6st`) normalize endpoints to `0..1` (`0.25..0.75`) across
//!   Order-4 (above `Drum()`), Order-5 (below `Drum()`), `#section` `=`, `#section` `->`, and
//!   `song` automation lanes, keeping `0.5` neutral (`pad10_pitch = 0.5000`), strictly monotonic,
//!   and free of sibling pad bleed.
//! - `R11-F01` (`PolySynth`): Performance `macro` targets with semitone bounds on `PolySynth`
//!   pitch (`r.pitch: -12st..12st` on `TinePiano()`) normalize endpoints to positive `2^(st/12)`
//!   frequency ratios (`0.5..2.0`) and interpolate geometrically per octave (`1.0` at `0.5`).
//! - `R11-F02`: Unitless normalized `0..1` `pitch` macro bounds (`drums.tom.pitch: 0.1..0.9`)
//!   interpolate linearly (`0.5000` at `0.5`) per `SPEC.md:454`, while explicit `Hz` bounds
//!   (`drums.tom.pitch: 80hz..180hz`) continue to scale in `LogHz` (`ParamUnit::Hz`).

use tonalang::{
    automation_shape::AutomationSegment,
    compile, compile_to_serialized_graph,
    runtime::{AudioRuntime, types::parse_automation_event},
    types::{
        CompiledGraph, MacroScalingKind, ScheduledEvent,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const STEREO_CHANNELS: usize = 2;

const HALF_SEC: f32 = 0.5;
const ONE_BAR_SECS: f32 = 2.0;

const BEAT_ZERO: f64 = 0.0;
const BEAT_MID_ONE_BAR: f64 = 2.0;
const BEAT_END_ONE_BAR: f64 = 4.0;
const BEAT_EPSILON: f64 = 1.0e-4;

const PARAM_TOLERANCE_F32: f32 = 1.0e-4;
const PARAM_TOLERANCE_F64: f64 = 1.0e-4;
const WAV_PARITY_MAX_DIFF: f32 = 1.0e-4;
const ORDER_PARITY_MAX_DIFF: f32 = 1.0e-6;
const SIB_BLEED_MAX_DIFF: f32 = 1.0e-4;

const SIB_BEAT1_START_SECS: f32 = 0.0;
const SIB_BEAT1_END_SECS: f32 = 0.42;
const RHODES_NOTE_START_SECS: f32 = 0.02;
const RHODES_NOTE_END_SECS: f32 = 0.35;

const DRUM_ST_KNOBS: [f64; 4] = [0.0, 0.5, 0.58, 1.0];
const EXPECTED_DRUM_ST_PITCHES: [f32; 4] = [0.2500, 0.5000, 0.5400, 0.7500];

const POLY_RATIO_MIN: f32 = 0.5;
const POLY_RATIO_NEUTRAL: f32 = 1.0;
const POLY_RATIO_MAX: f32 = 2.0;
const C3_FUNDAMENTAL_HZ: f64 = 130.8128;
const C4_FUNDAMENTAL_HZ: f64 = 261.6256;
const C5_FUNDAMENTAL_HZ: f64 = 523.2511;
const C3_TOLERANCE_HZ: f64 = 5.0;
const C4_TOLERANCE_HZ: f64 = 6.0;
const C5_TOLERANCE_HZ: f64 = 8.0;

const SCAN_MIN_HZ: usize = 35;
const SCAN_C3_MAX_HZ: usize = 220;
const SCAN_C4_MAX_HZ: usize = 450;
const SCAN_C5_MAX_HZ: usize = 750;
const HZ_HALF_STEP: f64 = 0.5;
const HZ_SUBSTEPS: usize = 2;

const NORM_TOM_PITCH_MID: f32 = 0.5000;
const LOG_HZ_TOM_120HZ_NORM: f32 = 0.4000;

const HANN_HALF: f64 = 0.5;
const GOERTZEL_NORM_SCALE: f64 = 0.25;
const DENOM_FLOOR: f64 = 1.0e-18;

const EVENT_AUTOMATE: &str = "automate";
const KEY_PARAMETER: &str = "parameter";
const KEY_TO: &str = "to";
const KEY_UNIT: &str = "unit";
const UNIT_HZ: &str = "hz";

#[must_use]
fn compile_clean_and_render_stereo(
    script: &str,
    duration_secs: f32,
) -> (Vec<f32>, Vec<f32>, CompiledGraph) {
    let res = compile(script);
    let bad: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        bad.is_empty(),
        "Expected 0 errors/warnings, got: {bad:?}\nScript:\n{script}"
    );
    let Some(graph) = res.graph else {
        panic!("Expected compiled graph for script:\n{script}");
    };
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, graph)
}

#[must_use]
fn serialized_node_param(graph: &CompiledGraph, node_name: &str, param_key: &str) -> f32 {
    let (serialized, id_map) = compile_to_serialized_graph(graph);
    let Some(node_id) = id_map.get(node_name) else {
        panic!("Missing node `{node_name}` in serialized id_map");
    };
    let Some(node) = serialized.nodes.get(node_id) else {
        panic!("Missing serialized node `{node_id:?}` for `{node_name}`");
    };
    let Some(&val) = node.parameters.get(param_key) else {
        panic!(
            "Missing parameter `{param_key}` on `{node_name}`; keys: {:?}",
            node.parameters.keys().collect::<Vec<_>>()
        );
    };
    val
}

#[must_use]
fn find_automate_event<'a>(
    graph: &'a CompiledGraph,
    target_prefix: &str,
    param_name: &str,
    start_beat: f64,
) -> &'a ScheduledEvent {
    let Some(ev) = graph.events.iter().find(|ev| {
        ev.event_type == EVENT_AUTOMATE
            && ev.target_id.starts_with(target_prefix)
            && ev
                .params
                .get(KEY_PARAMETER)
                .and_then(serde_json::Value::as_str)
                == Some(param_name)
            && (ev.time_in_beats - start_beat).abs() < BEAT_EPSILON
    }) else {
        panic!(
            "Missing automate event for `{target_prefix}.{param_name}` at beat {start_beat}; events: {:?}",
            graph.events
        );
    };
    ev
}

#[must_use]
fn window_slice(samples: &[f32], start_secs: f32, end_secs: f32) -> &[f32] {
    let start_idx = ((start_secs * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let end_idx = ((end_secs * TEST_SAMPLE_RATE) as usize).min(samples.len());
    &samples[start_idx..end_idx]
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn stereo_max_diff(al: &[f32], ar: &[f32], bl: &[f32], br: &[f32]) -> f32 {
    max_abs_diff(al, bl).max(max_abs_diff(ar, br))
}

#[must_use]
fn stereo_window_max_diff(
    al: &[f32],
    ar: &[f32],
    bl: &[f32],
    br: &[f32],
    start_secs: f32,
    end_secs: f32,
) -> f32 {
    let dl = max_abs_diff(
        window_slice(al, start_secs, end_secs),
        window_slice(bl, start_secs, end_secs),
    );
    let dr = max_abs_diff(
        window_slice(ar, start_secs, end_secs),
        window_slice(br, start_secs, end_secs),
    );
    dl.max(dr)
}

#[must_use]
fn goertzel_mag(signal: &[f32], freq_hz: f64) -> f64 {
    let n = signal.len().max(STEREO_CHANNELS) as f64;
    let sr = f64::from(TEST_SAMPLE_RATE);
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &sample) in signal.iter().enumerate() {
        let w = HANN_HALF * (1.0 - (core::f64::consts::TAU * (idx as f64) / (n - 1.0)).cos());
        let ang = core::f64::consts::TAU * freq_hz * (idx as f64) / sr;
        re += f64::from(sample) * w * ang.cos();
        im -= f64::from(sample) * w * ang.sin();
    }
    (re.hypot(im) / (n * GOERTZEL_NORM_SCALE)).max(DENOM_FLOOR)
}

#[must_use]
fn peak_fundamental_hz(
    signal: &[f32],
    start_secs: f32,
    end_secs: f32,
    min_hz: usize,
    max_hz: usize,
) -> f64 {
    let win = window_slice(signal, start_secs, end_secs);
    let mut best_hz = min_hz as f64;
    let mut best_mag = 0.0_f64;
    for step_idx in (min_hz * HZ_SUBSTEPS)..=(max_hz * HZ_SUBSTEPS) {
        let hz = (step_idx as f64) * HZ_HALF_STEP;
        let mag = goertzel_mag(win, hz);
        if mag > best_mag {
            best_mag = mag;
            best_hz = hz;
        }
    }
    best_hz
}

#[test]
fn r11_f01_order4_and_order5_drum_semitone_pitch_macro_is_monotonic_and_neutral_at_half() {
    let neutral_tom_ref = "bpm: 120\nmastering: #raw\nautomix: off\ndrums = Drum()\n\
        #s1 1bar {\n\
            drums.tom.pitch = 0st\n\
            drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n";
    let (ref_l, ref_r, _) = compile_clean_and_render_stereo(neutral_tom_ref, HALF_SEC);

    let mut order4_pitches = Vec::with_capacity(DRUM_ST_KNOBS.len());
    let mut order5_pitches = Vec::with_capacity(DRUM_ST_KNOBS.len());
    for (idx, &kv) in DRUM_ST_KNOBS.iter().enumerate() {
        let order4_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             macro kit_m = {kv} {{\n\
                 drums.cowbell.gain: -18db..0db\n\
                 drums.cowbell.tone: 0.1..0.9\n\
                 drums.tom.pitch: -6st..6st\n\
             }}\n\
             drums = Drum()\n\
             #s1 1bar {{\n    drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}}\n"
        );
        let order5_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             drums = Drum()\n\
             macro kit_m = {kv} {{\n\
                 drums.cowbell.gain: -18db..0db\n\
                 drums.cowbell.tone: 0.1..0.9\n\
                 drums.tom.pitch: -6st..6st\n\
             }}\n\
             #s1 1bar {{\n    drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}}\n"
        );
        let (o4_l, o4_r, o4_g) = compile_clean_and_render_stereo(&order4_src, HALF_SEC);
        let (o5_l, o5_r, o5_g) = compile_clean_and_render_stereo(&order5_src, HALF_SEC);
        let p4 = serialized_node_param(&o4_g, "drums", "pad10_pitch");
        let p5 = serialized_node_param(&o5_g, "drums", "pad10_pitch");
        let expected = EXPECTED_DRUM_ST_PITCHES[idx];
        assert!(
            (p4 - expected).abs() < PARAM_TOLERANCE_F32
                && (p5 - expected).abs() < PARAM_TOLERANCE_F32,
            "Expected pad10_pitch={expected:.4} at kv={kv}, got order4={p4:.4}, order5={p5:.4}"
        );
        let order_diff = stereo_max_diff(&o4_l, &o4_r, &o5_l, &o5_r);
        assert!(
            order_diff < ORDER_PARITY_MAX_DIFF,
            "Order-4 vs Order-5 audio diverged at kv={kv}: max_abs_diff={order_diff}"
        );
        if (kv - 0.5).abs() < BEAT_EPSILON {
            let neutral_diff = stereo_max_diff(&o4_l, &o4_r, &ref_l, &ref_r);
            assert!(
                neutral_diff < WAV_PARITY_MAX_DIFF,
                "kv=0.5 (0st) diverged from direct 0st tom reference: max_abs_diff={neutral_diff}"
            );
        }
        order4_pitches.push(p4);
        order5_pitches.push(p5);
    }
    assert!(
        order4_pitches[0] < order4_pitches[1]
            && order4_pitches[1] < order4_pitches[2]
            && order4_pitches[2] < order4_pitches[3]
            && order5_pitches[0] < order5_pitches[1]
            && order5_pitches[1] < order5_pitches[2]
            && order5_pitches[2] < order5_pitches[3],
        "pad10_pitch must be strictly monotonic: order4={order4_pitches:?}, order5={order5_pitches:?}"
    );

    assert_drum_semitone_macro_section_sweep_lane_and_sibling_isolation(&ref_l, &ref_r);
}

fn assert_drum_semitone_macro_section_sweep_lane_and_sibling_isolation(
    neutral_ref_l: &[f32],
    neutral_ref_r: &[f32],
) {
    let sec_set_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro kit_m = 0.0 {\n\
            drums.cowbell.gain: -18db..0db\n\
            drums.cowbell.tone: 0.1..0.9\n\
            drums.tom.pitch: -6st..6st\n\
        }\n\
        drums = Drum()\n\
        #s1 1bar {\n\
            kit_m = 0.5\n\
            drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (set_l, set_r, set_g) = compile_clean_and_render_stereo(sec_set_src, HALF_SEC);
    let set_ev = find_automate_event(&set_g, "drums", "tom.pitch", BEAT_ZERO);
    let set_to = set_ev
        .params
        .get(KEY_TO)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);
    assert!(
        (set_to - f64::from(EXPECTED_DRUM_ST_PITCHES[1])).abs() < PARAM_TOLERANCE_F64
            && stereo_max_diff(&set_l, &set_r, neutral_ref_l, neutral_ref_r) < WAV_PARITY_MAX_DIFF,
        "Section `kit_m = 0.5` failed neutral parity: set_to={set_to}"
    );

    let sec_sweep_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro kit_m = 0.5 {\n\
            drums.cowbell.gain: -18db..0db\n\
            drums.cowbell.tone: 0.1..0.9\n\
            drums.tom.pitch: -6st..6st\n\
        }\n\
        drums = Drum()\n\
        #s1 1bar {\n\
            kit_m 0.0 -> 1.0 over 1bar #lin\n\
            drums.tom [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (_, _, sweep_g) = compile_clean_and_render_stereo(sec_sweep_src, HALF_SEC);
    let sweep_ev = find_automate_event(&sweep_g, "drums", "tom.pitch", BEAT_ZERO);
    let Some(sweep_curve) = parse_automation_event(sweep_ev) else {
        panic!("Expected AutomationCurve for drum macro sweep");
    };
    assert!(
        (sweep_curve.value_at_beat(BEAT_ZERO) - EXPECTED_DRUM_ST_PITCHES[0]).abs()
            < PARAM_TOLERANCE_F32
            && (sweep_curve.value_at_beat(BEAT_MID_ONE_BAR) - EXPECTED_DRUM_ST_PITCHES[1]).abs()
                < PARAM_TOLERANCE_F32
            && (sweep_curve.value_at_beat(BEAT_END_ONE_BAR) - EXPECTED_DRUM_ST_PITCHES[3]).abs()
                < PARAM_TOLERANCE_F32,
        "Drum semitone macro sweep failed: start={}, mid={}, end={}",
        sweep_curve.value_at_beat(BEAT_ZERO),
        sweep_curve.value_at_beat(BEAT_MID_ONE_BAR),
        sweep_curve.value_at_beat(BEAT_END_ONE_BAR)
    );

    let lane_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro kit_m = 0.5 {\n\
            drums.cowbell.gain: -18db..0db\n\
            drums.cowbell.tone: 0.1..0.9\n\
            drums.tom.pitch: -6st..6st\n\
        }\n\
        drums = Drum()\n\
        #s1 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
            drums.tom [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
        }\n\
        song {\n\
            #s1\n\
            kit_m 1: 0.0  2: 1.0\n\
        }\n";
    let plain_kh_src = "bpm: 120\nmastering: #raw\nautomix: off\ndrums = Drum()\n\
        #s1 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (lane_l, lane_r, lane_g) = compile_clean_and_render_stereo(lane_src, ONE_BAR_SECS);
    let (kh_l, kh_r, _) = compile_clean_and_render_stereo(plain_kh_src, ONE_BAR_SECS);
    let lane_ev = find_automate_event(&lane_g, "drums", "tom.pitch", BEAT_ZERO);
    let Some(lane_curve) = parse_automation_event(lane_ev) else {
        panic!("Expected AutomationCurve for song macro lane");
    };
    let sib_bleed = stereo_window_max_diff(
        &lane_l,
        &lane_r,
        &kh_l,
        &kh_r,
        SIB_BEAT1_START_SECS,
        SIB_BEAT1_END_SECS,
    );
    assert!(
        (lane_curve.value_at_beat(BEAT_ZERO) - EXPECTED_DRUM_ST_PITCHES[0]).abs()
            < PARAM_TOLERANCE_F32
            && (lane_curve.value_at_beat(BEAT_MID_ONE_BAR) - EXPECTED_DRUM_ST_PITCHES[1]).abs()
                < PARAM_TOLERANCE_F32
            && (lane_curve.value_at_beat(BEAT_END_ONE_BAR) - EXPECTED_DRUM_ST_PITCHES[3]).abs()
                < PARAM_TOLERANCE_F32
            && sib_bleed < SIB_BLEED_MAX_DIFF,
        "Song lane on kit_m failed or bled onto kick/hat: start={}, mid={}, end={}, bleed={sib_bleed}",
        lane_curve.value_at_beat(BEAT_ZERO),
        lane_curve.value_at_beat(BEAT_MID_ONE_BAR),
        lane_curve.value_at_beat(BEAT_END_ONE_BAR)
    );
}

#[test]
fn r11_f01_polysynth_semitone_pitch_macro_static_set_sweep_and_song_lane() {
    let neutral_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro bend_m = 0.5 {\n\
            r.pitch: -12st..12st\n\
        }\n\
        r = TinePiano()\n\
        #s1 1bar {\n    r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let (c4_l, _, c4_g) = compile_clean_and_render_stereo(neutral_src, HALF_SEC);
    let c4_pitch = serialized_node_param(&c4_g, "r", "pitch");
    let c4_f0 = peak_fundamental_hz(
        &c4_l,
        RHODES_NOTE_START_SECS,
        RHODES_NOTE_END_SECS,
        SCAN_MIN_HZ,
        SCAN_C4_MAX_HZ,
    );
    assert!(
        (c4_pitch - POLY_RATIO_NEUTRAL).abs() < PARAM_TOLERANCE_F32
            && (c4_f0 - C4_FUNDAMENTAL_HZ).abs() < C4_TOLERANCE_HZ,
        "Order-4 bend_m=0.5 on TinePiano() expected pitch=1.0 & f0~261.6Hz, got pitch={c4_pitch:.4}, f0={c4_f0:.1}Hz"
    );

    let low_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro bend_m = 0.5 {\n\
            r.pitch: -12st..12st\n\
        }\n\
        r = TinePiano()\n\
        #s1 1bar {\n\
            bend_m = 0.0\n\
            r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (c3_l, _, c3_g) = compile_clean_and_render_stereo(low_src, HALF_SEC);
    let c3_pitch = serialized_node_param(&c3_g, "r", "pitch");
    let c3_f0 = peak_fundamental_hz(
        &c3_l,
        RHODES_NOTE_START_SECS,
        RHODES_NOTE_END_SECS,
        SCAN_MIN_HZ,
        SCAN_C3_MAX_HZ,
    );
    assert!(
        (c3_pitch - POLY_RATIO_MIN).abs() < PARAM_TOLERANCE_F32
            && (c3_f0 - C3_FUNDAMENTAL_HZ).abs() < C3_TOLERANCE_HZ,
        "bend_m=0.0 (-12st) expected pitch=0.5 & f0~130.8Hz, got pitch={c3_pitch:.4}, f0={c3_f0:.1}Hz"
    );

    let high_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro bend_m = 0.5 {\n\
            r.pitch: -12st..12st\n\
        }\n\
        r = TinePiano()\n\
        #s1 1bar {\n\
            bend_m = 1.0\n\
            r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (c5_l, _, c5_g) = compile_clean_and_render_stereo(high_src, HALF_SEC);
    let c5_pitch = serialized_node_param(&c5_g, "r", "pitch");
    let c5_f0 = peak_fundamental_hz(
        &c5_l,
        RHODES_NOTE_START_SECS,
        RHODES_NOTE_END_SECS,
        SCAN_MIN_HZ,
        SCAN_C5_MAX_HZ,
    );
    assert!(
        (c5_pitch - POLY_RATIO_MAX).abs() < PARAM_TOLERANCE_F32
            && (c5_f0 - C5_FUNDAMENTAL_HZ).abs() < C5_TOLERANCE_HZ,
        "bend_m=1.0 (+12st) expected pitch=2.0 & f0~523.25Hz, got pitch={c5_pitch:.4}, f0={c5_f0:.1}Hz"
    );

    assert_polysynth_semitone_macro_sweep_and_song_lane_per_octave();
}

fn assert_polysynth_semitone_macro_sweep_and_song_lane_per_octave() {
    let sweep_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro bend_m = 0.5 {\n\
            r.pitch: -12st..12st\n\
        }\n\
        r = TinePiano()\n\
        #s1 1bar {\n\
            bend_m 0.0 -> 1.0 over 1bar #lin\n\
            r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (_, _, sweep_g) = compile_clean_and_render_stereo(sweep_src, HALF_SEC);
    let sweep_ev = find_automate_event(&sweep_g, "r", "pitch", BEAT_ZERO);
    assert_eq!(
        sweep_ev
            .params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_HZ),
        "Expected PolySynth semitone ratio sweep event to carry unit=\"hz\""
    );
    let Some(sweep_seg) = AutomationSegment::from_event(sweep_ev) else {
        panic!("Expected AutomationSegment for PolySynth macro sweep");
    };
    let Some(sweep_curve) = parse_automation_event(sweep_ev) else {
        panic!("Expected AutomationCurve for PolySynth macro sweep");
    };
    assert!(
        (sweep_seg.from - POLY_RATIO_MIN).abs() < PARAM_TOLERANCE_F32
            && (sweep_seg.to - POLY_RATIO_MAX).abs() < PARAM_TOLERANCE_F32
            && (sweep_seg.value_at_beat(BEAT_MID_ONE_BAR) - POLY_RATIO_NEUTRAL).abs()
                < PARAM_TOLERANCE_F32
            && (sweep_curve.value_at_beat(BEAT_MID_ONE_BAR) - POLY_RATIO_NEUTRAL).abs()
                < PARAM_TOLERANCE_F32,
        "Sweep bend_m 0.0 -> 1.0 #lin must interpolate per-octave through 1.0 at beat 2.0: seg_mid={}, curve_mid={}",
        sweep_seg.value_at_beat(BEAT_MID_ONE_BAR),
        sweep_curve.value_at_beat(BEAT_MID_ONE_BAR)
    );

    let lane_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro bend_m = 0.5 {\n\
            r.pitch: -12st..12st\n\
        }\n\
        r = TinePiano()\n\
        #s1 1bar {\n    r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n\
        song {\n\
            #s1\n\
            bend_m 1: 0.0  2: 1.0 #lin\n\
        }\n";
    let (_, _, lane_g) = compile_clean_and_render_stereo(lane_src, HALF_SEC);
    let lane_ev = find_automate_event(&lane_g, "r", "pitch", BEAT_ZERO);
    let Some(lane_curve) = parse_automation_event(lane_ev) else {
        panic!("Expected AutomationCurve for PolySynth song macro lane");
    };
    assert!(
        (lane_curve.from - POLY_RATIO_MIN).abs() < PARAM_TOLERANCE_F32
            && (lane_curve.to - POLY_RATIO_MAX).abs() < PARAM_TOLERANCE_F32
            && (lane_curve.value_at_beat(BEAT_MID_ONE_BAR) - POLY_RATIO_NEUTRAL).abs()
                < PARAM_TOLERANCE_F32,
        "Song lane bend_m 1: 0.0 2: 1.0 #lin must interpolate per-octave through 1.0 at beat 2.0, got {}",
        lane_curve.value_at_beat(BEAT_MID_ONE_BAR)
    );
}

#[test]
fn r11_f02_normalized_unitless_drum_pitch_macro_interpolates_linearly_per_spec() {
    let macro_norm_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro kit_m = 0.5 {\n\
            drums.tom.pitch: 0.1..0.9\n\
        }\n\
        drums = Drum()\n\
        #s1 1bar {\n    drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let direct_norm_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum()\n\
        #s1 1bar {\n\
            drums.tom.pitch = 0.5\n\
            drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n";
    let (mn_l, mn_r, mn_g) = compile_clean_and_render_stereo(macro_norm_src, HALF_SEC);
    let (dn_l, dn_r, _) = compile_clean_and_render_stereo(direct_norm_src, HALF_SEC);
    let pad10_norm = serialized_node_param(&mn_g, "drums", "pad10_pitch");
    let norm_wav_diff = stereo_max_diff(&mn_l, &mn_r, &dn_l, &dn_r);
    let norm_map = mn_g.macro_bindings();
    let Some(norm_bindings) = norm_map.get("kit_m") else {
        panic!("Expected macro_bindings entry for `kit_m`");
    };
    assert_eq!(
        norm_bindings[0].scaling,
        MacroScalingKind::Linear,
        "Unitless normalized `drums.tom.pitch: 0.1..0.9` must use MacroScalingKind::Linear"
    );
    assert!(
        (pad10_norm - NORM_TOM_PITCH_MID).abs() < PARAM_TOLERANCE_F32
            && norm_wav_diff < WAV_PARITY_MAX_DIFF,
        "Expected linear pad10_pitch=0.5000 & wav_diff < 1e-4, got pad10_pitch={pad10_norm:.4}, wav_diff={norm_wav_diff:.6}"
    );

    let macro_hz_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro hz_m = 0.5 {\n\
            drums.tom.pitch: 80hz..180hz\n\
        }\n\
        drums = Drum()\n\
        #s1 1bar {\n    drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let direct_120hz_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum()\n\
        #s1 1bar {\n\
            drums.tom.pitch = 120hz\n\
            drums.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
        }\n";
    let (mh_l, mh_r, mh_g) = compile_clean_and_render_stereo(macro_hz_src, HALF_SEC);
    let (dh_l, dh_r, _) = compile_clean_and_render_stereo(direct_120hz_src, HALF_SEC);
    let pad10_hz = serialized_node_param(&mh_g, "drums", "pad10_pitch");
    let hz_wav_diff = stereo_max_diff(&mh_l, &mh_r, &dh_l, &dh_r);
    let hz_map = mh_g.macro_bindings();
    let Some(hz_bindings) = hz_map.get("hz_m") else {
        panic!("Expected macro_bindings entry for `hz_m`");
    };
    assert_eq!(
        hz_bindings[0].scaling,
        MacroScalingKind::LogHz,
        "Explicit Hz bounds `drums.tom.pitch: 80hz..180hz` must preserve MacroScalingKind::LogHz"
    );
    assert!(
        (pad10_hz - LOG_HZ_TOM_120HZ_NORM).abs() < PARAM_TOLERANCE_F32
            && hz_wav_diff < WAV_PARITY_MAX_DIFF,
        "Expected LogHz midpoint 120Hz -> pad10_pitch=0.4000 & wav_diff < 1e-4, got pad10_pitch={pad10_hz:.4}, wav_diff={hz_wav_diff:.6}"
    );
}
