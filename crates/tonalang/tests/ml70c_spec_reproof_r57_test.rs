//! `ML.70c` Round-57 Gate R regression suite covering `R57-F01` .. `R57-F05`:
//! - `R57-F01`: `Pulse(width: ...)` and `p1 { width: ... }` translate `"width"` (and `"pwm"`)
//!   onto `PolySynth` pulse duty cycle (`timbre`), clear competing aliases on root overrides,
//!   and preserve root duty cycle when cloning `Pulse(width: ...).width(...)` with `{ width: ... }`.
//! - `R57-F02`: `wid` shorthand normalizes to `StereoImager` / `width` across constructors,
//!   track clones, `.wid(...)` preset stage overrides, and strict OOB range diagnostics.
//! - `R57-F03`: `definition_root_overrides` excludes declared formal preset parameters already
//!   referenced in the preset body so `DirectAcid` / `TopAcid` / `AcidLib.AcidVoice` never
//!   splice phantom companion `LadderFilter` stages or hijack `.lpf(...)`.
//! - `R57-F04`: Parameterized chain-fragment presets (`.acid_chain(...)`) enforce caller
//!   positional/named sink bounds, arity, and unknown-keyword-argument diagnostics.
//! - `R57-F05`: `#section` `over`-less assignment ramps (`a.amp.gain = lo_g -> hi_g`) accept
//!   identifier endpoints (single and multi-segment) while preserving `a = Saw() -> fx` pipes.

