//! `ML.70c` Round-58 Gate R regression suite covering `R58-F01`, `R58-F02`, `R58-F03`, and `R58-F05`:
//! - `R58-F01`: Fragment preset shorthand & case-insensitive kwargs (`drv:`, `wid:`, `DRIVE:`) bind
//!   formal parameters in the evaluator, `collect_expr_chain_stages` expands fragment preset steps
//!   for `{ stage.param: ... }` overrides, and downstream ad-hoc stage overrides (`width`, `haas_ms`)
//!   validate against the owning preset chain stage on preset instantiation.
//! - `R58-F02`: Compound/signed/computed dB ramp endpoints (`(lo_g + 6db)`, `-g`, `lo_calc = -18db + 6db`)
//!   convert dB to linear amplitude on gain ramps, over-less `#section` non-`=` ramps (`a.lpf.cutoff -> hi_f`)
//!   parse as parameter sweeps, bare assignments support trailing routing pipes (`a = Saw() -> flt`),
//!   and next-line `{ ... }` blocks do not hijack prior pattern statements into `LoopStatement`.
//! - `R58-F03`: `Mid/Side` accepts `wid` shorthand and `Reverb` / `Mid/Side` enforce `[0.0..=2.0]`
//!   bounds on `width` and `wid`.
//! - `R58-F05`: Instrument and fragment `preset` calls enforce strict positional arity, reject
//!   duplicate positional + named/shorthand arguments, and reject missing required formal parameters.

