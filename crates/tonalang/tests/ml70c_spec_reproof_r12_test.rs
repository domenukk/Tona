//! `ML.70c` Round-12 Gate R regression suite covering `R12-F01` .. `R12-F04`:
//! - `R12-F01`: `song` automation lanes scale `cent`/`cents` (`* 0.01`) and `octave`/`octaves`
//!   (`* 12.0`) across `Drum()`, `PolySynth` (`TinePiano()`, `Saw()`), `Synth()`, and `Sample(...)`
//!   without `100x` semitone inflation or `f32::INFINITY` overflow.
//! - `R12-F02`: Performance `macro` evaluation on chained FX tracks (`TinePiano().lpf().reverb()`)
//!   targets only the resolved owning node without clobbering root `PolySynth` in Order-4,
//!   clobbering tail `Reverb` in Order-5, or emitting duplicate `automate` events in `song` lanes.
//! - `R12-F03`: `CompiledGraph::param_at_beat` honors `"unit": "hz"` and `"unit": "db"` on
//!   scheduled `automate` events across both `#section` sweeps and `song` lanes.
//! - `R12-F04`: `Evaluator::resolve_lane_section_overlap` splits overlapping `#section` ramps
//!   using `AutomationSegment` with `0`-discontinuity parity across `#smooth` (`SCurve`) and all
//!   `8` `AutomationShape` curves while preserving `"unit": "hz"`.

use std::io::Write;

use tonalang::{
    automation_shape::{AutomationSegment, db_ramp_value_to_linear},
    compile, compile_to_serialized_graph,
    runtime::{AudioRuntime, types::parse_automation_event},
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const WAV_SAMPLE_RATE_HZ: u32 = 48_000;
const WAV_CHANNELS_MONO: u16 = 1;
const WAV_BITS_16: u16 = 16;
const WAV_BITS_PER_BYTE: u16 = 8;
const WAV_PCM_FORMAT: u16 = 1;
const WAV_FMT_CHUNK_SIZE: u32 = 16;
const WAV_RIFF_HEADER_EXTRA: u32 = 36;
const WAV_HEADER_BYTES: usize = 44;
const SINE_TEST_FREQ_HZ: f64 = 440.0;
const SINE_TEST_GAIN: f64 = 0.8;
const PCM16_MAX: f64 = 32_767.0;
const PCM16_MIN: f64 = -32_768.0;

const HALF_SEC: f32 = 0.5;
const ONE_SEC: f32 = 1.0;
const ONE_BAR_SECS: f32 = 2.0;

const BEAT_ZERO: f64 = 0.0;
const BEAT_ONE: f64 = 1.0;
const BEAT_MID_ONE_BAR: f64 = 2.0;
const BEAT_THREE: f64 = 3.0;
const BEAT_END_ONE_BAR: f64 = 4.0;
const BEAT_EPSILON: f64 = 1.0e-4;

const TOL_F32: f32 = 1.0e-4;
const TOL_F64: f64 = 1.0e-4;
const TOL_DB_LIN_F64: f64 = 1.0e-3;
const TOL_SPLIT_F32: f32 = 1.0e-5;
const TOL_CUTOFF_HZ: f32 = 0.5;
const ORDER_PARITY_MAX_DIFF: f32 = 1.0e-6;

const DRUM_NEUTRAL: f32 = 0.5;
const DRUM_MIN_NORM: f32 = 0.0;
const DRUM_MAX_NORM: f32 = 1.0;
const DRUM_MINUS_50C: f32 = 0.479_166_66;
const DRUM_PLUS_50C: f32 = 0.520_833_3;

const POLY_RATIO_MIN_OCT: f32 = 0.5;
const POLY_RATIO_NEUTRAL: f32 = 1.0;
const POLY_RATIO_MAX_OCT: f32 = 2.0;
const POLY_RATIO_MINUS_50C: f32 = 0.971_531_9;
const POLY_RATIO_PLUS_50C: f32 = 1.029_302_2;

const ST_MINUS_HALF: f32 = -0.5;
const ST_ZERO: f32 = 0.0;
const ST_PLUS_HALF: f32 = 0.5;
const ST_MINUS_OCTAVE: f32 = -12.0;
const ST_PLUS_OCTAVE: f32 = 12.0;

const RHODES_BODY_CUTOFF_HZ: f32 = 2_400.0;
const DB_MINUS_12: f32 = -12.0;
const DB_MINUS_6: f32 = -6.0;
const UNITY_LINEAR_GAIN: f64 = 1.0;

const SCURVE_SPLIT_LEFT_TO: f32 = 0.620_928_9;
const SCURVE_SPLIT_RIGHT_FROM: f32 = 1.610_490_3;

const ALL_EIGHT_CURVE_TAGS: [&str; 8] = [
    "lin", "exp", "log", "sine", "smooth", "ease_in", "ease_out", "step",
];

const EVENT_AUTOMATE: &str = "automate";
const KEY_PARAMETER: &str = "parameter";
const KEY_UNIT: &str = "unit";
const UNIT_HZ: &str = "hz";

#[must_use]
fn ensure_temp_sine_440_wav() -> String {
    let wav_path = std::env::temp_dir().join("ml70c_r12_sine_440hz.wav");
    if !wav_path.exists() {
        let num_samples = WAV_SAMPLE_RATE_HZ;
        let bytes_per_sample = WAV_BITS_16 / WAV_BITS_PER_BYTE;
        let block_align = WAV_CHANNELS_MONO * bytes_per_sample;
        let byte_rate = WAV_SAMPLE_RATE_HZ * u32::from(block_align);
        let data_bytes = num_samples * u32::from(block_align);
        let mut buf = Vec::with_capacity(WAV_HEADER_BYTES + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(WAV_RIFF_HEADER_EXTRA + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&WAV_FMT_CHUNK_SIZE.to_le_bytes());
        buf.extend_from_slice(&WAV_PCM_FORMAT.to_le_bytes());
        buf.extend_from_slice(&WAV_CHANNELS_MONO.to_le_bytes());
        buf.extend_from_slice(&WAV_SAMPLE_RATE_HZ.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&WAV_BITS_16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for idx in 0..num_samples {
            let t = f64::from(idx) / f64::from(WAV_SAMPLE_RATE_HZ);
            let s = (core::f64::consts::TAU * SINE_TEST_FREQ_HZ * t).sin() * SINE_TEST_GAIN;
            let pcm = (s * PCM16_MAX).round().clamp(PCM16_MIN, PCM16_MAX) as i16;
            buf.extend_from_slice(&pcm.to_le_bytes());
        }
        let mut file =
            std::fs::File::create(&wav_path).expect("create temporary 440Hz WAV fixture");
        file.write_all(&buf)
            .expect("write temporary 440Hz WAV fixture");
    }
    wav_path.to_string_lossy().into_owned()
}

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
        "Expected 0 errors, got: {errors:?}\nScript:\n{script}"
    );
    if !allow_warnings {
        assert!(
            warnings.is_empty(),
            "Expected 0 warnings, got: {warnings:?}\nScript:\n{script}"
        );
    }
    let graph = res.graph.expect("Expected compiled graph");
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, graph, warnings)
}