use tonalang::{
    compile,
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
const MIN_DUTY_DIFF_RMS: f32 = 0.01;
const HALF_F32: f32 = 0.5;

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
fn diff_rms(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    if a.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
        .sum();
    (sum_sq / (a.len() as f64)).sqrt() as f32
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
fn r57_f01_pulse_width_duty_cycle_translation_and_clone_imager_preservation() {
    let hdr = "bpm: 120\nseed: 31\nmastering: #raw\nautomix: off\n";
    let tail_m = "#m 1bar {\n    p [C3:1bar]\n}\nsong {\n    #m\n}\n";

    let p_w15 = format!(
        "{hdr}p = Pulse(voices: 1, unison: 0, pitch_drift: 0, width: 0.15, gain: -6db)\n{tail_m}"
    );
    let p_pw15 = format!(
        "{hdr}p = Pulse(voices: 1, unison: 0, pitch_drift: 0, pulse_width: 0.15, gain: -6db)\n{tail_m}"
    );
    let p_w85 = format!(
        "{hdr}p = Pulse(voices: 1, unison: 0, pitch_drift: 0, width: 0.85, gain: -6db)\n{tail_m}"
    );
    let p_pw85 = format!(
        "{hdr}p = Pulse(voices: 1, unison: 0, pitch_drift: 0, pulse_width: 0.85, gain: -6db)\n{tail_m}"
    );
    assert_pcm_equiv("pulse_width_015_vs_pulse_width_alias", &p_w15, &p_pw15);
    assert_pcm_equiv("pulse_width_085_vs_pulse_width_alias", &p_w85, &p_pw85);

    let pcm15 = render_stereo(compile_clean_str(&p_w15), DETERMINISM_FRAMES_2048);
    let pcm85 = render_stereo(compile_clean_str(&p_w85), DETERMINISM_FRAMES_2048);
    assert!(
        diff_rms(&pcm15.0, &pcm85.0) > MIN_DUTY_DIFF_RMS,
        "`Pulse(width: 0.15)` vs `Pulse(width: 0.85)` must render distinct duty cycles"
    );

    assert_pcm_equiv(
        "pulse_clone_brace_width_085_vs_pulse_width_085",
        &format!(
            "{hdr}p0 = Pulse(voices: 1, unison: 0, pitch_drift: 0, width: 0.15, gain: -6db)\np = p0 {{ width: 0.85 }}\n{tail_m}"
        ),
        &p_pw85,
    );
    assert_pcm_equiv(
        "pulse_clone_pw_overrides_prior_width_alias",
        &format!(
            "{hdr}p0 = Pulse(voices: 1, unison: 0, pitch_drift: 0, width: 0.85, gain: -6db)\np = p0 {{ pw: 0.15 }}\n{tail_m}"
        ),
        &p_pw15,
    );

    assert_pcm_equiv(
        "pulse_with_stereo_imager_clone_bare_width_preserves_duty_cycle",
        &format!(
            "{hdr}p0 = Pulse(voices: 1, unison: 0, pitch_drift: 0, width: 0.2, gain: -6db).chorus(0.25, mix: 0.4).width(1.2)\np = p0 {{ width: 1.8, haas_ms: 6ms }}\n{tail_m}"
        ),
        &format!(
            "{hdr}p = Pulse(voices: 1, unison: 0, pitch_drift: 0, pulse_width: 0.2, gain: -6db).chorus(0.25, mix: 0.4).width(1.8, haas_ms: 6ms)\n{tail_m}"
        ),
    );
}

#[test]
fn r57_f02_wid_shorthand_alias_across_imager_clones_presets_and_oob_bounds() {
    let hdr = "bpm: 120\nseed: 37\nmastering: #raw\nautomix: off\n";
    let tail_m = "#m 1bar {\n    p [C3:1bar]\n}\nsong {\n    #m\n}\n";

    assert_pcm_equiv(
        "stereo_imager_ctor_wid_alias_vs_width",
        &format!(
            "{hdr}p = Saw(gain: -9db)\nch = Chorus(rate: 0.25, mix: 0.4)\nim = StereoImager(wid: 1.75, haas_ms: 5ms)\np -> ch -> im\n{tail_m}"
        ),
        &format!(
            "{hdr}p = Saw(gain: -9db).chorus(0.25, mix: 0.4).width(1.75, haas_ms: 5ms)\n{tail_m}"
        ),
    );

    assert_pcm_equiv(
        "wavetable_4th_gen_clone_width_wid_haas_ms_amp_indexed",
        &format!(
            "{hdr}w1 = Wavetable(position: 0.5, gain: -8db).gain(-4db, pan: 0.2).chorus(0.25, mix: 0.4).wid(1.2).gain(-2db)\nw2 = w1(amp#1.gain: -1db, width: 1.75)\nw3 = w2 {{ haas_ms: 6ms, amp#2.pan: -0.35 }}\np = w3(stereo_imager.wid: 0.35)\n{tail_m}"
        ),
        &format!(
            "{hdr}p = Wavetable(position: 0.5, gain: -8db).gain(-1db, pan: 0.2).chorus(0.25, mix: 0.4).width(0.35, haas_ms: 6ms).gain(-2db, pan: -0.35)\n{tail_m}"
        ),
    );

    assert_pcm_equiv(
        "preset_with_wid_stage_overridden_via_stereo_imager_width_and_chorus",
        &format!(
            "{hdr}preset WideFm = Fm(gain: -9db).chorus(0.2, mix: 0.35).wid(1.25)\nf1 = WideFm {{ stereo_imager.width: 1.75, chorus.mix: 0.45 }}\np = f1(haas_ms: 6ms)\n{tail_m}"
        ),
        &format!(
            "{hdr}p = Fm(gain: -9db).chorus(0.2, mix: 0.45).width(1.75, haas_ms: 6ms)\n{tail_m}"
        ),
    );

    let oob_ctx = "bpm: 120\na = Saw().gain(-6db).width(1.0)\nt1 = Saw(gain: -9db).chorus(0.2, mix: 0.35).width(1.25)\n";
    for (lbl, bad_stmt) in [
        ("ctor_imager_wid_99", "bad = StereoImager(wid: 99.0)"),
        (
            "clone_imager_wid_99",
            "bad = t1 { stereo_imager.wid: 99.0 }",
        ),
        ("clone_bare_wid_99", "bad = t1 { wid: 99.0 }"),
    ] {
        assert_has_error(lbl, &format!("{oob_ctx}{bad_stmt}\na [C3]\n"));
    }
    assert_has_error(
        "overless_wid_alias_oob",
        &format!(
            "{oob_ctx}#m 1bar {{\n    a [C3]\n    a.stereo_imager.wid = 0.5 -> 99.0\n}}\nsong {{\n    #m\n}}\n"
        ),
    );
}

#[test]
fn r57_f03_preset_consumed_formal_params_do_not_leak_phantom_root_or_ladder_filter() {
    let hdr = concat!(
        "bpm: 120\nseed: 47\nmastering: #raw\nautomix: off\n",
        "preset BaseAcid(cutoff = 900hz, drive = 2.5) = Saw(gain: -9db).lpf(cutoff).overdrive(drive: drive)\n",
        "preset TopAcid(c = 1.2khz, d = 3.5) = BaseAcid(c, drive: d).width(1.3)\n",
        "preset DirectAcid(cutoff = 1.4khz, drive = 2.5) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)\n",
        "module AcidLib {\n    preset AcidVoice(cutoff = 900hz, drive = 2.5) = Saw(gain: -9db).lpf(cutoff).overdrive(drive: drive)\n}\n",
    );
    let direct_ref = "bpm: 120\nseed: 47\nmastering: #raw\nautomix: off\na = Saw(cutoff: 1.4khz, gain: -9db).overdrive(drive: 4.5)\n#m 1bar {\n    a [C2:1bar]\n}\nsong {\n    #m\n}\n";

    let call_src = format!(
        "{hdr}a = DirectAcid(cutoff: 1.4khz, drive: 4.5)\n#m 1bar {{\n    a [C2:1bar]\n}}\nsong {{\n    #m\n}}\n"
    );
    let call_graph = compile_clean_str(&call_src);
    assert!(
        !call_graph.nodes.keys().any(|id| id.ends_with("_filter")),
        "`DirectAcid(cutoff: 1.4khz, drive: 4.5)` must not synthesize phantom companion `_filter`: {:?}",
        call_graph.nodes.keys().collect::<Vec<_>>()
    );
    assert_pcm_equiv("direct_acid_call_vs_explicit", &call_src, direct_ref);

    let brace_src = format!(
        "{hdr}a = DirectAcid {{ cutoff: 1.4khz, drive: 4.5 }}\n#m 1bar {{\n    a [C2:1bar]\n}}\nsong {{\n    #m\n}}\n"
    );
    assert_pcm_equiv("direct_acid_brace_vs_explicit", &brace_src, direct_ref);

    assert_pcm_equiv(
        "nested_top_acid_positional_vs_explicit",
        &format!(
            "{hdr}a = TopAcid(1.4khz, 4.5)\n#m 1bar {{\n    a [C2:1bar]\n}}\nsong {{\n    #m\n}}\n"
        ),
        "bpm: 120\nseed: 47\nmastering: #raw\nautomix: off\na = Saw(gain: -9db).lpf(1.4khz).overdrive(drive: 4.5).width(1.3)\n#m 1bar {\n    a [C2:1bar]\n}\nsong {\n    #m\n}\n",
    );

    assert_pcm_equiv(
        "module_acid_voice_named_vs_explicit",
        &format!(
            "{hdr}a = AcidLib.AcidVoice(cutoff: 1.4khz, drive: 4.5)\n#m 1bar {{\n    a [C2:1bar]\n}}\nsong {{\n    #m\n}}\n"
        ),
        "bpm: 120\nseed: 47\nmastering: #raw\nautomix: off\na = Saw(gain: -9db).lpf(1.4khz).overdrive(drive: 4.5)\n#m 1bar {\n    a [C2:1bar]\n}\nsong {\n    #m\n}\n",
    );

    assert_pcm_equiv(
        "direct_acid_extra_non_formal_pan_override_still_applies",
        &format!(
            "{hdr}a = DirectAcid(cutoff: 1.4khz, drive: 4.5, pan: -0.35)\n#m 1bar {{\n    a [C2:1bar]\n}}\nsong {{\n    #m\n}}\n"
        ),
        "bpm: 120\nseed: 47\nmastering: #raw\nautomix: off\na = Saw(cutoff: 1.4khz, gain: -9db, pan: -0.35).overdrive(drive: 4.5)\n#m 1bar {\n    a [C2:1bar]\n}\nsong {\n    #m\n}\n",
    );
}

#[test]
fn r57_f04_chain_fragment_preset_caller_positional_named_sink_bounds_and_unknown_kwargs() {
    let hdr = concat!(
        "bpm: 120\nseed: 47\nmastering: #raw\nautomix: off\n",
        "preset acid_chain(cutoff = 900hz, drive = 2.5) = .lpf(cutoff).overdrive(drive: drive)\n",
    );

    assert_pcm_equiv(
        "acid_chain_valid_mixed_positional_and_named",
        &format!(
            "{hdr}a = Saw(gain: -9db).acid_chain(1.2khz, drive: 3.5)\n#m 1bar {{\n    a [C2:1bar]\n}}\nsong {{\n    #m\n}}\n"
        ),
        "bpm: 120\nseed: 47\nmastering: #raw\nautomix: off\na = Saw(gain: -9db).lpf(1.2khz).overdrive(drive: 3.5)\n#m 1bar {\n    a [C2:1bar]\n}\nsong {\n    #m\n}\n",
    );

    for (lbl, bad_stmt) in [
        (
            "frag_preset_named_drive_oob_low",
            "bad = Saw().acid_chain(drive: 0.3)",
        ),
        (
            "frag_preset_named_drive_oob_high",
            "bad = Saw().acid_chain(drive: 99.0)",
        ),
        (
            "frag_preset_pos_drive_oob_low",
            "bad = Saw().acid_chain(900hz, 0.3)",
        ),
        (
            "frag_preset_pos_cutoff_oob_low",
            "bad = Saw().acid_chain(1hz, 2.5)",
        ),
        (
            "frag_preset_unknown_kwarg",
            "bad = Saw().acid_chain(bogus_kw: 1.0)",
        ),
        (
            "frag_preset_extra_positional",
            "bad = Saw().acid_chain(900hz, 2.5, 1.0)",
        ),
    ] {
        assert_has_error(lbl, &format!("{hdr}{bad_stmt}\nbad [C2]\n"));
    }
}

#[test]
fn r57_f05_overless_section_assignment_ramps_accept_identifier_endpoints_and_preserve_decl_pipes() {
    let named_end_lhs = concat!(
        "bpm: 120\nseed: 41\nmastering: #raw\nautomix: off\n",
        "lo_g = -12db\nhi_g = 0db\nlo_w = 0.2\nhi_w = 1.8\n",
        "a = Saw(gain: -6db).chorus(0.35, mix: 0.45).gain(-12db).width(0.2)\n",
        "#m 1bar {\n    a [C3:1bar]\n    a.amp.gain = lo_g -> hi_g\n    a.stereo_imager.width = lo_w -> hi_w\n}\nsong {\n    #m\n}\n",
    );
    let named_end_rhs = concat!(
        "bpm: 120\nseed: 41\nmastering: #raw\nautomix: off\n",
        "a = Saw(gain: -6db).chorus(0.35, mix: 0.45).gain(-12db).width(0.2)\n",
        "#m 1bar {\n    a [C3:1bar]\n    a.amp.gain = -12db -> 0db\n    a.stereo_imager.width = 0.2 -> 1.8\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv_frames(
        "overless_named_ident_ramp_vs_literals",
        named_end_lhs,
        named_end_rhs,
        FRAMES_FOUR_BEATS,
    );

    let multiseg_ident_lhs = concat!(
        "bpm: 120\nseed: 41\nmastering: #raw\nautomix: off\n",
        "lo_w = 0.1\nmid_w = 1.8\n",
        "a = Saw(gain: -6db).chorus(0.35, mix: 0.45).width(0.1)\n",
        "#m 1bar {\n    a [C3:1bar]\n    a.stereo_imager.width = lo_w -> mid_w -> lo_w\n}\nsong {\n    #m\n}\n",
    );
    let multiseg_ident_rhs = concat!(
        "bpm: 120\nseed: 41\nmastering: #raw\nautomix: off\n",
        "a = Saw(gain: -6db).chorus(0.35, mix: 0.45).width(0.1)\n",
        "#m 1bar {\n    a [C3:1bar]\n    a.stereo_imager.width = 0.1 -> 1.8 -> 0.1\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv_frames(
        "overless_multiseg_ident_ramp_vs_literals",
        multiseg_ident_lhs,
        multiseg_ident_rhs,
        FRAMES_FOUR_BEATS,
    );

    let parsed_decl_pipe =
        tonalang::parser::parse_script("let a = Saw() -> fx").expect("parse let pipe");
    assert!(
        matches!(
            parsed_decl_pipe.body.as_slice(),
            [
                tonalang::types::Statement::Declaration { .. },
                tonalang::types::Statement::PipeStatement { .. }
            ]
        ),
        "`let a = Saw() -> fx` must still parse as Declaration + PipeStatement, got: {:?}",
        parsed_decl_pipe.body
    );

    let decl_pipe_lhs = concat!(
        "bpm: 120\nseed: 41\nmastering: #raw\nautomix: off\n",
        "fx = Chorus(rate: 0.25, mix: 0.4)\n",
        "a = Saw(gain: -9db)\n",
        "a -> fx -> out\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let decl_pipe_rhs = concat!(
        "bpm: 120\nseed: 41\nmastering: #raw\nautomix: off\n",
        "a = Saw(gain: -9db).chorus(0.25, mix: 0.4)\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv(
        "declaration_pipe_still_routes_audio",
        decl_pipe_lhs,
        decl_pipe_rhs,
    );
}
