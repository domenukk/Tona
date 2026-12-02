//! `ML.70c` Round-56 Gate R regression suite covering `R56-F01`, `R56-F02`, `R56-F03`, and `R56-F05`:
//! - `R56-F01`: Range validation (`SEVERITY_ERROR`) on `.gain(...)` / `.width(...)` / `.wid(...)`,
//!   `Amplifier` / `StereoImager` named & positional constructors, `#section` ramps, and
//!   positional filter constructors (`BandPass`, `LowPass`, `HighPass`, `.lpf`, `.bpf`).
//! - `R56-F02`: Track clones with inline `.width(...)` (`StereoImager`) or downstream FX stages
//!   route bare `width:` (and unique stage params like `haas_ms:`) to the inline stage on `Saw`,
//!   `Fm`, `Sample`, and `Drum` tracks without dropping onto `PolySynth` or falsely failing on `Fm`.
//! - `R56-F03`: `#section` assignment ramps `track.device.param = <from> -> <to>` without `over`
//!   parse cleanly per `SPEC.md` §11, match `over <section_dur>` PCM, and enforce endpoint ranges.
//! - `R56-F05`: Preset formal-parameter defaults and caller overrides (`AcidVoice(drive: 0.3)`,
//!   `AcidVoice { drive: 0.3 }`, positional `AcidVoice(900hz, 0.3)`, `preset Bad(drive = 0.3)`)
//!   validate bounds against direct parameter sinks (`Overdrive.drive` `1.0..=20.0`), plus
//!   `METHOD_OVERDRIVE` hover doc example `synth.overdrive(2.5)`.

use tonalang::{
    compile,
    evaluator::constants::{METHOD_DOCUMENTATION, METHOD_OVERDRIVE},
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const FRAMES_FOUR_BEATS: usize = 96_000;
const EARLY_WINDOW_START: usize = 2_000;
const EARLY_WINDOW_END: usize = 14_000;
const LATE_WINDOW_START: usize = 80_000;
const LATE_WINDOW_END: usize = 92_000;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_GAIN_RAMP_RATIO: f32 = 2.5;
const MIN_SIDE_RAMP_RATIO: f32 = 4.0;
const HALF_F32: f32 = 0.5;
const HALF_F64: f64 = 0.5;
const EXPECTED_PULSE_WIDTH_065: f64 = 0.65;
const PARAM_TOL_F64: f64 = 1.0e-6;

fn compile_clean_str(src: &str) -> CompiledGraph {
    let res = compile(src);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} [{}] {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected clean compilation, got diagnostics: {issues:?}\nSource:\n{src}"
    );
    match res.graph {
        Some(g) => g,
        None => panic!("Expected CompiledGraph for:\n{src}"),
    }
}

fn assert_has_error(label: &str, src: &str) {
    let diags = compile(src).diagnostics;
    assert!(
        diags.iter().any(|d| d.severity == SEVERITY_ERROR),
        "`{label}` expected SEVERITY_ERROR, got diagnostics: {diags:?}\nSource:\n{src}"
    );
}

fn render_stereo(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|x| x.is_finite()),
        "Non-finite audio sample rendered"
    );
    stereo
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_F32 * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
}

#[must_use]
fn side_rms_slice(left: &[f32], right: &[f32]) -> f32 {
    let n = left.len().min(right.len());
    if n == 0 {
        return 0.0;
    }
    let sum_sq: f64 = left[..n]
        .iter()
        .zip(&right[..n])
        .map(|(&l, &r)| (HALF_F64 * (f64::from(l) - f64::from(r))).powi(2))
        .sum();
    (sum_sq / (n as f64)).sqrt() as f32
}

