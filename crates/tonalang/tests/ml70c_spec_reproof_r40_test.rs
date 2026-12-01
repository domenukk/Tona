//! `ML.70c` Round-40 Gate R regression suite covering `R40-F01` .. `R40-F06`:
//! - `R40-F01`: Method-chained auto-filtered declarations (`Noise(...).reverb(...)`,
//!   `Bass(...).chorus(...)`, `Sample(...).reverb(...)`) splice `{name}_filter` cleanly before
//!   downstream FX stages and mirror inline `cutoff`/`res`/`drive` modulation cables.
//! - `R40-F02`: Per-step `res`/`drive`/`cutoff` parameter locks on auto-filtered tracks scale to
//!   `LadderFilter` `[0..4]` resonance / `[1..2]` drive units and restore exact spawn baselines on
//!   unlock; `song {}` `.lpf`/`.cut` lanes translate onto `PolySynth` internal filter as well.
//! - `R40-F03`: Single-cable and multi-cable modulation on `LadderFilter.res` scales normalized
//!   `[-1..1]` modulation amounts and offsets by `LADDER_RES_SELF_OSC_SCALE` (`4.0`).
//! - `R40-F04`: Fractional tie, rest, and note step divisions (`[C4 ~/2 _/2]`, `[C4/2 E4/2 G4]`)
//!   parse, format idempotently, and schedule exact fractional `PARAM_STEP_SPAN` durations.
//! - `R40-F05`: `song {}` sub-bar pattern clips (`[C3:2beats]`, `[C3:1beat]`) tile at their true
//!   sub-bar natural length, and non-integer `dur:` (`2.5bars`) clamps note durations cleanly.
//! - `R40-F06`: Positional `VideoOut(#neon_tunnel)` and `PolySynth(mode: #mono)` / `Synth`
//!   `voice_mode` symbol-tag lenses return valid `#tag` candidates that all compile cleanly.

use audio_engine::GraphNode;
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
const FRAMES_EIGHT_BEATS_120BPM_48K: usize = 192_000;
const FRAMES_SIXTEEN_BEATS_120BPM_48K: usize = 384_000;
const INNER_EDGE_SKIP_FRAMES: usize = 1_500;
const BEAT_EDGE_SKIP_FRAMES: usize = 2_000;
const FILTER_WINDOW_FRAMES: usize = 3_000;

const TONE_LOW_120HZ: f32 = 120.0;
const BASS_C3_F0_HZ: f32 = 130.813;
const CHORD_C4_HZ: f32 = 261.63;
const CHORD_E4_HZ: f32 = 329.63;
const CHORD_G4_HZ: f32 = 392.00;
const BASS_C3_H4_HZ: f32 = 523.251;
const TONE_MID_1KHZ: f32 = 1_000.0;
const BASS_C3_H8_HZ: f32 = 1_046.502;
const TONE_HIGH_4KHZ: f32 = 4_000.0;
const SUB_C1_46HZ: f32 = 46.25;

const HALF_STEREO_SUM: f32 = 0.5;
const ZERO_F32: f32 = 0.0;
const ZERO_F64: f64 = 0.0;
const COEFF_TWO: f64 = 2.0;
const MIN_POWER_FLOOR: f64 = 1.0e-18;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MAX_SILENT_BLEED_RMS: f32 = 1.5e-4;
const PCM_FMT_TOL: f32 = 1.0e-6;
const AUTO_FILTER_OPEN_FRACTION_MIN: f64 = 0.25;
const FILTER_MOD_SWING_MIN: f64 = 1.35;
const NOISE_MOD_SWING_MIN: f64 = 1.25;
const LIVE_CUTOFF_4000_HZ: f32 = 4_000.0;
const EXPECTED_LOCKED_RES_SCALED: f32 = 3.40;
const EXPECTED_UNLOCKED_RES_SCALED: f32 = 0.20;
const EXPECTED_LOCKED_DRIVE_SCALED: f32 = 1.60;
const EXPECTED_UNLOCKED_DRIVE_SCALED: f32 = 1.00;
const PARAM_TOL_TIGHT: f32 = 0.05;
const PARAM_TOL_LOCK: f32 = 0.15;
const EXPECTED_MOD_SCALE_040: f32 = 1.60;
const EXPECTED_MOD_SCALE_100: f32 = 4.00;
const EXPECTED_MULTI_SCALE_025: f32 = 1.00;
const EXPECTED_MULTI_SCALE_015: f32 = 0.60;
const MIN_VIDEO_TAG_OPTIONS: usize = 4;
const PITCH_DOMINANCE_MIN: f64 = 8.0;

