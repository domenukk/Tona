//! `ML.70c` Round-42 Gate R regression suite covering `R42-F01` .. `R42-F06`:
//! - `R42-F01`: Multi-surface `drive` scaling parity (`1.0 + d` on `[0.0 ..= 1.0]`, monotonic
//!   at `d = 1.0 -> 2.0`) across `Bass(drive:)`, `LadderFilter(drive:)`, section `=` snaps,
//!   step locks + baseline restore, `song {}` lanes, section ramps, and `update_parameter_live`.
//! - `R42-F02`: Fractional step division `/N` across `.follow(harmony, [1 ~/2 _/2 5/2 _/2])`,
//!   nested subdivisions `[[C4 ~/2 _/2] [G4 +2/2 _/2]]`, parenthesized modified walks
//!   `[C4 (+2@0.8)/2 _/2]`, and chained divisions `[C4/2/2 E4/4 G4/2 _/4]`.
//! - `R42-F03`: Unfiltered `Noise`, `Additive`, and `Modal` tracks cloned with `drive:` and
//!   `res:`/`resonance:` overrides attach `{name}_filter`, wire inline LFOs, and strip non-native
//!   filter keys from the cloned root node.
//! - `R42-F04`: `schedule_looped_clip_events` evaluates truncated `#smooth`, `#log`, and dB
//!   `#smooth` section ramps along the exact prefix of the original curve span.
//! - `R42-F05`: Symbol-tag lenses on `.pitch_lock(...)`, `Formant(vowel:)`, and `.arp(..., mode:)`
//!   return exclusively canonical compilation-clean `#tag` candidates without `#overdrive`.
//! - `R42-F06`: `PolySynth` / `Bass` accepts the `[0.0 ..= 10.0]` `drive` domain (`2.5`) across
//!   constructors, lanes, snaps, and step locks while rejecting `drive > 10.0`.

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile, format_script,
    formatter::tona_fmt,
    lens::values::{InCodeTokenKind, apply_tag_selection, extract_in_code_values},
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_HALF_BEAT_120BPM_48K: usize = 12_000;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const FRAMES_NINE_BEATS_120BPM_48K: usize = 216_000;
const BEAT_9_95_FRAMES_120BPM_48K: usize = 9 * FRAMES_ONE_BEAT_120BPM_48K + 22_800;
const FRAMES_TWELVE_BEATS_120BPM_48K: usize = 288_000;

const ZERO_F32: f32 = 0.0;
const ZERO_F64: f64 = 0.0;
const HALF_F32: f32 = 0.5;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MAX_BLEED_RMS: f32 = 1.5e-4;
const PCM_FMT_TOL: f32 = 1.0e-6;
const PARAM_TOL: f32 = 0.05;
const RAMP_ENDPOINT_TOL: f32 = 0.08;
const RAMP_PREFIX_REL_TOL: f32 = 0.01;
const RAMP_PREFIX_ABS_TOL: f32 = 2.0e-3;
const STEP_DUR_TOL: f64 = 1.0e-3;
const VELOCITY_TOL: f64 = 1.0e-3;
const MONOTONIC_EPS: f32 = 1.0e-4;

const NORM_DRIVE_SWEEP: [f32; 4] = [0.0, 0.25, 0.75, 1.0];
const EXPECTED_LOCK_BASELINE_DRIVE: f32 = 1.25;
const EXPECTED_RAMP_END_DRIVE_20: f32 = 2.00;
const EXPECTED_CLONE_DRIVE_14: f32 = 1.40;
const HIGH_LADDER_DRIVE_25: f32 = 2.50;
const EXPECTED_POLYSYNTH_SAT_AT_25: f64 = 0.875;
const EXPECTED_MODIFIED_WALK_VEL: f64 = 0.80;
const EXPECTED_TIE_SUB_DUR_MIN: f64 = 0.14;
const EXPECTED_QUARTER_SUB_DUR: f64 = 0.0625;
const SENTINEL_MISSING_PARAM: f32 = -1.0;

fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    ((sum_sq / (samples.len() as f64)).sqrt()) as f32
}

fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_F32 * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

fn max_abs_diff(lhs: &[f32], rhs: &[f32]) -> f32 {
    lhs.iter()
        .zip(rhs)
        .map(|(&a, &b)| (a - b).abs())
        .fold(ZERO_F32, f32::max)
}

fn blocking_diagnostics(src: &str) -> (Option<CompiledGraph>, Vec<String>) {
    let result = compile(src);
    let issues = result
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} [{}] {}", d.line, d.column, d.severity, d.message))
        .collect();
    (result.graph, issues)
}

fn compile_clean_str(src: &str) -> CompiledGraph {
    let (graph_opt, issues) = blocking_diagnostics(src);
    assert!(
        issues.is_empty(),
        "Expected zero blocking diagnostics, got: {issues:?}\nSource:\n{src}"
    );
    graph_opt.expect("Expected CompiledGraph from clean source")
}

fn render_stereo(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|x| x.is_finite()),
        "Rendered non-finite audio samples"
    );
    stereo
}

fn read_live_param(rt: &AudioRuntime, node_name: &str, param_name: &str) -> f32 {
    let Some(&node_id) = rt.name_to_node_id.get(node_name) else {
        return SENTINEL_MISSING_PARAM;
    };
    let Some(&dense_idx) = rt.context.state.node_id_to_dense.get(&node_id) else {
        return SENTINEL_MISSING_PARAM;
    };
    let Some(Some(node)) = rt.context.state.nodes.get(dense_idx) else {
        return SENTINEL_MISSING_PARAM;
    };
    node.get_parameter(param_name)
        .and_then(|v| v.as_control())
        .unwrap_or(SENTINEL_MISSING_PARAM)
}

fn collect_note_events(
    graph: &CompiledGraph,
    target: &str,
    max_beat: f64,
) -> Vec<(f64, i32, f64, f64)> {
    let mut notes: Vec<(f64, i32, f64, f64)> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == target && e.event_type == "note_on" && e.time_in_beats < max_beat
        })
        .map(|e| {
            let midi = e
                .params
                .get("note")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(-1.0)
                .round() as i32;
            let dur = e
                .params
                .get("duration_beats")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ZERO_F64);
            let vel = e
                .params
                .get("velocity")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ZERO_F64);
            (e.time_in_beats, midi, dur, vel)
        })
        .collect();
    notes.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    notes
}