#[must_use]
fn serialized_node_param(graph: &CompiledGraph, node_name: &str, param_key: &str) -> f32 {
    let (serialized, id_map) = compile_to_serialized_graph(graph);
    let node_id = id_map
        .get(node_name)
        .unwrap_or_else(|| panic!("Missing node `{node_name}` in serialized id_map"));
    let node = serialized
        .nodes
        .get(node_id)
        .unwrap_or_else(|| panic!("Missing serialized node for `{node_name}`"));
    *node
        .parameters
        .get(param_key)
        .unwrap_or_else(|| panic!("Missing parameter `{param_key}` on `{node_name}`"))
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
fn stereo_max_diff(al: &[f32], ar: &[f32], bl: &[f32], br: &[f32]) -> f32 {
    let diff_l = al
        .iter()
        .zip(bl.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max);
    let diff_r = ar
        .iter()
        .zip(br.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max);
    diff_l.max(diff_r)
}

#[test]
fn r12_f01_song_automation_lanes_scale_cents_and_octaves_across_drum_polysynth_synth_and_sample() {
    assert_drum_and_polysynth_cents_and_octaves_lanes();
    assert_synth_and_sample_cents_and_octaves_lanes();
}

fn assert_drum_and_polysynth_cents_and_octaves_lanes() {
    let drum_and_poly_cents = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum()\n\
        r = TinePiano()\n\
        sw = Saw()\n\
        #s1 1bar {\n\
            drums.tom [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            r [_ _ _ _  _ _ _ _  C4 _ _ _  _ _ _ _]\n\
            sw [_ _ _ _  _ _ _ _  C4 _ _ _  _ _ _ _]\n\
        }\n\
        song {\n\
            #s1\n\
            drums.tom.pitch 1: -50cents  2: 50cents #lin\n\
            r.pitch 1: -50cents  2: 50cents #lin\n\
            sw.pitch 1: -1200cents  2: 1200cents #lin\n\
        }\n";
    let (l, r, g, _) = compile_and_render(drum_and_poly_cents, ONE_BAR_SECS, false);
    assert!(
        l.iter().chain(r.iter()).all(|s| s.is_finite()),
        "PolySynth -1200cents..1200cents rendered non-finite audio samples"
    );

    let drum_c = parse_automation_event(find_automate_event(&g, "drums", "tom.pitch", BEAT_ZERO))
        .expect("Drum cents AutomationCurve");
    assert!(
        (drum_c.from - DRUM_MINUS_50C).abs() < TOL_F32
            && (drum_c.value_at_beat(BEAT_MID_ONE_BAR) - DRUM_NEUTRAL).abs() < TOL_F32
            && (drum_c.to - DRUM_PLUS_50C).abs() < TOL_F32,
        "Drum song lane -50cents..50cents expected ({DRUM_MINUS_50C:.5} -> {DRUM_PLUS_50C:.5}), got ({:.5} -> {:.5})",
        drum_c.from,
        drum_c.to
    );

    let r_ev = find_automate_event(&g, "r", "pitch", BEAT_ZERO);
    let sw_ev = find_automate_event(&g, "sw", "pitch", BEAT_ZERO);
    assert_eq!(
        r_ev.params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_HZ)
    );
    assert_eq!(
        sw_ev
            .params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_HZ)
    );
    let r_c = parse_automation_event(r_ev).expect("Rhodes cents AutomationCurve");
    let sw_c = parse_automation_event(sw_ev).expect("Saw cents AutomationCurve");
    let sw_mid = sw_c.value_at_beat(BEAT_MID_ONE_BAR);
    assert!(
        (r_c.from - POLY_RATIO_MINUS_50C).abs() < TOL_F32
            && (r_c.value_at_beat(BEAT_MID_ONE_BAR) - POLY_RATIO_NEUTRAL).abs() < TOL_F32
            && (r_c.to - POLY_RATIO_PLUS_50C).abs() < TOL_F32
            && sw_mid.is_finite()
            && (sw_c.from - POLY_RATIO_MIN_OCT).abs() < TOL_F32
            && (sw_mid - POLY_RATIO_NEUTRAL).abs() < TOL_F32
            && (sw_c.to - POLY_RATIO_MAX_OCT).abs() < TOL_F32,
        "PolySynth cents lanes failed: r=({:.5}->{:.5}), sw=({:e}->{:e}, mid={sw_mid})",
        r_c.from,
        r_c.to,
        sw_c.from,
        sw_c.to
    );

    let oct_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum()\n\
        r = TinePiano()\n\
        #s1 1bar {\n    drums.tom [X _ _ _]\n    r [C4 _ _ _]\n}\n\
        song {\n\
            #s1\n\
            drums.tom.pitch 1: -1octave  2: 1octave #lin\n\
            r.pitch 1: -1octave  2: 1octave #lin\n\
        }\n";
    let (_, _, g_oct, _) = compile_and_render(oct_src, HALF_SEC, false);
    let d_oct =
        parse_automation_event(find_automate_event(&g_oct, "drums", "tom.pitch", BEAT_ZERO))
            .expect("Drum octave AutomationCurve");
    let r_oct = parse_automation_event(find_automate_event(&g_oct, "r", "pitch", BEAT_ZERO))
        .expect("Rhodes octave AutomationCurve");
    assert!(
        (d_oct.from - DRUM_MIN_NORM).abs() < TOL_F32
            && (d_oct.to - DRUM_MAX_NORM).abs() < TOL_F32
            && (r_oct.from - POLY_RATIO_MIN_OCT).abs() < TOL_F32
            && (r_oct.value_at_beat(BEAT_MID_ONE_BAR) - POLY_RATIO_NEUTRAL).abs() < TOL_F32
            && (r_oct.to - POLY_RATIO_MAX_OCT).abs() < TOL_F32,
        "Octave song lanes on Drum/Rhodes failed: d=({}->{}), r=({}->{}, mid={})",
        d_oct.from,
        d_oct.to,
        r_oct.from,
        r_oct.to,
        r_oct.value_at_beat(BEAT_MID_ONE_BAR)
    );
}