#[must_use]
fn max_stereo_diff(a: &(Vec<f32>, Vec<f32>), b: &(Vec<f32>, Vec<f32>)) -> f32 {
    assert_eq!(a.0.len(), b.0.len());
    assert_eq!(a.1.len(), b.1.len());
    a.0.iter()
        .zip(&b.0)
        .chain(a.1.iter().zip(&b.1))
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

fn assert_pcm_equiv(label: &str, lhs_src: &str, rhs_src: &str) {
    let lhs_pcm = render_stereo(compile_clean_str(lhs_src), DETERMINISM_FRAMES_2048);
    let rhs_pcm = render_stereo(compile_clean_str(rhs_src), DETERMINISM_FRAMES_2048);
    assert!(
        stereo_rms(&lhs_pcm) > MIN_AUDIBLE_RMS,
        "`{label}` rendered silent PCM"
    );
    let diff = max_stereo_diff(&lhs_pcm, &rhs_pcm);
    assert!(
        diff <= PCM_EQUIV_TOL,
        "`{label}` PCM diverged vs reference: max_diff={diff:.6e}"
    );
}

#[test]
fn r56_f01_utility_gain_width_amplifiers_imagers_ramps_and_positional_filters_reject_oob() {
    let ctx = r#"bpm: 120
a = Saw().gain(-6db).width(1.0)
"#;
    for (lbl, bad_stmt) in [
        ("gain_99db", "bad = Saw().gain(99db)"),
        ("gain_pan_5", "bad = Saw().gain(-1db, pan: 5.0)"),
        ("gain_pan_neg2", "bad = Saw().gain(-1db, pan: -2.0)"),
        ("gain_pos_pan_5", "bad = Saw().gain(0db, 5.0)"),
        ("gain_pos_both_oob", "bad = Saw().gain(99db, -0.2)"),
        ("width_neg1", "bad = Saw().width(-1.0)"),
        ("width_99", "bad = Saw().width(99.0)"),
        ("wid_99", "bad = Saw().wid(99.0)"),
        ("ctor_amp_named_99db", "bad = Amplifier(gain: 99db)"),
        ("ctor_amp_pos_99db", "bad = Amplifier(99db)"),
        ("ctor_amp_pos_pan_5", "bad = Amplifier(0db, 5.0)"),
        ("ctor_imager_named_99", "bad = StereoImager(width: 99.0)"),
        ("ctor_imager_pos_99", "bad = StereoImager(99.0)"),
        ("anon_pipe_bp_cutoff_oob", "a -> BandPass(999khz, res: 0.5)"),
        ("ctor_lp_cutoff_oob", "bad = LowPass(999khz)"),
        ("ctor_lp_pos_res_oob", "bad = LowPass(1.8khz, 99.0)"),
        ("ctor_hp_cutoff_low_oob", "bad = HighPass(0.5hz)"),
        ("chain_lpf_cutoff_oob", "bad = Saw().lpf(999khz)"),
        ("chain_bpf_cutoff_oob", "bad = Saw().bpf(999khz)"),
    ] {
        assert_has_error(lbl, &format!("{ctx}{bad_stmt}\na [C3]\n"));
    }

    for (lbl, bad_sec) in [
        (
            "sec_amp_gain_ramp_oob",
            "a.amp.gain = 0db -> 99db over 1bar",
        ),
        (
            "sec_imager_width_ramp_oob",
            "a.stereo_imager.width = 0.5 -> 99.0 over 1bar",
        ),
    ] {
        let src = format!(
            r#"bpm: 120
a = Saw().gain(-6db).width(1.0)
#m 1bar {{
    a [C3]
    {bad_sec}
}}
song {{
    #m
}}
"#
        );
        assert_has_error(lbl, &src);
    }

    let valid_src = concat!(
        "bpm: 120\n",
        "s = Saw(gain: -9db).lpf(900hz, q: 0.707).hpf(120hz, q: 0.75).gain(-3db, -0.2).wid(1.35)\n",
        "k = Drum(#kick, 0.8)\n",
        "n = Noise(#pink).bpf(1.2khz, res: 0.55)\n",
        "lp = LowPass(1.8khz, 0.65)\n",
        "s -> lp\n",
        r#"#m 1bar {
    s [C3]
    k [X _ _ _]
    n [C4]
}
song {
    #m
}
"#,
    );
    let _graph = compile_clean_str(valid_src);
}