#[test]
fn test_r42_f01_multi_surface_drive_scaling_parity_and_monotonic_unity_endpoint() {
    let mut prev_static = SENTINEL_MISSING_PARAM;
    for drive in NORM_DRIVE_SWEEP {
        let src = format!(
            concat!(
                "bpm: 120\nmastering: #raw\nautomix: off\n",
                "b_stat = Bass(cutoff: 2khz, res: 0.1, drive: {d}, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
                "lf_stat = LadderFilter(cutoff: 2khz, res: 0.1, drive: {d})\ns_in = Saw(gain: -6db)\ns_in -> lf_stat -> out\n",
                "b_lock = Bass(cutoff: 2khz, res: 0.1, drive: 0.25, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
                "b_snap = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
                "b_lane = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
                "b_live = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
                "#s 1bar {{\n",
                "    b_stat [C3:1bar] ; s_in [C3:1bar]\n",
                "    b_lock [C3:1beat(drive: {d}) C3:3beats]\n",
                "    b_snap [C3:1bar] ; b_snap.drive = {d}\n",
                "    b_lane [C3:1bar] ; b_live [C3:1bar]\n",
                "}}\n",
                "song {{\n    #s\n    b_lane.drive 1: {d}\n}}\n",
            ),
            d = drive
        );
        let graph = compile_clean_str(&src);
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(graph, false);
        rt.play();
        rt.update_parameter_live("b_live", "drive", drive);
        assert_eq!(
            rt.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
            FRAMES_HALF_BEAT_120BPM_48K
        );

        let expected = 1.0_f32 + drive;
        let surfaces = [
            (
                "Bass(drive)",
                read_live_param(&rt, "b_stat_filter", "drive"),
            ),
            (
                "LadderFilter(drive)",
                read_live_param(&rt, "lf_stat", "drive"),
            ),
            (
                "step_lock(drive)",
                read_live_param(&rt, "b_lock_filter", "drive"),
            ),
            (
                "section_snap(drive)",
                read_live_param(&rt, "b_snap_filter", "drive"),
            ),
            (
                "song_lane(b.drive)",
                read_live_param(&rt, "b_lane_filter", "drive"),
            ),
            (
                "update_parameter_live(drive)",
                read_live_param(&rt, "b_live_filter", "drive"),
            ),
        ];
        for (surface, got) in surfaces {
            assert!(
                (got - expected).abs() <= PARAM_TOL,
                "drive={drive} surface `{surface}` expected {expected:.3}, got {got:.3} ({surfaces:?})"
            );
        }
        assert!(
            surfaces[0].1 > prev_static + MONOTONIC_EPS,
            "non-monotonic static Bass(drive: {drive})={:.3} <= prev={prev_static:.3}",
            surfaces[0].1
        );
        prev_static = surfaces[0].1;

        assert_eq!(
            rt.process_block(FRAMES_ONE_BEAT_120BPM_48K).0.len(),
            FRAMES_ONE_BEAT_120BPM_48K
        );
        let restored = read_live_param(&rt, "b_lock_filter", "drive");
        assert!(
            (restored - EXPECTED_LOCK_BASELINE_DRIVE).abs() <= PARAM_TOL,
            "drive={drive} step-lock baseline restore expected {EXPECTED_LOCK_BASELINE_DRIVE:.3}, got {restored:.3}"
        );
    }

    let ramp_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n#s 1bar { b [C3:1bar] ; b.drive 0.0 -> 1.0 #lin over 1bar }\nsong { #s }\n";
    let mut rt_ramp = AudioRuntime::new(SR_48K);
    rt_ramp.load_graph(compile_clean_str(ramp_src), false);
    rt_ramp.play();
    assert_eq!(
        rt_ramp.process_block(FRAMES_TWO_BEATS_120BPM_48K).0.len(),
        FRAMES_TWO_BEATS_120BPM_48K
    );
    let mid_drive = read_live_param(&rt_ramp, "b_filter", "drive");
    assert_eq!(
        rt_ramp.process_block(FRAMES_TWO_BEATS_120BPM_48K).0.len(),
        FRAMES_TWO_BEATS_120BPM_48K
    );
    let end_drive = read_live_param(&rt_ramp, "b_filter", "drive");
    assert!(
        end_drive > mid_drive
            && (end_drive - EXPECTED_RAMP_END_DRIVE_20).abs() <= RAMP_ENDPOINT_TOL,
        "`b.drive 0.0 -> 1.0 #lin` cliff-dropped: mid={mid_drive:.3}, end={end_drive:.3}"
    );
}