fn assert_synth_and_sample_cents_and_octaves_lanes() {
    let wav_path = ensure_temp_sine_440_wav();
    let cents_src = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Synth()\n\
         smp = Sample(\"{wav_path}\")\n\
         #s1 1bar {{\n    syn [C4:4 _ _ _]\n    smp [C4:4 _ _ _]\n}}\n\
         song {{\n\
             #s1\n\
             syn.pitch 1: -50cents  2: 50cents #lin\n\
             smp.pitch 1: -50cents  2: 50cents #lin\n\
         }}\n"
    );
    let (_, _, g_cents, _) = compile_and_render(&cents_src, HALF_SEC, false);
    let syn_c = parse_automation_event(find_automate_event(&g_cents, "syn", "pitch", BEAT_ZERO))
        .expect("Synth cents AutomationCurve");
    let smp_c = parse_automation_event(find_automate_event(&g_cents, "smp", "pitch", BEAT_ZERO))
        .expect("Sample cents AutomationCurve");
    assert!(
        (syn_c.from - ST_MINUS_HALF).abs() < TOL_F32
            && (syn_c.value_at_beat(BEAT_MID_ONE_BAR) - ST_ZERO).abs() < TOL_F32
            && (syn_c.to - ST_PLUS_HALF).abs() < TOL_F32
            && (smp_c.from - ST_MINUS_HALF).abs() < TOL_F32
            && (smp_c.value_at_beat(BEAT_MID_ONE_BAR) - ST_ZERO).abs() < TOL_F32
            && (smp_c.to - ST_PLUS_HALF).abs() < TOL_F32,
        "Synth/Sample cents lanes expected (-0.5 -> +0.5), got syn=({}->{}), smp=({}->{})",
        syn_c.from,
        syn_c.to,
        smp_c.from,
        smp_c.to
    );

    let oct_src = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Synth()\n\
         smp = Sample(\"{wav_path}\")\n\
         #s1 1bar {{\n    syn [C4:4 _ _ _]\n    smp [C4:4 _ _ _]\n}}\n\
         song {{\n\
             #s1\n\
             syn.pitch 1: -1octave  2: 1octave #lin\n\
             smp.pitch 1: -1octave  2: 1octave #lin\n\
         }}\n"
    );
    let (_, _, g_oct, _) = compile_and_render(&oct_src, HALF_SEC, false);
    let syn_o = parse_automation_event(find_automate_event(&g_oct, "syn", "pitch", BEAT_ZERO))
        .expect("Synth octave AutomationCurve");
    let smp_o = parse_automation_event(find_automate_event(&g_oct, "smp", "pitch", BEAT_ZERO))
        .expect("Sample octave AutomationCurve");
    assert!(
        (syn_o.from - ST_MINUS_OCTAVE).abs() < TOL_F32
            && (syn_o.to - ST_PLUS_OCTAVE).abs() < TOL_F32
            && (smp_o.from - ST_MINUS_OCTAVE).abs() < TOL_F32
            && (smp_o.to - ST_PLUS_OCTAVE).abs() < TOL_F32,
        "Synth/Sample octave lanes expected (-12 -> +12), got syn=({}->{}), smp=({}->{})",
        syn_o.from,
        syn_o.to,
        smp_o.from,
        smp_o.to
    );
}