#[must_use]
fn compile_clean_str(src: &str) -> CompiledGraph {
    let res = compile(src);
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
        "Expected clean compilation, got diagnostics: {issues:?}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected CompiledGraph"))
}

#[must_use]
fn render_stereo_clean(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|s| s.is_finite()),
        "Expected finite rendered stereo samples"
    );
    stereo
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_STEREO_SUM * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| (x - y).abs())
        .fold(ZERO_F32, f32::max)
}

#[must_use]
fn goertzel_power(samples: &[f32], sample_rate_hz: f32, target_hz: f32) -> f64 {
    if samples.is_empty() {
        return ZERO_F64;
    }
    let omega = core::f64::consts::TAU * f64::from(target_hz) / f64::from(sample_rate_hz);
    let coeff = COEFF_TWO * omega.cos();
    let mut s_prev = ZERO_F64;
    let mut s_prev2 = ZERO_F64;
    for &sample in samples {
        let s = f64::from(sample) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2;
    let n = samples.len() as f64;
    power.max(ZERO_F64) / (n * n)
}

#[must_use]
fn bass_hl_ratio(samples: &[f32]) -> f64 {
    let p_hi = goertzel_power(samples, SR_48K, BASS_C3_H4_HZ)
        + goertzel_power(samples, SR_48K, BASS_C3_H8_HZ);
    let p_lo = goertzel_power(samples, SR_48K, BASS_C3_F0_HZ).max(MIN_POWER_FLOOR);
    p_hi / p_lo
}

#[must_use]
fn noise_hl_ratio(samples: &[f32]) -> f64 {
    let p_hi = goertzel_power(samples, SR_48K, TONE_MID_1KHZ)
        + goertzel_power(samples, SR_48K, TONE_HIGH_4KHZ);
    let p_lo = goertzel_power(samples, SR_48K, TONE_LOW_120HZ).max(MIN_POWER_FLOOR);
    p_hi / p_lo
}

#[must_use]
fn measure_hl_swing(samples: &[f32], is_noise: bool) -> f64 {
    let mut min_hl = f64::MAX;
    let mut max_hl = ZERO_F64;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + FILTER_WINDOW_FRAMES <= samples.len().saturating_sub(INNER_EDGE_SKIP_FRAMES) {
        let win = &samples[pos..pos + FILTER_WINDOW_FRAMES];
        let hl = if is_noise {
            noise_hl_ratio(win)
        } else {
            bass_hl_ratio(win)
        };
        min_hl = min_hl.min(hl);
        max_hl = max_hl.max(hl);
        pos += FILTER_WINDOW_FRAMES;
    }
    max_hl / min_hl.max(MIN_POWER_FLOOR)
}

#[must_use]
fn read_live_control_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let node_id = rt
        .name_to_node_id
        .get(node_name)
        .copied()
        .unwrap_or_else(|| panic!("Missing runtime node `{node_name}`"));
    let dense = *rt
        .context
        .state
        .node_id_to_dense
        .get(&node_id)
        .unwrap_or_else(|| panic!("Missing dense slot for `{node_name}`"));
    rt.context
        .state
        .nodes
        .get(dense)
        .and_then(Option::as_deref)
        .and_then(|n: &dyn GraphNode| n.get_parameter(param))
        .and_then(|v| v.as_control())
        .unwrap_or_else(|| panic!("Missing control parameter `{node_name}.{param}`"))
}