#[test]
fn r56_f02_track_clones_route_bare_width_and_stage_params_to_inline_stereo_imager() {
    let hdr = r#"bpm: 120
seed: 29
mastering: #raw
automix: off
"#;
    let trk_base = "t1 = Saw(gain: -9db).lpf(900hz).gain(-6db, pan: 0.3).chorus(0.2, mix: 0.35).width(1.25).gain(-3db)\n";
    let gen3_lhs = format!(
        r#"{hdr}{trk_base}t2 = t1(amp#1.gain: -2db, amp#2.pan: -0.45, stereo_imager.width: 1.75)
t3 = t2 {{ width: 0.25, amp#1.pan: 0.55 }}
#m 1bar {{
    t3 [C3:1bar]
}}
song {{
    #m
}}
"#
    );
    let gen3_rhs = format!(
        r#"{hdr}t_r = Saw(gain: -9db).lpf(900hz).gain(-2db, pan: 0.55).chorus(0.2, mix: 0.35).width(0.25).gain(-3db, pan: -0.45)
#m 1bar {{
    t_r [C3:1bar]
}}
song {{
    #m
}}
"#
    );
    let gen3_graph = compile_clean_str(&gen3_lhs);
    let t3_root = gen3_graph.nodes.get("t3").expect("t3 root PolySynth node");
    assert!(
        !t3_root.params.contains_key("width"),
        "`t3` PolySynth root must not absorb bare `width:` when inline StereoImager exists"
    );
    assert_pcm_equiv(
        "gen3_saw_clone_bare_width_routes_to_imager",
        &gen3_lhs,
        &gen3_rhs,
    );

    assert_pcm_equiv(
        "fm_clone_bare_width_and_haas_ms_route_to_imager",
        &format!(
            r#"{hdr}f1 = Fm(gain: -9db).chorus(0.2, mix: 0.35).width(1.25)
f2 = f1 {{ width: 1.75, haas_ms: 6ms }}
#m 1bar {{
    f2 [C3:1bar]
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}f_r = Fm(gain: -9db).chorus(0.2, mix: 0.35).width(1.75, haas_ms: 6ms)
#m 1bar {{
    f_r [C3:1bar]
}}
song {{
    #m
}}
"#
        ),
    );

    assert_pcm_equiv(
        "drum_clone_bare_width_routes_to_imager",
        &format!(
            r#"{hdr}d1 = Drum(#hat_closed, gain: 0.4).chorus(0.25, mix: 0.4).width(1.4)
d2 = d1 {{ width: 0.3 }}
#m 1bar {{
    d2 [x x x x]
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}d_r = Drum(#hat_closed, gain: 0.4).chorus(0.25, mix: 0.4).width(0.3)
#m 1bar {{
    d_r [x x x x]
}}
song {{
    #m
}}
"#
        ),
    );

    let pulse_src = format!(
        r#"{hdr}p1 = Pulse(width: 0.3)
p2 = p1 {{ width: 0.65 }}
#m 1bar {{
    p2 [C3:1bar]
}}
song {{
    #m
}}
"#
    );
    let pulse_graph = compile_clean_str(&pulse_src);
    let p2_pw = pulse_graph
        .nodes
        .get("p2")
        .and_then(|n| {
            n.params
                .get("pulse_width")
                .or_else(|| n.params.get("width"))
        })
        .and_then(serde_json::Value::as_f64)
        .expect("p2 pulse width");
    assert!((p2_pw - EXPECTED_PULSE_WIDTH_065).abs() < PARAM_TOL_F64);

    assert_has_error(
        "fm_clone_bare_width_oob",
        &format!("{hdr}f1 = Fm(gain: -9db).width(1.25)\nf2 = f1 {{ width: 99.0 }}\nf2 [C3]\n"),
    );
    assert_has_error(
        "saw_clone_bare_width_oob",
        &format!("{hdr}{trk_base}bad = t1 {{ width: 99.0 }}\nbad [C3]\n"),
    );
}

#[test]
fn r56_f03_section_assignment_ramps_without_over_parse_render_and_validate_bounds() {
    let overless_src = concat!(
        r#"bpm: 120
seed: 37
mastering: #raw
automix: off
"#,
        "a = Saw(gain: -6db).chorus(0.35, mix: 0.45).gain(-12db).width(0.2)\n",
        r#"#m 1bar {
    a [C3:1bar]
    a.amp.gain = -12db -> 0db
    a.stereo_imager.width = 0.2 -> 1.8
}
song {
    #m
}
"#,
    );
    let explicit_src = concat!(
        r#"bpm: 120
seed: 37
mastering: #raw
automix: off
"#,
        "a = Saw(gain: -6db).chorus(0.35, mix: 0.45).gain(-12db).width(0.2)\n",
        r#"#m 1bar {
    a [C3:1bar]
    a.amp.gain = -12db -> 0db over 1bar
    a.stereo_imager.width = 0.2 -> 1.8 over 1bar
}
song {
    #m
}
"#,
    );

    let pcm_overless = render_stereo(compile_clean_str(overless_src), FRAMES_FOUR_BEATS);
    let pcm_explicit = render_stereo(compile_clean_str(explicit_src), FRAMES_FOUR_BEATS);
    let rms_e = HALF_F32
        * (slice_rms(&pcm_overless.0[EARLY_WINDOW_START..EARLY_WINDOW_END])
            + slice_rms(&pcm_overless.1[EARLY_WINDOW_START..EARLY_WINDOW_END]));
    let rms_l = HALF_F32
        * (slice_rms(&pcm_overless.0[LATE_WINDOW_START..LATE_WINDOW_END])
            + slice_rms(&pcm_overless.1[LATE_WINDOW_START..LATE_WINDOW_END]));
    let side_e = side_rms_slice(
        &pcm_overless.0[EARLY_WINDOW_START..EARLY_WINDOW_END],
        &pcm_overless.1[EARLY_WINDOW_START..EARLY_WINDOW_END],
    );
    let side_l = side_rms_slice(
        &pcm_overless.0[LATE_WINDOW_START..LATE_WINDOW_END],
        &pcm_overless.1[LATE_WINDOW_START..LATE_WINDOW_END],
    );
    assert!(
        rms_e > MIN_AUDIBLE_RMS
            && rms_l > rms_e * MIN_GAIN_RAMP_RATIO
            && side_l > side_e * MIN_SIDE_RAMP_RATIO,
        "over-less section ramp failed physics: rms={rms_e:.5}->{rms_l:.5}, side={side_e:.5}->{side_l:.5}"
    );
    assert!(
        max_stereo_diff(&pcm_overless, &pcm_explicit) <= PCM_EQUIV_TOL,
        "over-less section ramp diverged from explicit `over 1bar`"
    );

    for (lbl, bad_ramp) in [
        ("overless_amp_gain_oob", "a.amp.gain = 0db -> 99db"),
        (
            "overless_imager_width_oob",
            "a.stereo_imager.width = 0.5 -> 99.0",
        ),
    ] {
        let src = format!(
            r#"bpm: 120
a = Saw().gain(-6db).width(1.0)
#m 1bar {{
    a [C3]
    {bad_ramp}
}}
song {{
    #m
}}
"#
        );
        assert_has_error(lbl, &src);
    }
}