#[test]
fn test_r42_f02_fractional_step_division_across_follow_nested_modified_walk_and_chained_div() {
    let cases: [(&str, &str, f64, &[i32]); 5] = [
        (
            "follow(harmony, [1 ~/2 _/2 5/2 _/2])",
            "bpm: 120\nroot: C3\nscale: #major\nharmony [I:1bar]\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -4db)\n#s 1bar {\n    s.follow(harmony, [1 ~/2 _/2 5/2 _/2])\n}\nsong {\n    #s\n}\n",
            0.75,
            &[48, 55],
        ),
        (
            "[[C4 ~/2 _/2] [G4 +2/2 _/2]]",
            "bpm: 120\nroot: C4\nscale: #major\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -4db)\n#s 1bar {\n    s [[C4 ~/2 _/2] [G4 +2/2 _/2]]\n}\nsong {\n    #s\n}\n",
            0.50,
            &[60, 67, 71],
        ),
        (
            "[[C4 ~/2 _/2] [G4 B4/2 _/2]]",
            "bpm: 120\nroot: C4\nscale: #major\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -4db)\n#s 1bar {\n    s [[C4 ~/2 _/2] [G4 B4/2 _/2]]\n}\nsong {\n    #s\n}\n",
            0.50,
            &[60, 67, 71],
        ),
        (
            "[C4 (+2@0.8)/2 _/2]",
            "bpm: 120\nroot: C4\nscale: #major\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -4db)\n#s 1bar {\n    s [C4 (+2@0.8)/2 _/2]\n}\nsong {\n    #s\n}\n",
            0.50,
            &[60, 64],
        ),
        (
            "chained [C4/2/2 E4/4 G4/2 _/4]",
            "bpm: 120\nroot: C4\nscale: #major\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -4db)\n#s 1bar {\n    s [C4/2/2 E4/4 G4/2 _/4]\n}\nsong {\n    #s\n}\n",
            0.3125,
            &[60, 64, 67],
        ),
    ];

    for (label, src, window_end, expected_pitches) in cases {
        let fmt1 = format_script(src);
        assert_eq!(
            format_script(&fmt1),
            fmt1,
            "{label}: format_script non-idempotent"
        );
        assert_eq!(tona_fmt(src), fmt1, "{label}: tona_fmt mismatch");

        let graph_orig = compile_clean_str(src);
        let graph_fmt = compile_clean_str(&fmt1);
        assert!(
            graph_orig
                .events
                .iter()
                .filter(|e| e.target_id == "s" && e.event_type == "note_on")
                .all(|e| e
                    .params
                    .get("note")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(-1.0)
                    > ZERO_F64),
            "{label}: emitted phantom note_on(note <= 0)"
        );

        let notes = collect_note_events(&graph_orig, "s", window_end);
        let got_pitches: Vec<i32> = notes.iter().map(|n| n.1).collect();
        assert_eq!(
            got_pitches, expected_pitches,
            "{label}: got notes {notes:?}"
        );

        if label.starts_with("[[C4 ~/2 _/2]") {
            assert!(
                notes[0].2 > EXPECTED_TIE_SUB_DUR_MIN,
                "{label}: `~/2` did not extend C4 duration in {notes:?}"
            );
        }
        if label == "[C4 (+2@0.8)/2 _/2]" {
            assert!(
                (notes[1].3 - EXPECTED_MODIFIED_WALK_VEL).abs() <= VELOCITY_TOL,
                "{label}: expected E4 velocity 0.80, got {notes:?}"
            );
        }
        if label == "chained [C4/2/2 E4/4 G4/2 _/4]" {
            assert!(
                (notes[0].2 - EXPECTED_QUARTER_SUB_DUR).abs() <= STEP_DUR_TOL * 20.0,
                "{label}: expected quarter-step duration on C4/2/2, got {notes:?}"
            );
        }

        let st_orig = render_stereo(graph_orig, FRAMES_FOUR_BEATS_120BPM_48K);
        let st_fmt = render_stereo(graph_fmt, FRAMES_FOUR_BEATS_120BPM_48K);
        let diff = max_abs_diff(&st_orig.0, &st_fmt.0).max(max_abs_diff(&st_orig.1, &st_fmt.1));
        assert!(diff <= PCM_FMT_TOL && stereo_rms(&st_orig) > MIN_AUDIBLE_RMS);
    }
}