use tonalang::{
    compile,
    formatter::tona_fmt,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const FRAMES_FOUR_BEATS: usize = 96_000;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const HALF_F32: f32 = 0.5;
const POW_TWO_I32: i32 = 2;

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
    let sum_sq: f64 = samples
        .iter()
        .map(|&x| f64::from(x).powi(POW_TWO_I32))
        .sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    HALF_F32 * (slice_rms(&stereo.0) + slice_rms(&stereo.1))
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

fn assert_pcm_equiv_frames(label: &str, lhs_src: &str, rhs_src: &str, frames: usize) {
    let lhs_graph = compile_clean_str(lhs_src);
    let rhs_graph = compile_clean_str(rhs_src);
    let lhs_nodes_dbg = format!("{:?}", lhs_graph.nodes);
    let rhs_nodes_dbg = format!("{:?}", rhs_graph.nodes);
    let lhs_pcm = render_stereo(lhs_graph, frames);
    let rhs_pcm = render_stereo(rhs_graph, frames);
    assert!(
        stereo_rms(&lhs_pcm) > MIN_AUDIBLE_RMS,
        "`{label}` rendered silent PCM"
    );
    let diff = max_stereo_diff(&lhs_pcm, &rhs_pcm);
    assert!(
        diff <= PCM_EQUIV_TOL,
        "`{label}` PCM diverged vs reference: max_diff={diff:.6e}\nLHS nodes: {lhs_nodes_dbg}\nRHS nodes: {rhs_nodes_dbg}"
    );
}

fn assert_pcm_equiv(label: &str, lhs_src: &str, rhs_src: &str) {
    assert_pcm_equiv_frames(label, lhs_src, rhs_src, DETERMINISM_FRAMES_2048);
}

#[test]
fn r58_f01_fragment_preset_shorthand_kwargs_stage_expansion_and_downstream_adhoc_overrides() {
    let hdr = concat!(
        r#"bpm: 120
seed: 67
mastering: #raw
automix: off
"#,
        "preset acid_chain(cutoff = 900hz, drive = 2.5) = .lpf(cutoff).overdrive(drive: drive)\n",
        "preset polish(width = 1.0) = .chorus(0.25, mix: 0.35).width(width)\n",
        "preset PolishedSaw = Saw(gain: -9db).polish(1.2)\n",
        "preset L1Acid(cutoff = 900hz) = Saw(gain: -9db).lpf(cutoff)\n",
        "preset L2Acid(c = 1.1khz, d = 2.5) = L1Acid(c).overdrive(drive: d)\n",
        "preset L3Acid(c = 1.2khz, d = 3.5) = L2Acid(c, drive: d).width(1.3)\n",
    );
    let tail_a = r#"#m 1bar {
    a [C2:1bar]
}
song {
    #m
}
"#;
    let base_hdr = r#"bpm: 120
seed: 67
mastering: #raw
automix: off
"#;

    assert_pcm_equiv(
        "fragment_preset_shorthand_drv_kwarg",
        &format!(
            r#"{hdr}a = Saw(gain: -9db).acid_chain(drv: 6.5)
{tail_a}"#
        ),
        &format!(
            r#"{base_hdr}a = Saw(gain: -9db).lpf(900hz).overdrive(drive: 6.5)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "fragment_preset_case_insensitive_DRIVE_kwarg",
        &format!(
            r#"{hdr}a = Saw(gain: -9db).acid_chain(DRIVE: 6.5)
{tail_a}"#
        ),
        &format!(
            r#"{base_hdr}a = Saw(gain: -9db).lpf(900hz).overdrive(drive: 6.5)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "fragment_preset_shorthand_wid_kwarg",
        &format!(
            r#"{hdr}a = Saw(gain: -9db).polish(wid: 1.85)
{tail_a}"#
        ),
        &format!(
            r#"{base_hdr}a = Saw(gain: -9db).chorus(0.25, mix: 0.35).width(1.85)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "preset_using_fragment_stage_overrides_stereo_imager_and_chorus",
        &format!("{hdr}a = PolishedSaw {{ stereo_imager.width: 1.8, chorus.mix: 0.45 }}\n{tail_a}"),
        &format!(
            r#"{base_hdr}a = Saw(gain: -9db).chorus(0.25, mix: 0.45).width(1.8)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "nested_3level_preset_with_adhoc_width_and_haas_ms_overrides",
        &format!("{hdr}a = L3Acid(1.4khz, 4.5, width: 1.8, haas_ms: 6ms)\n{tail_a}"),
        &format!(
            r#"{base_hdr}a = Saw(gain: -9db).lpf(1.4khz).overdrive(drive: 4.5).width(1.8, haas_ms: 6ms)
{tail_a}"#
        ),
    );

    assert_has_error(
        "nested_3level_preset_adhoc_width_oob",
        &format!("{hdr}bad = L3Acid(1.4khz, 4.5, width: 99.0)\nbad [C2]\n"),
    );
    assert_has_error(
        "nested_3level_preset_adhoc_haas_ms_wrong_unit",
        &format!("{hdr}bad = L3Acid(1.4khz, 4.5, haas_ms: 500hz)\nbad [C2]\n"),
    );
}

#[test]
fn r58_f02_compound_signed_computed_db_ramps_overless_ident_ramps_assign_pipes_and_nextline_braces()
{
    let hdr = r#"bpm: 120
seed: 71
mastering: #raw
automix: off
"#;

    assert_pcm_equiv_frames(
        "paren_arithmetic_db_endpoint_lo_plus_6db_to_hi_g",
        &format!(
            r#"{hdr}lo_g = -18db
hi_g = 0db
a = Saw(gain: -6db).gain(-12db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = (lo_g + 6db) -> hi_g
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}a = Saw(gain: -6db).gain(-12db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = -12db -> 0db
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );
    assert_pcm_equiv_frames(
        "signed_neg_g_to_pos_g_db_ramp",
        &format!(
            r#"{hdr}g = 6db
a = Saw(gain: -9db).gain(-6db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = -g -> g
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}a = Saw(gain: -9db).gain(-6db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = -6db -> 6db
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );
    let computed_lhs = format!(
        r#"{hdr}lo_calc = -18db + 6db
hi_g = 0db
a = Saw(gain: -6db).gain(-12db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = lo_calc -> hi_g
}}
song {{
    #m
}}
"#
    );
    assert_pcm_equiv_frames(
        "computed_db_const_lo_calc_to_hi_g",
        &computed_lhs,
        &format!(
            r#"{hdr}a = Saw(gain: -6db).gain(-12db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = -12db -> 0db
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );
    assert!(
        compile(&computed_lhs).diagnostics.is_empty(),
        "computed dB ramp emitted unexpected diagnostics (e.g. W011)"
    );
    assert!(
        tona_fmt(&computed_lhs).contains("lo_calc -> hi_g"),
        "tona_fmt must preserve `lo_calc -> hi_g` AST identifiers"
    );

    assert_pcm_equiv_frames(
        "overless_non_eq_single_target_named_ident_ramp",
        &format!(
            r#"{hdr}hi_f = 3.2khz
a = Saw(gain: -6db).lpf(400hz, res: 0.35)
#m 1bar {{
    a [C3:1bar]
    a.lpf.cutoff -> hi_f
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}a = Saw(gain: -6db).lpf(400hz, res: 0.35)
#m 1bar {{
    a [C3:1bar]
    a.lpf.cutoff -> 3.2khz over 1bar
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );
    assert_pcm_equiv_frames(
        "decl_pipe_saw_arrow_flt",
        &format!(
            r#"{hdr}flt = LadderFilter(cutoff: 1.4khz, res: 0.3)
a = Saw(gain: -6db) -> flt
#m 1bar {{
    a [C3:1bar]
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}flt = LadderFilter(cutoff: 1.4khz, res: 0.3)
a = Saw(gain: -6db)
a -> flt
#m 1bar {{
    a [C3:1bar]
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );
    assert_pcm_equiv_frames(
        "nested_brace_block_after_pattern_stmt_overless_ramp",
        &format!(
            r#"{hdr}flt = LadderFilter(cutoff: 1.4khz, res: 0.3)
a = Saw(gain: -6db)
a -> flt
#m 1bar {{
    a [C3:1bar]
    {{ flt.cutoff = 600hz -> 2.8khz }}
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}flt = LadderFilter(cutoff: 1.4khz, res: 0.3)
a = Saw(gain: -6db)
a -> flt
#m 1bar {{
    a [C3:1bar]
    flt.cutoff = 600hz -> 2.8khz over 1bar
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );
    assert_has_error(
        "same_line_removed_loop_block_still_errors",
        r#"bpm: 120
a = Saw()
loop(4) { a [C3] }
"#,
    );
}

#[test]
fn r58_f03_mid_side_wid_shorthand_and_reverb_mid_side_wid_range_bounds() {
    let hdr = r#"bpm: 120
seed: 61
mastering: #raw
automix: off
"#;
    let tail_p = r#"#m 1bar {
    p [C3:1bar]
}
song {
    #m
}
"#;

    assert_pcm_equiv(
        "mid_side_chain_wid_vs_width",
        &format!(
            r#"{hdr}p = Saw(gain: -9db).chorus(0.25, mix: 0.4).mid_side(wid: 1.75)
{tail_p}"#
        ),
        &format!(
            r#"{hdr}p = Saw(gain: -9db).chorus(0.25, mix: 0.4).mid_side(width: 1.75)
{tail_p}"#
        ),
    );

    let valid_bounds = concat!(
        "bpm: 120\n",
        "p1 = Pulse(width: 0.0, gain: -9db).reverb(0.3, wid: 0.0).mid_side(wid: 0.0)\n",
        "p2 = Pulse(pulse_width: 1.0, gain: -9db).reverb(0.3, wid: 1.0).mid_side(wid: 2.0)\n",
        r#"#m 1bar {
    p1 [C3]
    p2 [G3]
}
song {
    #m
}
"#,
    );
    assert!(!compile_clean_str(valid_bounds).nodes.is_empty());

    let ctx = concat!(
        "bpm: 120\n",
        "p_bare = Pulse(voices: 1, width: 0.25, gain: -9db)\n",
        "r_trk = Saw(gain: -9db).reverb(0.35, wid: 0.8)\n",
        "m_trk = Saw(gain: -9db).mid_side(wid: 1.2)\n",
    );
    for (lbl, bad_stmt) in [
        ("pulse_width_wrong_unit_hz", "bad = Pulse(width: 500hz)"),
        ("pulse_pw_wrong_unit_ms", "bad = Pulse(pulse_width: 20ms)"),
        ("pulse_width_oob_high", "bad = Pulse(width: 1.8)"),
        ("pulse_pw_oob_neg", "bad = Pulse(pulse_width: -0.2)"),
        ("pulse_pw_alias_oob_high", "bad = Pulse(pw: 99.0)"),
        ("synth_width_oob_high", "bad = Synth(width: 2.5)"),
        ("synth_pwm_oob_neg", "bad = Synth(pwm: -0.5)"),
        ("osc_pw_oob_high", "bad = Osc(#square, pulse_width: 5.0)"),
        (
            "clone_bare_pulse_width_oob_18",
            "bad = p_bare { width: 1.8 }",
        ),
        (
            "clone_bare_pulse_pw_oob_neg",
            "bad = p_bare(pulse_width: -0.3)",
        ),
        ("reverb_ctor_wid_oob", "bad = Reverb(wid: 99.0)"),
        ("reverb_chain_wid_oob", "bad = Saw().reverb(0.3, wid: -0.5)"),
        ("midside_ctor_wid_oob", "bad = MidSide(wid: 99.0)"),
        ("midside_chain_wid_oob", "bad = Saw().mid_side(wid: -1.0)"),
        ("clone_reverb_wid_oob", "bad = r_trk { reverb.wid: 99.0 }"),
        (
            "clone_midside_wid_oob",
            "bad = m_trk { mid_side.wid: 99.0 }",
        ),
    ] {
        assert_has_error(lbl, &format!("{ctx}{bad_stmt}\nr_trk [C3]\n"));
    }
    for (lbl, bad_sec) in [
        (
            "section_pulse_pw_ramp_oob",
            "p_bare.pulse_width = 0.2 -> 1.8",
        ),
        (
            "section_reverb_wid_ramp_oob",
            "r_trk.reverb.wid = 0.2 -> 99.0",
        ),
        (
            "section_midside_wid_ramp_oob",
            "m_trk.mid_side.wid = 0.5 -> 99.0",
        ),
    ] {
        assert_has_error(
            lbl,
            &format!(
                r#"{ctx}#m 2bars {{
    r_trk [C3:2bars]
    {bad_sec}
}}
song {{
    #m
}}
"#
            ),
        );
    }
}

#[test]
fn r58_f05_preset_strict_arity_duplicate_positional_named_and_missing_required_params() {
    let hdr = concat!(
        r#"bpm: 120
seed: 79
mastering: #raw
automix: off
"#,
        "preset BaseAcid(cutoff = 900hz, drive = 2.5) = Saw(gain: -9db).lpf(cutoff).overdrive(drive: drive)\n",
        "preset ReqAcid(cutoff, drive) = Saw(gain: -9db).lpf(cutoff).overdrive(drive: drive)\n",
        "preset StaticFm = Fm(gain: -9db).wid(1.25)\n",
        "preset acid_chain(cutoff = 900hz, drive = 2.5) = .lpf(cutoff).overdrive(drive: drive)\n",
        "preset polish(width = 1.0) = .chorus(0.25, mix: 0.35).width(width)\n",
        "preset req_fx(cutoff, drive) = .lpf(cutoff).overdrive(drive: drive)\n",
    );

    for (lbl, bad_stmt) in [
        (
            "inst_preset_extra_pos_arg",
            "bad = BaseAcid(900hz, 2.5, 999khz)",
        ),
        ("inst_0param_preset_extra_pos_arg", "bad = StaticFm(999khz)"),
        (
            "inst_preset_dup_pos_and_named",
            "bad = BaseAcid(900hz, cutoff: 1.4khz)",
        ),
        (
            "inst_preset_dup_pos_and_shorthand_drv",
            "bad = BaseAcid(900hz, 2.5, drv: 3.5)",
        ),
        ("inst_preset_missing_required_arg", "bad = ReqAcid(900hz)"),
        (
            "frag_preset_dup_pos_and_named",
            "bad = Saw().acid_chain(900hz, cutoff: 1.4khz)",
        ),
        (
            "frag_preset_dup_pos_and_shorthand_wid",
            "bad = Saw().polish(1.2, wid: 1.5)",
        ),
        (
            "frag_preset_missing_required_arg",
            "bad = Saw().req_fx(900hz)",
        ),
    ] {
        assert_has_error(lbl, &format!("{hdr}{bad_stmt}\nbad [C2]\n"));
    }

    let tail_a = r#"#m 1bar {
    a [C2:1bar]
}
song {
    #m
}
"#;
    let explicit_ref = r#"bpm: 120
seed: 79
mastering: #raw
automix: off
a = Saw(gain: -9db).lpf(1.2khz).overdrive(drive: 3.5)
#m 1bar {
    a [C2:1bar]
}
song {
    #m
}
"#;
    assert_pcm_equiv(
        "req_acid_valid_positional_args",
        &format!("{hdr}a = ReqAcid(1.2khz, 3.5)\n{tail_a}"),
        explicit_ref,
    );
    assert_pcm_equiv(
        "req_fx_valid_positional_and_shorthand_named_args",
        &format!(
            r#"{hdr}a = Saw(gain: -9db).req_fx(1.2khz, drv: 3.5)
{tail_a}"#
        ),
        explicit_ref,
    );
}