#[test]
fn r56_f05_preset_formal_param_defaults_and_caller_instantiations_enforce_sink_bounds() {
    let overdrive_doc = METHOD_DOCUMENTATION
        .iter()
        .find(|&&(m, _)| m == METHOD_OVERDRIVE)
        .map(|&(_, doc)| doc)
        .expect("METHOD_OVERDRIVE doc");
    assert!(
        overdrive_doc.contains("synth.overdrive(2.5)"),
        "Expected canonical `synth.overdrive(2.5)` in hover doc, got: {overdrive_doc}"
    );

    let preset_hdr = r#"bpm: 120
preset AcidVoice(cutoff = 900hz, drive = 2.5) = Saw(cutoff: cutoff).overdrive(drive: drive)
"#;
    let ok_src = format!(
        r#"{preset_hdr}av1 = AcidVoice(drive: 2.5)
av2 = AcidVoice {{ drive: 4.0 }}
av3 = AcidVoice(1.2khz, 3.0)
#m 1bar {{
    av1 [C2]
    av2 [G2]
    av3 [C3]
}}
song {{
    #m
}}
"#
    );
    let ok_pcm = render_stereo(compile_clean_str(&ok_src), DETERMINISM_FRAMES_2048);
    assert!(stereo_rms(&ok_pcm) > MIN_AUDIBLE_RMS);

    let scaled_ok = r#"bpm: 120
preset ScaledAcid(amt = 0.3) = Saw().overdrive(drive: 1.0 + amt * 10.0)
av = ScaledAcid(amt: 0.3)
av [C2]
"#;
    let _scaled_graph = compile_clean_str(scaled_ok);

    for (lbl, bad_src) in [
        (
            "preset_call_named_drive_oob_low",
            format!(
                r#"{preset_hdr}bad = AcidVoice(drive: 0.3)
bad [C2]
"#
            ),
        ),
        (
            "preset_brace_named_drive_oob_low",
            format!("{preset_hdr}bad = AcidVoice {{ drive: 0.3 }}\nbad [C2]\n"),
        ),
        (
            "preset_call_positional_drive_oob_low",
            format!(
                r#"{preset_hdr}bad = AcidVoice(900hz, 0.3)
bad [C2]
"#
            ),
        ),
        (
            "preset_call_named_drive_oob_high",
            format!(
                r#"{preset_hdr}bad = AcidVoice(drive: 99.0)
bad [C2]
"#
            ),
        ),
        (
            "preset_def_default_drive_oob_low",
            r#"bpm: 120
preset BadAcid(drive = 0.3) = Saw().overdrive(drive: drive)
s = Saw()
s [C2]
"#
            .to_string(),
        ),
        (
            "preset_fragment_default_drive_oob_low",
            r#"bpm: 120
preset BadFrag(drive = 0.3) = .overdrive(drive)
s = Saw()
s [C2]
"#
            .to_string(),
        ),
    ] {
        assert_has_error(lbl, &bad_src);
    }
}