#[test]
fn test_r42_f03_unfiltered_noise_additive_and_modal_clones_with_drive_and_res_overrides() {
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "n0 = Noise(#pink, gain: -6db).reverb(0.1)\n",
        "n0_f = n0(cutoff: 500hz + Lfo(3hz, shape: #sine) * 350hz, res: 0.30, drive: 0.4)\n",
        "ad0 = Additive(partials: 8, gain: -6db).chorus(0.1)\n",
        "ad0_f = ad0(cutoff: 700hz + Lfo(2hz, shape: #sine) * 250hz, res: 0.25, drive: 0.4)\n",
        "md0 = Modal(brightness: 0.6, gain: -6db).reverb(0.1)\n",
        "md0_f = md0(cutoff: 900hz + Lfo(4hz, shape: #sine) * 300hz, res: 0.20, drive: 0.4)\n",
        "#s 1bar {\n",
        "    n0 [_] ; n0_f [C3:1bar]\n",
        "    ad0 [_] ; ad0_f [C4:1bar]\n",
        "    md0 [_] ; md0_f [G3:1bar]\n",
        "}\n",
        "song { #s }\n",
    );

    let graph = compile_clean_str(src);
    let (serialized, name_to_id) = compile_to_serialized_graph(&graph);
    for (root_id, filter_id) in [
        ("n0_f", "n0_f_filter"),
        ("ad0_f", "ad0_f_filter"),
        ("md0_f", "md0_f_filter"),
    ] {
        assert!(
            graph.nodes.contains_key(filter_id),
            "Missing companion `{filter_id}` on unfiltered clone `{root_id}`"
        );
        let root_node = graph.nodes.get(root_id).expect("cloned root node");
        for stripped_key in ["cutoff", "lpf", "res", "resonance", "drive"] {
            assert!(
                !root_node.params.contains_key(stripped_key),
                "`{root_id}` retained non-native filter key `{stripped_key}`: {:?}",
                root_node.params
            );
        }
        let filter_nid = *name_to_id.get(filter_id).expect("serialized filter id");
        assert!(
            serialized
                .wires
                .iter()
                .any(|w| w.target_node == filter_nid && w.target_port == "cutoff"),
            "`{filter_id}` missing inline LFO wire to `cutoff`"
        );
    }

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(FRAMES_FOUR_BEATS_120BPM_48K);
    assert!(stereo_rms(&stereo) > MIN_AUDIBLE_RMS);
    for filter_id in ["n0_f_filter", "ad0_f_filter", "md0_f_filter"] {
        let got_drive = read_live_param(&rt, filter_id, "drive");
        assert!(
            (got_drive - EXPECTED_CLONE_DRIVE_14).abs() <= PARAM_TOL,
            "`{filter_id}` expected drive {EXPECTED_CLONE_DRIVE_14:.2}, got {got_drive:.3}"
        );
    }
}

#[test]
fn test_r42_f04_truncated_looped_clip_nonlinear_ramps_match_untruncated_prefix() {
    let ramp_specs: [(&str, &str, &str, &str); 6] = [
        (
            "#smooth mix",
            "vox = Sine(gain: -4db).reverb(mix: 0.0)",
            "vox.reverb.mix 0.0 -> 1.0 #smooth over 1bar",
            "reverb:mix",
        ),
        (
            "#log mix",
            "vox = Sine(gain: -4db).reverb(mix: 0.0)",
            "vox.reverb.mix 0.0 -> 1.0 #log over 1bar",
            "reverb:mix",
        ),
        (
            "dB #smooth gain",
            "vox = Sine(gain: -12db)",
            "vox.gain -12db -> 0db #smooth over 1bar",
            "vox:gain",
        ),
        (
            "#exp Hz cutoff",
            "vox = Bass(cutoff: 250hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)",
            "vox.cutoff 250hz -> 4khz #exp over 1bar",
            "vox_filter:cutoff",
        ),
        (
            "#lin mix",
            "vox = Sine(gain: -4db).reverb(mix: 0.0)",
            "vox.reverb.mix 0.0 -> 1.0 #lin over 1bar",
            "reverb:mix",
        ),
        (
            "#step mix",
            "vox = Sine(gain: -4db).reverb(mix: 0.0)",
            "vox.reverb.mix 0.0 -> 1.0 #step over 1bar",
            "reverb:mix",
        ),
    ];

    for (label, decl, ramp_stmt, query) in ramp_specs {
        let mk_song = |dur_str: &str| {
            format!(
                "bpm: 120\nmastering: #raw\nautomix: off\nlead = Sine(gain: -6db)\n{decl}\n#sec 1bar {{ vox [C3:1bar] ; {ramp_stmt} }}\n#tail 1bar {{ lead [_] }}\nsong {{ #sec 1 dur: {dur_str} ; #tail 4 }}\n"
            )
        };
        let graph_trunc = compile_clean_str(&mk_song("2.5bars"));
        let graph_full = compile_clean_str(&mk_song("3bars"));

        let sample_at = |graph: CompiledGraph, frames: usize| -> f32 {
            let mut rt = AudioRuntime::new(SR_48K);
            rt.load_graph(graph, false);
            rt.play();
            assert_eq!(rt.process_block(frames).0.len(), frames);
            let (node_hint, param_q) = query.split_once(':').unwrap_or(("vox", "gain"));
            let actual_node = if node_hint == "reverb" {
                rt.name_to_node_id
                    .keys()
                    .find(|k| k.contains("reverb"))
                    .cloned()
                    .unwrap_or_else(|| node_hint.to_string())
            } else {
                node_hint.to_string()
            };
            read_live_param(&rt, &actual_node, param_q)
        };

        for (beat_lbl, frames) in [
            ("beat 9.0", FRAMES_NINE_BEATS_120BPM_48K),
            ("beat 9.95", BEAT_9_95_FRAMES_120BPM_48K),
        ] {
            let got_trunc = sample_at(graph_trunc.clone(), frames);
            let got_full = sample_at(graph_full.clone(), frames);
            let tol = (got_full.abs() * RAMP_PREFIX_REL_TOL).max(RAMP_PREFIX_ABS_TOL);
            assert!(
                (got_trunc - got_full).abs() <= tol,
                "truncated `dur: 2.5bars` {label} @ {beat_lbl}: got {got_trunc:.5}, untruncated ref={got_full:.5} (tol={tol:.5})"
            );
        }

        if label == "dB #smooth gain" {
            let st_trunc = render_stereo(graph_trunc, FRAMES_TWELVE_BEATS_120BPM_48K);
            let bleed = slice_rms(
                &st_trunc.0[11 * FRAMES_ONE_BEAT_120BPM_48K..FRAMES_TWELVE_BEATS_120BPM_48K],
            );
            assert!(
                bleed <= MAX_BLEED_RMS,
                "truncated clip bled into #tail: {bleed}"
            );
        }
    }
}

