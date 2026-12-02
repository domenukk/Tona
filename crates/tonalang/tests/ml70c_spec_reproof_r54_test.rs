//! `ML.70c` Round-54 Gate R regression suite covering `R54-F01` .. `R54-F04`:
//! - `R54-F01`: `LowPass(cutoff, drv: ...)` constructors (standalone, chained, brace-configured,
//!   and inline-LFO-modulated) promote `"LowPass"` -> `"LadderFilter"` and migrate `"drv"` ->
//!   `"drive"` / `"q"` -> `"resonance"`; single-stage `LowPass` clones (`fx2 = fx1(drv: 4)` and
//!   `fx2 = fx1 { drv: 4 }`) normalize `"drv"` -> `"drive"` without dropping `drv:` against the
//!   seeded `"drive": 0.0` default.
//! - `R54-F02`: `Evaluator::apply_mix_row` resolves the post-insert-FX chain tail via
//!   `routing_graph::find_chain_tail` so standalone continuation chains (`a\n    .lpf(...)\n    .chorus(...)`)
//!   feed post-FX audio into channel strips and `mix {}` return sends.
//! - `R54-F03`: Dotted stage overrides (`fx1(lpf#1.cutoff: 999khz)`) and brace-form track/FX
//!   clones (`fx1 { lpf#1.cutoff: 999khz }`, `fx1 { drv: 999 }`) enforce parameter range bounds.
//! - `R54-F04`: `tona_fmt_fix` extracts `.send(...)` calls from single-line standalone mixed
//!   method chains (`a.lpf(900hz).send(fx1, -6db).chorus(0.2).send(fx2, -9db)`).