#[test]
fn r12_f02_chained_fx_order4_and_order5_macros_do_not_clobber_sibling_chain_nodes() {
    let stage_o4 = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro fx_m = 0.5 {\n\
            r.lpf.cutoff: 400hz..4000hz\n\
            r.reverb.mix: 0.1..0.7\n\
        }\n\
        r = TinePiano().lpf(3000hz).reverb(0.4)\n\
        #s1 1bar {\n    r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let stage_o5 = "bpm: 120\nmastering: #raw\nautomix: off\n\
        r = TinePiano().lpf(3000hz).reverb(0.4)\n\
        macro fx_m = 0.5 {\n\
            r.lpf.cutoff: 400hz..4000hz\n\
            r.reverb.mix: 0.1..0.7\n\
        }\n\
        #s1 1bar {\n    r [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let (so4_l, so4_r, g_so4, _) = compile_and_render(stage_o4, HALF_SEC, false);
    let (so5_l, so5_r, g_so5, _) = compile_and_render(stage_o5, HALF_SEC, false);
    let poly_cut_o4 = serialized_node_param(&g_so4, "r", "cutoff");
    let poly_cut_o5 = serialized_node_param(&g_so5, "r", "cutoff");
    let stage_wav_diff = stereo_max_diff(&so4_l, &so4_r, &so5_l, &so5_r);
    assert!(
        (poly_cut_o4 - RHODES_BODY_CUTOFF_HZ).abs() < TOL_CUTOFF_HZ
            && (poly_cut_o5 - RHODES_BODY_CUTOFF_HZ).abs() < TOL_CUTOFF_HZ
            && stage_wav_diff < ORDER_PARITY_MAX_DIFF,
        "Order-4 stage macro clobbered root PolySynth cutoff or diverged from Order-5: o4_cut={poly_cut_o4}, o5_cut={poly_cut_o5}, wav_diff={stage_wav_diff}"
    );

    let dec_o4 = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro dec_m = 0.1 {\n    r.decay: 100ms..900ms\n}\n\
        r = TinePiano().lpf(3000hz).reverb(0.4)\n\
        #s1 1bar {\n    r [C4:1 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let dec_o5 = "bpm: 120\nmastering: #raw\nautomix: off\n\
        r = TinePiano().lpf(3000hz).reverb(0.4)\n\
        macro dec_m = 0.1 {\n    r.decay: 100ms..900ms\n}\n\
        #s1 1bar {\n    r [C4:1 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let (do4_l, do4_r, g_do4, _) = compile_and_render(dec_o4, ONE_SEC, false);
    let (do5_l, do5_r, g_do5, _) = compile_and_render(dec_o5, ONE_SEC, false);
    let rev_dec_o4 = g_do4
        .nodes
        .values()
        .find(|n| n.module_type == "Reverb")
        .and_then(|n| n.params.get("decay"));
    let rev_dec_o5 = g_do5
        .nodes
        .values()
        .find(|n| n.module_type == "Reverb")
        .and_then(|n| n.params.get("decay"));
    let dec_wav_diff = stereo_max_diff(&do4_l, &do4_r, &do5_l, &do5_r);
    assert!(
        rev_dec_o4.is_none() && rev_dec_o5.is_none() && dec_wav_diff < ORDER_PARITY_MAX_DIFF,
        "Order-5 `r.decay` macro clobbered tail Reverb decay or diverged from Order-4: o4={rev_dec_o4:?}, o5={rev_dec_o5:?}, wav_diff={dec_wav_diff}"
    );

    let lane_stage = "bpm: 120\nmastering: #raw\nautomix: off\n\
        r = TinePiano().lpf(3000hz).reverb(0.4)\n\
        macro fx_m = 0.5 {\n    r.lpf.cutoff: 400hz..4000hz\n}\n\
        #s1 1bar {\n    r [C4 _ _ _]\n}\n\
        song {\n\
            #s1\n\
            fx_m 1: 0.0  2: 1.0 #lin\n\
        }\n";
    let (_, _, g_lane, _) = compile_and_render(lane_stage, HALF_SEC, false);
    let lpf_auto_count = g_lane
        .events
        .iter()
        .filter(|ev| ev.event_type == EVENT_AUTOMATE && ev.target_id.contains("lpf"))
        .count();
    let root_auto_count = g_lane
        .events
        .iter()
        .filter(|ev| ev.event_type == EVENT_AUTOMATE && ev.target_id == "r")
        .count();
    assert!(
        lpf_auto_count == 1 && root_auto_count == 0,
        "Song macro lane on `r.lpf.cutoff` must automate only `.lpf` stage (got lpf={lpf_auto_count}, root={root_auto_count})"
    );
}