#[test]
fn test_r42_f05_symbol_tag_lenses_for_pitch_lock_formant_vowel_and_arp_mode() {
    let snippets: [(&str, &str); 2] = [
        (
            ".pitch_lock(#scale / mode: #chord / type: #melody)",
            "bpm: 120\ns1 = Saw(gain: -6db).pitch_lock(#scale)\ns2 = Saw(gain: -6db).pitch_lock(mode: #chord)\ns3 = Saw(gain: -6db).pitch_lock(type: #melody)\n#s 1bar { s1 [C3:1bar] ; s2 [E3:1bar] ; s3 [G3:1bar] }\nsong { #s }\n",
        ),
        (
            "Formant(vowel: #a) & lead.arp(Cm9, 1/16, mode: #updown / #up)",
            "bpm: 120\nfmt = Formant(vowel: #a, mix: 0.5)\nlead = Saw(gain: -6db)\nlead2 = Saw(gain: -6db)\nlead -> fmt -> out\n#s 1bar { lead.arp(Cm9, 1/16, mode: #updown, octaves: 2) ; lead2.arp(Cm9, 1/16, #up) }\nsong { #s }\n",
        ),
    ];

    for (label, src) in snippets {
        assert!(!compile_clean_str(src).nodes.is_empty());
        let tokens = Lexer::new(src).tokenize().expect("lex tag snippet");
        let values = extract_in_code_values(src, &tokens);
        let tag_lenses: Vec<_> = values
            .iter()
            .filter(|v| v.kind == InCodeTokenKind::SymbolTag)
            .collect();
        assert!(!tag_lenses.is_empty(), "{label}: expected SymbolTag lenses");

        for lens in tag_lenses {
            assert!(
                !lens.allowed_tags.iter().any(|t| t == "#overdrive"),
                "{label}: `{}.{}` fell back to invalid `#overdrive`: {:?}",
                lens.owner_id,
                lens.param_name,
                lens.allowed_tags
            );
            if matches!(lens.owner_id.as_str(), "s1" | "s2" | "s3") {
                for expected_tag in ["#scale", "#chord", "#melody"] {
                    assert!(
                        lens.allowed_tags.iter().any(|t| t == expected_tag),
                        "{label}: missing `{expected_tag}` in {:?}",
                        lens.allowed_tags
                    );
                }
            }
            if lens.owner_id == "fmt" {
                for expected_vowel in ["#a", "#e", "#i", "#o", "#u"] {
                    assert!(
                        lens.allowed_tags.iter().any(|t| t == expected_vowel),
                        "{label}: missing `{expected_vowel}` in {:?}",
                        lens.allowed_tags
                    );
                }
            }
            if matches!(lens.owner_id.as_str(), "lead" | "lead2") {
                for expected_arp in [
                    "#up",
                    "#down",
                    "#updown",
                    "#converge",
                    "#diverge",
                    "#random",
                ] {
                    assert!(
                        lens.allowed_tags.iter().any(|t| t == expected_arp),
                        "{label}: missing `{expected_arp}` in {:?}",
                        lens.allowed_tags
                    );
                }
            }
            for cand in &lens.allowed_tags {
                let edit = apply_tag_selection(src, lens.span.start_byte, lens.span.end_byte, cand)
                    .unwrap_or_else(|e| panic!("{label}: `{cand}` selection failed: {e:?}"));
                let fmt1 = format_script(&edit.new_source);
                assert_eq!(format_script(&fmt1), fmt1);
                assert!(!compile_clean_str(&edit.new_source).nodes.is_empty());
            }
        }
    }
}