use tonalang::{
    compile, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_MOD_PCM_DELTA: f32 = 2.0e-3;
const HALF_F32: f32 = 0.5;
const EXPECTED_SINGLE_OCCURRENCE: usize = 1;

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
fn r54_f01a_lowpass_constructor_with_drv_and_lfo_promotes_to_ladder() {
    let hdr = r#"bpm: 120
seed: 11
mastering: #raw
automix: off
a = Saw(gain: -9db)
"#;
    let tail = r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#;

    let ref_chained = format!(
        r#"{hdr}fx = LadderFilter(cutoff: 1.8khz, drive: 4).chorus(0.2)
a -> fx
{tail}"#
    );
    let lhs_chained = format!(
        r#"{hdr}fx = LowPass(1.8khz, drv: 4).chorus(0.2)
a -> fx
{tail}"#
    );
    assert_pcm_equiv(
        "ctor_lowpass_chained_with_drv_promotes_to_ladder",
        &lhs_chained,
        &ref_chained,
    );

    let ref_decl = format!(
        r#"{hdr}fx = LadderFilter(cutoff: 1.8khz, drive: 4)
a -> fx
{tail}"#
    );
    let lhs_decl = format!(
        r#"{hdr}fx = LowPass(1.8khz, drv: 4)
a -> fx
{tail}"#
    );
    assert_pcm_equiv(
        "ctor_lowpass_decl_with_drv_promotes_to_ladder",
        &lhs_decl,
        &ref_decl,
    );

    let lhs_brace_decl = format!("{hdr}fx = LowPass {{ cutoff: 1.8khz, drv: 4 }}\na -> fx\n{tail}");
    assert_pcm_equiv(
        "ctor_lowpass_brace_decl_with_drv_promotes_to_ladder",
        &lhs_brace_decl,
        &ref_decl,
    );

    let ref_q = format!(
        r#"{hdr}fx = LadderFilter(cutoff: 1.8khz, res: 0.45, drive: 4)
a -> fx
{tail}"#
    );
    let lhs_q = format!(
        r#"{hdr}fx = LowPass(1.8khz, 0.45, drv: 4)
a -> fx
{tail}"#
    );
    assert_pcm_equiv(
        "ctor_lowpass_positional_q_migrates_to_resonance",
        &lhs_q,
        &ref_q,
    );

    let ref_lfo = format!(
        r#"{hdr}fx = LadderFilter(cutoff: 1.8khz, drive: 2 + Lfo(3hz, shape: #sine) * 3)
a -> fx
{tail}"#
    );
    let lhs_lfo = format!(
        r#"{hdr}fx = LowPass(1.8khz, drv: 2 + Lfo(3hz, shape: #sine) * 3)
a -> fx
{tail}"#
    );
    assert_pcm_equiv("ctor_lowpass_inline_lfo_drv_modulation", &lhs_lfo, &ref_lfo);
    let static_drv2 = format!(
        r#"{hdr}fx = LadderFilter(cutoff: 1.8khz, drive: 2)
a -> fx
{tail}"#
    );
    let pcm_mod = render_stereo(compile_clean_str(&lhs_lfo), DETERMINISM_FRAMES_2048);
    let pcm_static = render_stereo(compile_clean_str(&static_drv2), DETERMINISM_FRAMES_2048);
    assert!(
        max_stereo_diff(&pcm_mod, &pcm_static) > MIN_MOD_PCM_DELTA,
        "Inline LFO on `LowPass(..., drv: 2 + Lfo(...) * 3)` must audibly modulate drive"
    );
}

#[test]
fn r54_f01b_single_stage_lowpass_clone_call_and_brace_drv_override() {
    let hdr = r#"bpm: 120
seed: 11
mastering: #raw
automix: off
a = Saw(gain: -9db)
"#;
    let tail = r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#;
    let ref_drv4 = format!(
        r#"{hdr}fx_r = LadderFilter(cutoff: 1.8khz, drive: 4)
a -> fx_r
{tail}"#
    );
    let ref_drv0 = format!(
        r#"{hdr}fx_r = LadderFilter(cutoff: 1.8khz, drive: 0)
a -> fx_r
{tail}"#
    );
    let ref_drv6 = format!(
        r#"{hdr}fx_r = LadderFilter(cutoff: 1.8khz, drive: 6)
a -> fx_r
{tail}"#
    );

    let call_clone = format!(
        r#"{hdr}fx1 = LowPass(1.8khz)
fx2 = fx1(drv: 4)
a -> fx2
{tail}"#
    );
    let brace_clone = format!(
        r#"{hdr}fx1 = LowPass(1.8khz)
fx2 = fx1 {{ drv: 4 }}
a -> fx2
{tail}"#
    );
    assert_pcm_equiv(
        "single_stage_lowpass_call_clone_drv4",
        &call_clone,
        &ref_drv4,
    );
    assert_pcm_equiv(
        "single_stage_lowpass_brace_clone_drv4",
        &brace_clone,
        &ref_drv4,
    );

    let pcm_drv4 = render_stereo(compile_clean_str(&call_clone), DETERMINISM_FRAMES_2048);
    let pcm_drv0 = render_stereo(compile_clean_str(&ref_drv0), DETERMINISM_FRAMES_2048);
    assert!(
        max_stereo_diff(&pcm_drv4, &pcm_drv0) > MIN_MOD_PCM_DELTA,
        "Single-stage cloned `fx1(drv: 4)` must not stay stuck at `drive: 0.0`"
    );

    let gen2_call = format!(
        r#"{hdr}fx1 = LowPass(1.8khz)
fx2 = fx1(drv: 4)
fx3 = fx2 {{ drv: 6 }}
a -> fx3
{tail}"#
    );
    assert_pcm_equiv(
        "2nd_gen_single_stage_ladder_clone_drv6",
        &gen2_call,
        &ref_drv6,
    );
}

#[test]
fn r54_f02_standalone_insert_chain_splices_mix_strip_and_sends_post_fx() {
    let base_hdr = concat!(
        r#"bpm: 120
seed: 19
mastering: #raw
automix: off
"#,
        r#"a = Saw(gain: -9db)
b = Sine(gain: -11db)
"#,
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\n",
        "fx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n",
    );
    let base_song = r#"#m 1bar {
    a [C3:1bar]
    b [G3:1bar]
}
song {
    #m
}
"#;
    let inline_ref = concat!(
        r#"bpm: 120
seed: 19
mastering: #raw
automix: off
"#,
        r#"a = Saw(gain: -9db).lpf(900hz).chorus(0.2)
b = Sine(gain: -11db)
"#,
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\n",
        "fx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n",
        r#"mix {
    a -3db pan: -0.2 fx1: -6db fx2: -9db
}
"#,
        r#"#m 1bar {
    a [C3:1bar]
    b [G3:1bar]
}
song {
    #m
}
"#,
    );

    let standalone_multiline = format!(
        r#"{base_hdr}a
    .lpf(900hz)
    .chorus(0.2)
mix {{
    a -3db pan: -0.2 fx1: -6db fx2: -9db
}}
{base_song}"#
    );
    assert_pcm_equiv(
        "standalone_multiline_insert_fx_before_mix_row",
        &standalone_multiline,
        inline_ref,
    );

    let raw_mixed_multiline = format!(
        r#"{base_hdr}a
    .lpf(900hz)
    .send(fx1, -6db)
    .chorus(0.2)
    .send(fx2, -9db)
mix {{
    a -3db pan: -0.2
}}
{base_song}"#
    );
    let fixed_mixed = tona_fmt_fix(&raw_mixed_multiline);
    assert!(!fixed_mixed.contains(".send("));
    assert_pcm_equiv(
        "tona_fmt_fix_multiline_mixed_insert_and_sends",
        &fixed_mixed,
        inline_ref,
    );
}