#[test]
fn r12_f03_compiled_graph_param_at_beat_honors_unit_hz_and_db_sweeps() {
    let sec_hz_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro inv_r = 0.5 {\n    r.pitch: 12st..-12st\n}\n\
        r = TinePiano()\n\
        #s1 1bar {\n\
            inv_r 0.0 -> 1.0 over 1bar #lin\n\
            r [C4 _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let lane_hz_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro inv_r = 0.5 {\n    r.pitch: 12st..-12st\n}\n\
        r = TinePiano()\n\
        #s1 1bar {\n    r [C4 _ _ _]\n}\n\
        song {\n\
            #s1\n\
            inv_r 1: 0.0  2: 1.0 #lin\n\
        }\n";
    let (_, _, g_sec_hz, _) = compile_and_render(sec_hz_src, HALF_SEC, false);
    let (_, _, g_lane_hz, _) = compile_and_render(lane_hz_src, HALF_SEC, false);
    for (label, g) in [("section", &g_sec_hz), ("song_lane", &g_lane_hz)] {
        let p0 = g
            .param_at_beat("r", "pitch", BEAT_ZERO)
            .expect("pitch at 0.0");
        let p_mid = g
            .param_at_beat("r", "pitch", BEAT_MID_ONE_BAR)
            .expect("pitch at 2.0");
        let p_end = g
            .param_at_beat("r", "pitch", BEAT_END_ONE_BAR)
            .expect("pitch at 4.0");
        assert!(
            (p0 - f64::from(POLY_RATIO_MAX_OCT)).abs() < TOL_F64
                && (p_mid - f64::from(POLY_RATIO_NEUTRAL)).abs() < TOL_F64
                && (p_end - f64::from(POLY_RATIO_MIN_OCT)).abs() < TOL_F64,
            "param_at_beat ({label}) ignored unit=\"hz\": expected (2.0, 1.0, 0.5), got ({p0:.4}, {p_mid:.4}, {p_end:.4})"
        );
    }

    let sec_db_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth()\n\
        #s1 1bar {\n\
            syn.gain -12db -> 0db over 1bar #lin\n\
            syn [C4:4 _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let lane_db_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro gm = 0.5 {\n    syn.gain: -12db..0db\n}\n\
        syn = Synth()\n\
        #s1 1bar {\n    syn [C4:4 _ _ _]\n}\n\
        song {\n\
            #s1\n\
            gm 1: 0.0  2: 1.0 #lin\n\
        }\n";
    let (_, _, g_sec_db, _) = compile_and_render(sec_db_src, HALF_SEC, false);
    let (_, _, g_lane_db, _) = compile_and_render(lane_db_src, HALF_SEC, false);
    let exp_m12_lin = f64::from(db_ramp_value_to_linear(DB_MINUS_12));
    let exp_m6_lin = f64::from(db_ramp_value_to_linear(DB_MINUS_6));
    for (label, g) in [("section_db", &g_sec_db), ("lane_db", &g_lane_db)] {
        let g0 = g
            .param_at_beat("syn", "gain", BEAT_ZERO)
            .expect("gain at 0.0");
        let g_mid = g
            .param_at_beat("syn", "gain", BEAT_MID_ONE_BAR)
            .expect("gain at 2.0");
        let g_end = g
            .param_at_beat("syn", "gain", BEAT_END_ONE_BAR)
            .expect("gain at 4.0");
        assert!(
            (g0 - exp_m12_lin).abs() < TOL_DB_LIN_F64
                && (g_mid - exp_m6_lin).abs() < TOL_DB_LIN_F64
                && (g_end - UNITY_LINEAR_GAIN).abs() < TOL_DB_LIN_F64,
            "param_at_beat ({label}) failed unit=\"db\" linear conversion: got ({g0:.5}, {g_mid:.5}, {g_end:.5})"
        );
    }
}

#[test]
fn r12_f04_resolve_lane_section_overlap_matches_runtime_scurve_and_all_8_shapes() {
    for surface_tag in ["smooth", "lin", "exp", "step"] {
        let unsplit_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\nr = TinePiano()\n\
             #s1 1bar {{\n\
                 r.pitch -12st -> 12st over 1bar #{surface_tag}\n\
                 r [C4 _ _ _]\n\
             }}\n\
             song {{\n    #s1\n}}\n"
        );
        let split_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\nr = TinePiano()\n\
             #s1 1bar {{\n\
                 r.pitch -12st -> 12st over 1bar #{surface_tag}\n\
                 r [C4 _ _ _]\n\
             }}\n\
             song {{\n\
                 #s1\n\
                 r.pitch 1.2: 0st  1.4: 6st #lin\n\
             }}\n"
        );
        assert_overlap_split_matches_unsplit(&unsplit_src, &split_src, surface_tag);
    }

    let base_src = "bpm: 120\nmastering: #raw\nautomix: off\nr = TinePiano()\n\
        #s1 1bar {\n    r.pitch -12st -> 12st over 1bar #smooth\n    r [C4 _ _ _]\n}\n\
        song {\n    #s1\n}\n";
    let (_, _, g_base, _) = compile_and_render(base_src, HALF_SEC, false);
    let template_ev = find_automate_event(&g_base, "r", "pitch", BEAT_ZERO);
    for curve_name in ALL_EIGHT_CURVE_TAGS {
        let mut ev = template_ev.clone();
        ev.params
            .insert("curve".to_string(), serde_json::Value::from(curve_name));
        let seg1 = AutomationSegment::from_event(&ev).expect("decode segment");
        let roundtrip_ev = seg1.to_event();
        let seg2 = AutomationSegment::from_event(&roundtrip_ev).expect("decode roundtrip segment");
        let rt_curve = parse_automation_event(&ev).expect("runtime curve");
        assert!(
            seg1.is_log_hz()
                && seg2.is_log_hz()
                && roundtrip_ev
                    .params
                    .get(KEY_UNIT)
                    .and_then(serde_json::Value::as_str)
                    == Some(UNIT_HZ)
                && (seg1.value_at_beat(BEAT_ONE) - rt_curve.value_at_beat(BEAT_ONE)).abs()
                    < TOL_SPLIT_F32
                && (seg1.value_at_beat(BEAT_MID_ONE_BAR) - seg2.value_at_beat(BEAT_MID_ONE_BAR))
                    .abs()
                    < TOL_SPLIT_F32
                && (seg1.value_at_beat(BEAT_THREE) - rt_curve.value_at_beat(BEAT_THREE)).abs()
                    < TOL_SPLIT_F32,
            "8-shape AutomationSegment round-trip / runtime parity failed for {curve_name}"
        );
    }
}