#[test]
fn test_r40_f01_method_chained_auto_filter_splicing_and_inline_modulation() {
    let cases = [
        (
            "Noise.reverb",
            "bpm: 120\nmastering: #raw\nautomix: off\nn = Noise(gain: -6db, cutoff: 600hz + Lfo(3hz, shape: #sine) * 400hz).reverb(0.2)\n#s 1bar { n [C3:1bar] }\nsong { #s }\n",
            "n",
            "n_filter",
            true,
        ),
        (
            "Bass.chorus",
            "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 350hz + Lfo(4hz, shape: #sine) * 200hz, filter_env_amount: 0, pitch_drift: 0, gain: -3db).chorus(0.2)\n#s 1bar { b [C3:1bar] }\nsong { #s }\n",
            "b",
            "b_filter",
            false,
        ),
        (
            "Sample.reverb",
            "bpm: 120\nmastering: #raw\nautomix: off\nsmp = Sample(resample(Saw(attack: 1ms, sustain: 1.0, release: 5ms, gain: 0db), dur: 1bar, notes: [C3:4]), cutoff: 500hz + Lfo(3hz, shape: #sine) * 350hz).reverb(0.1)\n#s 1bar { smp [C4:1bar] }\nsong { #s }\n",
            "smp",
            "smp_filter",
            false,
        ),
    ];

    for (label, src, gen_id, filter_id, is_noise) in cases {
        let gp = compile_clean_str(src);
        assert!(
            gp.nodes.contains_key(filter_id),
            "{label}: missing companion `{filter_id}` node"
        );
        let gen_to_filter = gp
            .connections
            .iter()
            .any(|c| !c.is_modulation && c.source_id == gen_id && c.target_id == filter_id);
        let filter_to_fx = gp.connections.iter().any(|c| {
            !c.is_modulation
                && c.source_id == filter_id
                && c.target_id != "master"
                && c.target_id != "out"
        });
        let has_f_mod = gp.connections.iter().any(|c| {
            c.is_modulation
                && c.target_id == filter_id
                && c.target_param.as_deref() == Some("cutoff")
        });
        assert!(
            gen_to_filter && filter_to_fx && has_f_mod,
            "{label}: expected spliced `{gen_id} -> {filter_id} -> <fx>` with cutoff modulation (gen_to_filter={gen_to_filter}, filter_to_fx={filter_to_fx}, has_f_mod={has_f_mod})"
        );
        let st = render_stereo_clean(gp, FRAMES_TWO_BEATS_120BPM_48K);
        let sw = measure_hl_swing(&st.0, is_noise);
        let min_sw = if is_noise {
            NOISE_MOD_SWING_MIN
        } else {
            FILTER_MOD_SWING_MIN
        };
        assert!(
            stereo_rms(&st) > MIN_AUDIBLE_RMS && sw >= min_sw,
            "{label}: rendered silent or unmodulated (rms={:.5}, swing={sw:.3})",
            stereo_rms(&st)
        );
    }

    let clone_chained_src = "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 250hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db).chorus(0.2)\nb2 = b1(cutoff: 4khz)\n#s 1bar { b1 [_] ; b2 [C3:1bar] }\nsong { #s }\n";
    let g_clone = compile_clean_str(clone_chained_src);
    assert!(
        g_clone.nodes.contains_key("b1_filter") && g_clone.nodes.contains_key("b2_filter"),
        "Expected companion filters on both chained original `b1` and clone `b2`"
    );
    let st_clone = render_stereo_clean(g_clone, FRAMES_ONE_BEAT_120BPM_48K);
    let open_hl = bass_hl_ratio(
        &st_clone.0[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );
    assert!(
        open_hl > 0.01,
        "Expected cloned method-chained `b2 = b1(cutoff: 4khz)` to open `b2_filter`, got hl={open_hl:.6}"
    );
}

#[test]
fn test_r40_f02_step_lock_res_drive_baseline_restore_and_lpf_runtime_lane() {
    let lock_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "b1 = Bass(cutoff: 523.25hz, res: 0.05, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n",
        "b2 = b1(res: 0.05)\n",
        "b3 = b2(res: 0.05)\n",
        "#s 1bar {\n",
        "    b1 [_]\n",
        "    b2 [_]\n",
        "    b3 [C3:1beat(cutoff: 250hz) C3:1beat(cutoff: 523.25hz, res: 0.85, drive: 0.6) C3:1beat _:1beat]\n",
        "}\n",
        "song { #s }\n",
    );
    let g_lk = compile_clean_str(lock_src);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g_lk, false);
    let b3f_id = rt
        .name_to_node_id
        .get("b3_filter")
        .copied()
        .expect("b3_filter node id");
    rt.play();

    let beat1 = rt.process_block(FRAMES_ONE_BEAT_120BPM_48K);
    let beat2a = rt.process_block(FRAMES_HALF_BEAT_120BPM_48K);
    let res_during_lock = read_live_control_param(&rt, "b3_filter", "res");
    let drive_during_lock = read_live_control_param(&rt, "b3_filter", "drive");
    assert!(
        (res_during_lock - EXPECTED_LOCKED_RES_SCALED).abs() <= PARAM_TOL_LOCK,
        "Expected `b3_filter.res` during `res: 0.85` lock to scale to ~3.40, got {res_during_lock:.4}"
    );
    assert!(
        (drive_during_lock - EXPECTED_LOCKED_DRIVE_SCALED).abs() <= PARAM_TOL_LOCK,
        "Expected `b3_filter.drive` during `drive: 0.6` lock to scale to ~1.60, got {drive_during_lock:.4}"
    );
    let beat2b = rt.process_block(FRAMES_HALF_BEAT_120BPM_48K);
    let mut beat2_mono = beat2a.0;
    beat2_mono.extend_from_slice(&beat2b.0);
    let b1_hl = bass_hl_ratio(
        &beat1.0[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );
    let b2_hl = bass_hl_ratio(
        &beat2_mono[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    );

    let _beats_3_4 = rt.process_block(FRAMES_TWO_BEATS_120BPM_48K);
    let stuck_locks: Vec<_> = rt
        .active_step_locks
        .iter()
        .filter(|(nid, _)| *nid == b3f_id)
        .cloned()
        .collect();
    let res_after_unlock = read_live_control_param(&rt, "b3_filter", "res");
    let drive_after_unlock = read_live_control_param(&rt, "b3_filter", "drive");
    assert!(
        b2_hl > b1_hl * 4.0
            && stuck_locks.is_empty()
            && (res_after_unlock - EXPECTED_UNLOCKED_RES_SCALED).abs() <= PARAM_TOL_TIGHT
            && (drive_after_unlock - EXPECTED_UNLOCKED_DRIVE_SCALED).abs() <= PARAM_TOL_TIGHT,
        "Step-lock unlock failed: b1_hl={b1_hl:.5}, b2_hl={b2_hl:.5}, res_after={res_after_unlock:.4}, drive_after={drive_after_unlock:.4}, stuck={stuck_locks:?}"
    );

    let ref_4k_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 4khz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 1bar { b [C3:1bar] }\nsong { #s }\n";
    let ref_st = render_stereo_clean(compile_clean_str(ref_4k_src), FRAMES_ONE_BEAT_120BPM_48K);
    let min_open_hl = bass_hl_ratio(
        &ref_st.0[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
    ) * AUTO_FILTER_OPEN_FRACTION_MIN;

    for alias in ["cutoff", "lpf"] {
        let lane_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\nb1 = Bass(cutoff: 250hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\nb3 = b1(cutoff: 250hz)\n#s 2bars {{ b1 [_] ; b3 [C3:2bars] }}\nsong {{\n    #s\n    b3.{alias} 1: 250hz 3: 4khz\n}}\n"
        );
        let st_lane =
            render_stereo_clean(compile_clean_str(&lane_src), FRAMES_EIGHT_BEATS_120BPM_48K);
        let end_hl = bass_hl_ratio(&st_lane.0[168_000..188_000]);
        assert!(
            end_hl >= min_open_hl,
            "song lane `b3.{alias} 1: 250hz 3: 4khz` left `b3` muffled: end_hl={end_hl:.6} < {min_open_hl:.6}"
        );
    }

    for live_alias in ["lpf", "cut"] {
        let live_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 250hz, res: 0.2, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 2bars { b [C3:2bars] }\nsong { #s }\n";
        let mut rt_live = AudioRuntime::new(SR_48K);
        rt_live.load_graph(compile_clean_str(live_src), false);
        rt_live.play();
        let pre = rt_live.process_block(FRAMES_ONE_BEAT_120BPM_48K);
        rt_live.update_parameter_live("b", live_alias, LIVE_CUTOFF_4000_HZ);
        let post = rt_live.process_block(FRAMES_ONE_BEAT_120BPM_48K);
        let pre_hl = bass_hl_ratio(
            &pre.0[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
        );
        let post_hl = bass_hl_ratio(
            &post.0[BEAT_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES],
        );
        assert!(
            post_hl >= min_open_hl && post_hl > pre_hl * 4.0,
            "update_parameter_live(`b`, `{live_alias}`, 4000.0) failed to open both `b` and `b_filter`: pre={pre_hl:.6}, post={post_hl:.6}"
        );
    }
}

#[test]
fn test_r40_f03_ladder_filter_resonance_modulation_scale_single_and_multi() {
    let single_src = "bpm: 120\nmastering: #raw\nautomix: off\nb = Bass(cutoff: 523.25hz, res: 0.45 + Lfo(2hz, shape: #square) * 0.40, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n#s 1bar { b [C3:1bar] }\nsong { #s }\n";
    let g_single = compile_clean_str(single_src);
    let (sg_single, ids_single) = compile_to_serialized_graph(&g_single);
    let bf_id = *ids_single.get("b_filter").expect("b_filter id");
    let scale_040 = sg_single
        .wires
        .iter()
        .find(|w| w.target_node == bf_id && w.target_port == "res")
        .and_then(|w| sg_single.nodes.get(&w.source_node))
        .and_then(|n| n.parameters.get("scale"))
        .copied()
        .unwrap_or(ZERO_F32);
    assert!(
        (scale_040 - EXPECTED_MOD_SCALE_040).abs() <= PARAM_TOL_TIGHT,
        "Expected single LFO*0.40 on `LadderFilter.res` to insert ModMap scale=1.60, got {scale_040:.4}"
    );

    let unity_src = "bpm: 120\nmastering: #raw\nautomix: off\nf = LadderFilter(cutoff: 523.25hz, res: 0.0 + Lfo(2hz, shape: #sine) * 1.0)\ns = Saw(gain: -6db)\ns -> f -> out\n#s 1bar { s [C3:1bar] }\nsong { #s }\n";
    let g_unity = compile_clean_str(unity_src);
    let (sg_unity, ids_unity) = compile_to_serialized_graph(&g_unity);
    let f_id = *ids_unity.get("f").expect("f id");
    let scale_100 = sg_unity
        .wires
        .iter()
        .find(|w| w.target_node == f_id && w.target_port == "res")
        .and_then(|w| sg_unity.nodes.get(&w.source_node))
        .and_then(|n| n.parameters.get("scale"))
        .copied()
        .unwrap_or(ZERO_F32);
    assert!(
        (scale_100 - EXPECTED_MOD_SCALE_100).abs() <= PARAM_TOL_TIGHT,
        "Expected LFO*1.0 on `LadderFilter.res` to insert ModMap scale=4.00 (not bypass at 1.0), got {scale_100:.4}"
    );

    let multi_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\n",
        "l1 = Lfo(2hz, shape: #sine)\n",
        "l2 = Lfo(3hz, shape: #triangle)\n",
        "f = LadderFilter(cutoff: 523.25hz, res: 0.45)\n",
        "s = Saw(gain: -6db)\n",
        "s -> f -> out\n",
        "l1 * 0.25 -> f.res\n",
        "l2 * 0.15 -> f.res\n",
        "#s 1bar { s [C3:1bar] }\n",
        "song { #s }\n",
    );
    let g_multi = compile_clean_str(multi_src);
    let (sg_multi, _) = compile_to_serialized_graph(&g_multi);
    let mut mod_scales: Vec<f32> = sg_multi
        .nodes
        .values()
        .filter(|n| n.module_type == "ModMap")
        .filter_map(|n| n.parameters.get("scale").copied())
        .collect();
    mod_scales.sort_by(|a, b| a.total_cmp(b));
    assert!(
        mod_scales
            .iter()
            .any(|&s| (s - EXPECTED_MULTI_SCALE_015).abs() <= PARAM_TOL_TIGHT)
            && mod_scales
                .iter()
                .any(|&s| (s - EXPECTED_MULTI_SCALE_025).abs() <= PARAM_TOL_TIGHT),
        "Expected multi-modulator `LadderFilter.res` delta ModMap scales [0.60, 1.00], got {mod_scales:?}"
    );
}

#[test]
fn test_r40_f04_fractional_tie_rest_and_note_step_division_and_formatter() {
    const TIE_SUSTAIN_DROP_RATIO_MIN: f32 = 25.0;

    let tie_div_src = "bpm: 120\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\n#s 1bar {\n    s [C4 ~/2 _/2]\n}\nsong {\n    #s\n}\n";
    let fmt1 = format_script(tie_div_src);
    let fmt2 = format_script(&fmt1);
    assert_eq!(
        fmt1, fmt2,
        "`format_script` must be idempotent on `[C4 ~/2 _/2]`"
    );
    assert_eq!(tona_fmt(tie_div_src), fmt1);
    assert!(
        fmt1.contains("[C4 ~/2 _/2]"),
        "Formatter must preserve compact `[C4 ~/2 _/2]`, got:\n{fmt1}"
    );

    let st_orig = render_stereo_clean(compile_clean_str(tie_div_src), FRAMES_FOUR_BEATS_120BPM_48K);
    let st_fmt = render_stereo_clean(compile_clean_str(&fmt1), FRAMES_FOUR_BEATS_120BPM_48K);
    let diff = max_abs_diff(&st_orig.0, &st_fmt.0).max(max_abs_diff(&st_orig.1, &st_fmt.1));
    assert!(
        diff <= PCM_FMT_TOL,
        "Formatted `[C4 ~/2 _/2]` altered rendered PCM: max_diff={diff:.6}"
    );
    let tied_ext_rms = slice_rms(&st_orig.0[5_200..7_400]);
    let rest_div_rms = slice_rms(&st_orig.0[9_800..11_800]);
    assert!(
        tied_ext_rms > MIN_AUDIBLE_RMS
            && tied_ext_rms > rest_div_rms.max(1.0e-6) * TIE_SUSTAIN_DROP_RATIO_MIN,
        "`[C4 ~/2 _/2]` envelope mismatch: tied_ext_rms={tied_ext_rms:.6}, rest_div_rms={rest_div_rms:.6}"
    );

    let note_div_src = "bpm: 120\nmastering: #raw\nautomix: off\ns = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\n#s 1bar {\n    s [C4/2 E4/2 G4]\n}\nsong {\n    #s\n}\n";
    let fmt_nd = format_script(note_div_src);
    assert_eq!(fmt_nd, format_script(&fmt_nd));
    assert!(fmt_nd.contains("[C4/2 E4/2 G4]"));
    let st_nd = render_stereo_clean(
        compile_clean_str(note_div_src),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    let seg_c4 = &st_nd.0[400..2_200];
    let seg_e4 = &st_nd.0[3_400..5_200];
    let seg_g4 = &st_nd.0[6_400..10_500];
    let c4_vs_wrong = goertzel_power(seg_c4, SR_48K, CHORD_C4_HZ)
        / goertzel_power(seg_c4, SR_48K, SUB_C1_46HZ).max(MIN_POWER_FLOOR);
    let e4_dom = goertzel_power(seg_e4, SR_48K, CHORD_E4_HZ)
        / goertzel_power(seg_e4, SR_48K, CHORD_C4_HZ).max(MIN_POWER_FLOOR);
    let g4_dom = goertzel_power(seg_g4, SR_48K, CHORD_G4_HZ)
        / goertzel_power(seg_g4, SR_48K, CHORD_E4_HZ).max(MIN_POWER_FLOOR);
    assert!(
        c4_vs_wrong >= PITCH_DOMINANCE_MIN
            && e4_dom >= PITCH_DOMINANCE_MIN
            && g4_dom >= PITCH_DOMINANCE_MIN,
        "`[C4/2 E4/2 G4]` pitch/span mismatch: c4_vs_wrong={c4_vs_wrong:.2}, e4_dom={e4_dom:.2}, g4_dom={g4_dom:.2}"
    );
}

#[test]
fn test_r40_f05_song_sub_bar_pattern_tiling_and_fractional_dur_clamping() {
    let half_bar_src = "bpm: 120\nmastering: #raw\nautomix: off\nhalf = [C3:2beats]\nvox = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\nsong {\n    vox 1 half dur: 2bars\n}\n";
    let st_half = render_stereo_clean(
        compile_clean_str(half_bar_src),
        FRAMES_EIGHT_BEATS_120BPM_48K,
    );
    for win in 0..4 {
        let seg = &st_half.0[win * FRAMES_TWO_BEATS_120BPM_48K + BEAT_EDGE_SKIP_FRAMES
            ..(win + 1) * FRAMES_TWO_BEATS_120BPM_48K - BEAT_EDGE_SKIP_FRAMES];
        let rms = slice_rms(seg);
        assert!(
            rms > MIN_AUDIBLE_RMS,
            "Sub-bar pattern `[C3:2beats]` went silent on beats {}..{} (rms={rms:.6})",
            win * 2,
            (win + 1) * 2
        );
    }

    let one_beat_src = "bpm: 120\nmastering: #raw\nautomix: off\nqtr = [C3:1beat]\nvox = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\nsong {\n    vox 1 qtr dur: 1bar\n}\n";
    let st_qtr = render_stereo_clean(
        compile_clean_str(one_beat_src),
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    for beat in 0..4 {
        let seg = &st_qtr.0[beat * FRAMES_ONE_BEAT_120BPM_48K + BEAT_EDGE_SKIP_FRAMES
            ..(beat + 1) * FRAMES_ONE_BEAT_120BPM_48K - BEAT_EDGE_SKIP_FRAMES];
        assert!(
            slice_rms(seg) > MIN_AUDIBLE_RMS,
            "1-beat pattern `[C3:1beat]` went silent on beat {}",
            beat + 1
        );
    }

    let trunc_src = "bpm: 120\nmastering: #raw\nautomix: off\nriff = [C3:1bar]\nvox = Sine(attack: 1ms, sustain: 1.0, release: 5ms, gain: -3db)\nsil = Sine(gain: -60db)\n#tail 1bar { sil [_] }\nsong {\n    vox 1 riff dur: 2.5bars\n    #tail 4\n}\n";
    let st_trunc = render_stereo_clean(
        compile_clean_str(trunc_src),
        FRAMES_SIXTEEN_BEATS_120BPM_48K,
    );
    let beat9_rms = slice_rms(
        &st_trunc.0[9 * FRAMES_ONE_BEAT_120BPM_48K - 8_000..9 * FRAMES_ONE_BEAT_120BPM_48K + 8_000],
    );
    let beat11_rms = slice_rms(
        &st_trunc.0
            [10 * FRAMES_ONE_BEAT_120BPM_48K + 12_000..11 * FRAMES_ONE_BEAT_120BPM_48K + 12_000],
    );
    assert!(
        beat9_rms > MIN_AUDIBLE_RMS && beat11_rms <= MAX_SILENT_BLEED_RMS,
        "`vox 1 riff dur: 2.5bars` failed beat-10.0 clamping: beat9_rms={beat9_rms:.6}, beat11_bleed_rms={beat11_rms:.6}"
    );

    let pickup_src = "bpm: 120\nmastering: #raw\nautomix: off\nhook_riff = [G4 A4 B4 D5]\nlead = Sine(gain: -3db)\nsong {\n    lead 1 hook_riff dur: 1bar\n}\n";
    let g_pickup = compile_clean_str(pickup_src);
    let pickup_notes = g_pickup
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .count();
    assert_eq!(
        pickup_notes, 4,
        "Un-timed 4-note pickup `hook_riff = [G4 A4 B4 D5]` in `dur: 1bar` must schedule 4 notes"
    );
}

#[test]
fn test_r40_f06_positional_video_out_and_synth_voice_mode_tag_lenses() {
    let src = concat!(
        "bpm: 120\n",
        "lead = PolySynth(waveform: #saw, mode: #mono, filter_type: #ladder, gain: -4db)\n",
        "    .distortion(mode: #overdrive, drive: 0.4)\n",
        "leg_syn = PolySynth(waveform: #saw, voice_mode: #legato, gain: -4db)\n",
        "vis5 = VideoOut(#neon_tunnel)\n",
        "#s 1bar {\n",
        "    lead [C3:1bar]\n",
        "    leg_syn [E3:1bar]\n",
        "}\n",
        "song { #s }\n",
    );
    let _initial = compile_clean_str(src);
    let toks = Lexer::new(src).tokenize().expect("tokenize lens source");
    let vals = extract_in_code_values(src, &toks);
    let tag_vals: Vec<_> = vals
        .iter()
        .filter(|v| v.kind == InCodeTokenKind::SymbolTag)
        .collect();

    let vis5_tag = tag_vals
        .iter()
        .find(|v| v.owner_id == "vis5")
        .expect("vis5 positional #neon_tunnel SymbolTag lens");
    assert!(
        vis5_tag.allowed_tags.len() >= MIN_VIDEO_TAG_OPTIONS
            && !vis5_tag.allowed_tags.iter().any(|t| t == "#overdrive"),
        "Expected VideoOut scene tags on `vis5`, got {:?}",
        vis5_tag.allowed_tags
    );

    let lead_mode = tag_vals
        .iter()
        .find(|v| v.owner_id == "lead" && v.raw_text == "#mono")
        .expect("lead PolySynth mode: #mono SymbolTag lens");
    assert_eq!(
        lead_mode.allowed_tags,
        vec!["#mono", "#poly", "#legato"],
        "Expected PolySynth `mode: #mono` voice-mode tags with current tag first"
    );

    let syn_vmode = tag_vals
        .iter()
        .find(|v| v.owner_id == "leg_syn" && v.raw_text == "#legato")
        .expect("leg_syn PolySynth voice_mode: #legato SymbolTag lens");
    assert_eq!(
        syn_vmode.allowed_tags,
        vec!["#legato", "#poly", "#mono"],
        "Expected PolySynth `voice_mode: #legato` voice-mode tags with current tag first"
    );

    for tv in tag_vals {
        for cand in &tv.allowed_tags {
            let edited = apply_tag_selection(src, tv.span.start_byte, tv.span.end_byte, cand)
                .expect("apply_tag_selection must succeed");
            let fmt1 = format_script(&edited.new_source);
            assert_eq!(
                fmt1,
                format_script(&fmt1),
                "Tag `{cand}` on `{}.{}` broke format_script idempotence",
                tv.owner_id,
                tv.param_name
            );
            let _compiled = compile_clean_str(&edited.new_source);
        }
    }
}