#[test]
fn r54_f03_dotted_and_brace_fx_clone_override_oob_range_diagnostics() {
    let oob_cases: [(&str, &str); 17] = [
        ("call_oob_drv_high", "fx_bad = fx1(drv: 999)"),
        ("call_oob_drv_neg", "fx_bad = fx1(drv: -1)"),
        ("call_oob_res_high", "fx_bad = fx1(res: 99)"),
        ("call_oob_mix_high", "fx_bad = fx1(mix: 5.0)"),
        ("call_oob_cutoff_high", "fx_bad = fx1(cutoff: 999khz)"),
        (
            "call_oob_dotted_lpf1_cutoff",
            "fx_bad = fx1(lpf#1.cutoff: 999khz)",
        ),
        (
            "call_oob_dotted_dist_drv",
            "fx_bad = fx1(distortion.drv: 999)",
        ),
        (
            "call_oob_tier3_lp_drv",
            r#"fx_lp = LowPass(1.8khz).chorus(0.2)
fx_bad = fx_lp(drv: 999)"#,
        ),
        ("brace_oob_drv_high", "fx_bad = fx1 { drv: 999 }"),
        ("brace_oob_drv_neg", "fx_bad = fx1 { drv: -1 }"),
        ("brace_oob_res_high", "fx_bad = fx1 { res: 99 }"),
        ("brace_oob_mix_high", "fx_bad = fx1 { mix: 5.0 }"),
        ("brace_oob_cutoff_high", "fx_bad = fx1 { cutoff: 999khz }"),
        (
            "brace_oob_dotted_lpf1_cutoff",
            "fx_bad = fx1 { lpf#1.cutoff: 999khz }",
        ),
        (
            "brace_bad_stage_idx",
            "fx_bad = fx1 { lpf#9.cutoff: 500hz }",
        ),
        (
            "brace_bad_unknown_key",
            "fx_bad = fx1 { nonexistent_xyz: 1.0 }",
        ),
        ("ctor_oob_lowpass_drv", "fx_bad = LowPass(1.8khz, drv: 999)"),
    ];
    for (lbl, bad_decl) in oob_cases {
        let src = format!(
            r#"bpm: 120
a = Saw()
fx1 = LowPass(1.8khz).distortion(drv: 3, mix: 0.4).lpf(900hz, res: 0.3).reverb(mix: 0.15)
{bad_decl}
a [C3]
"#
        );
        let diags = compile(&src).diagnostics;
        assert!(
            diags.iter().any(|d| d.severity == SEVERITY_ERROR),
            "`{lbl}` (`{bad_decl}`) failed to emit SEVERITY_ERROR; got: {diags:?}"
        );
    }

    let valid_src = concat!(
        r#"bpm: 120
a = Saw()
"#,
        "fx1 = LowPass(1.8khz).distortion(drv: 3, mix: 0.4).lpf(900hz, res: 0.3).reverb(mix: 0.15)\n",
        "fx2 = fx1(lpf#1.cutoff: 2.2khz, drv: 5)\n",
        "fx3 = fx2 { lpf#2.cutoff: 750hz, mix: 0.25 }\n",
        r#"a -> fx3
a [C3]
"#,
    );
    let _graph = compile_clean_str(valid_src);
}

#[test]
fn r54_f04_tona_fmt_fix_singleline_standalone_mixed_send_extraction() {
    let base_hdr = concat!(
        r#"bpm: 120
seed: 19
mastering: #raw
automix: off
"#,
        r#"a = Saw(gain: -9db)
b = Sine(gain: -11db)
"#,
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\n",
        "fx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n",
    );
    let base_song = r#"#m 1bar {
    a [C3:1bar]
    b [G3:1bar]
}
song {
    #m
}
"#;
    let canon_ref = concat!(
        r#"bpm: 120
seed: 19
mastering: #raw
automix: off
"#,
        r#"a = Saw(gain: -9db).lpf(900hz).chorus(0.2)
b = Sine(gain: -11db)
"#,
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\n",
        "fx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n",
        r#"mix {
    a fx1: -6db fx2: -9db
}
"#,
        r#"#m 1bar {
    a [C3:1bar]
    b [G3:1bar]
}
song {
    #m
}
"#,
    );

    for (lbl, chain_line) in [
        (
            "singleline_lpf_send_chorus_send",
            "a.lpf(900hz).send(fx1, -6db).chorus(0.2).send(fx2, -9db) // inline sends",
        ),
        (
            "singleline_send_first_lpf_chorus_send",
            "a.send(fx1, -6db).lpf(900hz).chorus(0.2).send(fx2, -9db)",
        ),
    ] {
        let raw = format!("{base_hdr}{chain_line}\n{base_song}");
        let fixed = tona_fmt_fix(&raw);
        assert!(
            !fixed.contains(".send("),
            "`{lbl}` left `.send(` in output:\n{fixed}"
        );
        assert_eq!(
            format_script(&fixed),
            fixed,
            "`{lbl}` format_script idempotence"
        );
        assert_eq!(tona_fmt(&fixed), fixed, "`{lbl}` tona_fmt idempotence");
        assert_eq!(
            tona_fmt_fix(&fixed),
            fixed,
            "`{lbl}` tona_fmt_fix 2nd-pass idempotence"
        );
        assert_eq!(fixed.matches("fx1:").count(), EXPECTED_SINGLE_OCCURRENCE);
        assert_eq!(fixed.matches("fx2:").count(), EXPECTED_SINGLE_OCCURRENCE);
        assert_pcm_equiv(lbl, &fixed, canon_ref);
    }
}