fn assert_overlap_split_matches_unsplit(unsplit_src: &str, split_src: &str, label: &str) {
    let (_, _, g_unsplit, _) = compile_and_render(unsplit_src, HALF_SEC, false);
    let (_, _, g_split, warns) = compile_and_render(split_src, HALF_SEC, true);
    assert!(!warns.is_empty(), "Expected overlap warning for {label}");

    let unsplit_c =
        parse_automation_event(find_automate_event(&g_unsplit, "r", "pitch", BEAT_ZERO))
            .expect("unsplit AutomationCurve");
    let left_ev = find_automate_event(&g_split, "r", "pitch", BEAT_ZERO);
    let right_ev = find_automate_event(&g_split, "r", "pitch", BEAT_THREE);
    assert_eq!(
        left_ev
            .params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_HZ),
        "Left split half dropped unit=\"hz\" for {label}"
    );
    assert_eq!(
        right_ev
            .params
            .get(KEY_UNIT)
            .and_then(serde_json::Value::as_str),
        Some(UNIT_HZ),
        "Right split half dropped unit=\"hz\" for {label}"
    );

    let left_c = parse_automation_event(left_ev).expect("left split AutomationCurve");
    let right_c = parse_automation_event(right_ev).expect("right split AutomationCurve");
    let exp_b1 = unsplit_c.value_at_beat(BEAT_ONE);
    let exp_b3 = unsplit_c.value_at_beat(BEAT_THREE);
    assert!(
        (left_c.to - exp_b1).abs() < TOL_SPLIT_F32 && (right_c.from - exp_b3).abs() < TOL_SPLIT_F32,
        "Split boundary mismatch for {label}: left.to={:.6} (exp {exp_b1:.6}), right.from={:.6} (exp {exp_b3:.6})",
        left_c.to,
        right_c.from
    );
    if label == "smooth" {
        assert!(
            (left_c.to - SCURVE_SPLIT_LEFT_TO).abs() < TOL_SPLIT_F32
                && (right_c.from - SCURVE_SPLIT_RIGHT_FROM).abs() < TOL_SPLIT_F32,
            "#smooth split failed exact SCurve targets: left.to={:.6} (exp {SCURVE_SPLIT_LEFT_TO:.6}), right.from={:.6} (exp {SCURVE_SPLIT_RIGHT_FROM:.6})",
            left_c.to,
            right_c.from
        );
    }
}