#[test]
fn test_r42_f06_polysynth_and_bass_accept_high_ladder_drive_domain_up_to_ten() {
    let src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "b_stat = Bass(cutoff: 2khz, res: 0.1, drive: 2.5, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
        "b_lane = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
        "b_snap = Bass(cutoff: 2khz, res: 0.1, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
        "b_lock = Bass(cutoff: 2khz, res: 0.1, drive: 0.25, filter_env_amount: 0, pitch_drift: 0, gain: -6db)\n",
        "lf_hi = LadderFilter(cutoff: 2khz, res: 0.1, drive: 2.5)\ns_in = Saw(gain: -6db)\ns_in -> lf_hi -> out\n",
        "#s 1bar {\n",
        "    b_stat [C3:1bar] ; b_lane [C3:1bar]\n",
        "    b_snap [C3:1bar] ; b_snap.drive = 2.5\n",
        "    b_lock [C3:1beat(drive: 2.5) C3:3beats] ; s_in [C3:1bar]\n",
        "}\n",
        "song {\n    #s\n    b_lane.drive 1: 2.5\n}\n",
    );
    let graph = compile_clean_str(src);
    let b_stat_timbre = graph
        .nodes
        .get("b_stat")
        .and_then(|n| n.params.get("timbre"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(-1.0);
    assert!(
        (b_stat_timbre - EXPECTED_POLYSYNTH_SAT_AT_25).abs() <= 1.0e-4,
        "Expected PolySynth timbre=0.875 for drive=2.5, got {b_stat_timbre}"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    assert_eq!(
        rt.process_block(FRAMES_HALF_BEAT_120BPM_48K).0.len(),
        FRAMES_HALF_BEAT_120BPM_48K
    );
    for filter_id in [
        "b_stat_filter",
        "b_lane_filter",
        "b_snap_filter",
        "b_lock_filter",
        "lf_hi",
    ] {
        let got = read_live_param(&rt, filter_id, "drive");
        assert!(
            (got - HIGH_LADDER_DRIVE_25).abs() <= PARAM_TOL,
            "`{filter_id}` expected drive=2.500, got {got:.3}"
        );
    }

    let out_of_bounds_src = "bpm: 120\nb_bad = Bass(cutoff: 2khz, drive: 12.0)\n#s 1bar { b_bad [C3:1bar] }\nsong { #s }\n";
    let (_, bad_issues) = blocking_diagnostics(out_of_bounds_src);
    assert!(
        !bad_issues.is_empty(),
        "Expected error diagnostic for `Bass(drive: 12.0)` (> 10.0)"
    );
}
