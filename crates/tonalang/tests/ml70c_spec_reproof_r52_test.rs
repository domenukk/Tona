//! `ML.70c` Round-52 Gate R regression suite covering `R52-F01` .. `R52-F05`:
//! - `R52-F01`: `Parser::can_continue_additive` relies on `config_depth > 0` or true unclosed
//!   expression delimiters rather than paren-less `parse_same_line_trailing_args` `call_depth`,
//!   so bare pattern statements (`t [C3:1bar]`, `t (p_cut * 4)`) never swallow next-line unary
//!   `-expr` / `+expr` modulation cables.
//! - `R52-F02`: Cloned multi-stage non-generator FX chains (`fx2 = fx1(drv: 2.0, mix: 0.25)` ->
//!   `fx3 = fx2 { cutoff: 240hz }` -> `fx4 = fx3(distortion.mix: 0.6)`) validate and route bare
//!   and dotted overrides to the matching stage across 1st, 2nd, and Nth-generation clones.
//! - `R52-F03`: `tona_fmt_fix` expands single-line `mix { ... }` / `mix {}` blocks without
//!   panicking and extracts chained `.send(...).send(...)` calls on both declarations and
//!   standalone statements into `mix { ... }` in order.
//! - `R52-F04`: `WAVETABLE_BRIDGE_PARAMS` and `FM_BRIDGE_PARAMS` accept `"filter_adsr"` (plus
//!   `filter_attack`..`filter_release` on `Fm`) with genuine DSP envelope wiring.
//! - `R52-F05`: `LaneWorkspace` `is_track_ident_token` includes `TokenType::Seq` (and contextual
//!   identifier tokens accepted as bare track names by `Parser`) across `validate_track_name`,
//!   `name_references`, `add_lane`, `rename_lane`, and `delete_lane`, while keeping `"bpm"` and
//!   `"loop"` rejected.

use tonalang::{
    compile, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
    lexer::Lexer,
    parser::Parser,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{
        LaneWorkspaceError, add_lane, delete_lane, explode_into_lane_files, join_lane_files,
        rename_lane,
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const ENV_FRAMES_24000: usize = 24_000;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_PARAM_DELTA: f32 = 2.0e-3;
const HALF_F32: f32 = 0.5;
const EXPECTED_TWO_STMTS: usize = 2;

const BARE_17_TRACK_IDENTS: [&str; 17] = [
    "synth",
    "syn",
    "inst",
    "instrument",
    "fx",
    "eff",
    "effect",
    "filt",
    "filter",
    "smp",
    "sample",
    "plugin",
    "mod",
    "seq",
    "drum",
    "drums",
    "drumkit",
];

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

fn assert_stmt_count(label: &str, src: &str, expected: usize) {
    let tokens = match Lexer::new(src).tokenize() {
        Ok(toks) => toks,
        Err(err) => panic!("`{label}` lex failed: {err}"),
    };
    let mut parser = Parser::new(tokens);
    let prog = parser.parse();
    assert!(
        parser.diagnostics.is_empty(),
        "`{label}` unexpected parser diagnostics: {:?}",
        parser.diagnostics
    );
    assert_eq!(
        prog.body.len(),
        expected,
        "`{label}` expected {expected} statements, got {}: {:?}",
        prog.body.len(),
        prog.body
    );
}

#[test]
fn r52_f01_bare_pattern_newline_unary_plus_minus_disambiguation_and_pcm() {
    let endings: [(&str, &str); 11] = [
        ("Identifier", "b1 * 180hz -> c1"),
        ("MemberAccess", "b1 * 180hz + 40hz -> c1.lpf"),
        ("MethodCall", "a = Saw(gain: -9db).lpf(900hz)"),
        ("FunctionCall", "a = Saw(gain: -9db)"),
        ("NoteLiteral", "n_ref = C4"),
        ("NumberLiteral", "f_ref = 440hz"),
        ("IndexAccess", "sel_p = arr_p[0]"),
        ("ArrayLiteral", "arr_v = [a1, b1]"),
        ("BareTrackBracketPattern", "t [C3:1bar]"),
        ("BareTrackParenPattern", "t (p_cut * 4)"),
        ("BareTrackIdentPattern", "t riff"),
    ];
    let followers: [(&str, &str); 5] = [
        ("paren_pipe", "(a1 + b1) * 0.35 -> d2.drive"),
        ("bracket_fanin", "[a1, b1] -> eb"),
        ("unary_minus_pipe", "-a1 * 0.35 -> d2.drive"),
        ("unary_plus_pipe", "+a1 * 0.35 -> d2.drive"),
        ("unary_bang_expr", "!(flag)"),
    ];
    for (end_lbl, line1) in endings {
        for (fol_lbl, line2) in followers {
            assert_stmt_count(
                &format!("{end_lbl}_then_{fol_lbl}"),
                &format!("{line1}\n{line2}\n"),
                EXPECTED_TWO_STMTS,
            );
        }
    }

    let multiline_calls_src = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\na = 12\nb = 8\nc = 5\n",
        "x = (\n    a + b\n    - c\n)\n",
        "fn f_sum(v) {\n    v\n    + a\n    - c\n}\n",
        "assert_eq(x, 15)\nassert_eq(f_sum(\n    10\n    + 2\n    - 2\n), 17)\n",
    );
    let _g = compile_clean_str(multiline_calls_src);

    for (sub_lbl, pat_line) in [
        ("bracket_pat", "t [C3:1bar]"),
        ("paren_pat", "t (p_cut * 4)"),
    ] {
        let lhs = format!(
            "bpm: 120\nseed: 17\nmastering: #raw\nautomix: off\nw = Lfo(3hz, shape: #sine)\nw2 = Lfo(2hz, shape: #triangle)\np_base = [C3 E3 G3 B3 C4 D4 E4 G4]\np_cut = p_base[0..4]\nt = Saw(gain: -9db).lpf(cutoff: 900hz, res: 0.35)\nd2 = Distortion(drv: 2.5, mix: 0.3)\nmix {{\n    t -3db\n}}\n-w2 * 0.25 -> d2.drive\n(w + w2) * 60hz -> t.cutoff\nt -> d2\n#sec 1bar {{\n    {pat_line}\n    -w * 120hz -> t.lpf\n}}\nsong {{\n    #sec\n}}\n"
        );
        let rhs = format!(
            "bpm: 120\nseed: 17\nmastering: #raw\nautomix: off\nw = Lfo(3hz, shape: #sine)\nw2 = Lfo(2hz, shape: #triangle)\np_base = [C3 E3 G3 B3 C4 D4 E4 G4]\np_cut = p_base[0..4]\nt = Saw(gain: -9db).lpf(cutoff: 900hz, res: 0.35)\nd2 = Distortion(drv: 2.5, mix: 0.3)\nw2 * -0.25 -> d2.drive\n(w + w2) * 60hz -> t.cutoff\nt -> d2\nmix {{\n    t -3db\n}}\n#sec 1bar {{\n    w * -120hz -> t.lpf\n    {pat_line}\n}}\nsong {{\n    #sec\n}}\n"
        );
        let fmt_lhs = format_script(&lhs);
        assert_eq!(format_script(&fmt_lhs), fmt_lhs);
        assert_pcm_equiv(&format!("section_unary_{sub_lbl}"), &lhs, &rhs);
    }
}

#[test]
fn r52_f02_cloned_multistage_fx_chain_1st_2nd_3rd_gen_stage_overrides() {
    let header = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx1 = HighPass(120hz).distortion(drv: 3.5, mix: 0.4).chorus(0.2).reverb(mix: 0.15)\n",
        "fx2 = fx1(drv: 2.0, mix: 0.25)\n",
        "fx3 = fx2 { cutoff: 240hz }\n",
        "fx4 = fx3(distortion.mix: 0.6)\n",
    );
    let fx2_src =
        format!("{header}a -> fx2\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n");
    let fx2_ref = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "hp = HighPass(120hz)\ndist = Distortion(drv: 2.0, mix: 0.4)\nchor = Chorus(0.2)\nrev = Reverb(mix: 0.25)\n",
        "a -> hp -> dist -> chor -> rev -> out\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv("1st_gen_fx2_drv_and_mix", &fx2_src, fx2_ref);

    let fx2_hot_drv_src = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx1 = HighPass(120hz).distortion(drv: 3.5, mix: 0.4).chorus(0.2).reverb(mix: 0.15)\n",
        "fx2 = fx1(drv: 8.5, mix: 0.25)\na -> fx2\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let pcm_drv2 = render_stereo(compile_clean_str(&fx2_src), DETERMINISM_FRAMES_2048);
    let pcm_drv8 = render_stereo(compile_clean_str(fx2_hot_drv_src), DETERMINISM_FRAMES_2048);
    assert!(
        max_stereo_diff(&pcm_drv2, &pcm_drv8) > MIN_PARAM_DELTA,
        "Mid-chain `drv:` override on cloned FX chain failed to drive Distortion stage"
    );

    let fx3_src =
        format!("{header}a -> fx3\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n");
    let fx3_ref = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "hp = HighPass(240hz)\ndist = Distortion(drv: 2.0, mix: 0.4)\nchor = Chorus(0.2)\nrev = Reverb(mix: 0.25)\n",
        "a -> hp -> dist -> chor -> rev -> out\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv("2nd_gen_fx3_brace_cutoff", &fx3_src, fx3_ref);

    let fx4_src =
        format!("{header}a -> fx4\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n");
    let fx4_ref = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "hp = HighPass(240hz)\ndist = Distortion(drv: 2.0, mix: 0.6)\nchor = Chorus(0.2)\nrev = Reverb(mix: 0.25)\n",
        "a -> hp -> dist -> chor -> rev -> out\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv("3rd_gen_fx4_dotted_distortion_mix", &fx4_src, fx4_ref);

    let invalid_src = concat!(
        "bpm: 120\na = Saw()\n",
        "fx1 = HighPass(120hz).distortion(drv: 3.5, mix: 0.4).reverb(mix: 0.15)\n",
        "fx_bad = fx1(bogus_nonexistent_param: 1.0)\na -> fx_bad\na [C3]\n",
    );
    let bad_diags = compile(invalid_src).diagnostics;
    assert!(
        bad_diags
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("Unrecognized parameter")),
        "Expected Unrecognized parameter error for bogus FX clone override, got: {bad_diags:?}"
    );
}

#[test]
fn r52_f03_tona_fmt_fix_singleline_mix_no_panic_and_chained_sends() {
    let raw_singleline_mix = concat!(
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\nb = Sine(gain: -11db)\n",
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\na.send(fx1, -6db)\nmix { b -5db }\n",
        "#m 1bar {\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let canon_singleline_mix = concat!(
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\nb = Sine(gain: -11db)\n",
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\nmix {\n    b -5db\n    a fx1: -6db\n}\n",
        "#m 1bar {\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let fixed_sl = tona_fmt_fix(raw_singleline_mix);
    assert_eq!(format_script(&fixed_sl), fixed_sl);
    assert_eq!(tona_fmt_fix(&fixed_sl), fixed_sl);
    assert_pcm_equiv("fmt_fix_singleline_mix", &fixed_sl, canon_singleline_mix);

    let raw_empty_mix = concat!(
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\na.send(fx1, -6db)\nmix {}\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let fixed_empty = tona_fmt_fix(raw_empty_mix);
    assert_eq!(format_script(&fixed_empty), fixed_empty);
    let _g_empty = compile_clean_str(&fixed_empty);

    let canon_two_sends = concat!(
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\nb = Sine(gain: -11db)\n",
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\nfx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n",
        "mix {\n    a fx1: -6db fx2: -9db\n}\n#m 1bar {\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let raw_chained_decl = concat!(
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db).send(fx1, -6db).send(fx2, -9db)\nb = Sine(gain: -11db)\n",
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\nfx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n",
        "#m 1bar {\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let fixed_decl = tona_fmt_fix(raw_chained_decl);
    assert_eq!(format_script(&fixed_decl), fixed_decl);
    assert_eq!(tona_fmt_fix(&fixed_decl), fixed_decl);
    assert_pcm_equiv("fmt_fix_chained_sends_decl", &fixed_decl, canon_two_sends);

    let raw_chained_stmt = concat!(
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\nb = Sine(gain: -11db)\n",
        "fx1 = Bus().hpf(120hz).reverb(mix: 0.25)\nfx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n",
        "a.send(fx1, -6db).send(fx2, -9db)\n#m 1bar {\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let fixed_stmt = tona_fmt_fix(raw_chained_stmt);
    assert_eq!(format_script(&fixed_stmt), fixed_stmt);
    assert_eq!(tona_fmt_fix(&fixed_stmt), fixed_stmt);
    assert_pcm_equiv("fmt_fix_chained_sends_stmt", &fixed_stmt, canon_two_sends);
}

#[test]
fn r52_f04_wavetable_and_fm_filter_adsr_dict_and_array_wiring() {
    let mk_wt = |mid: &str| {
        format!(
            "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\np = Wavetable(position: 0.35, cutoff: 900hz, {mid}, gain: -8db)\n#s 1bar {{\n    p [C4:2beats _ _]\n}}\nsong {{\n    #s\n}}\n"
        )
    };
    let wt_exp = mk_wt(
        "filter_env: 0.6, filter_attack: 40ms, filter_decay: 160ms, filter_sustain: 0.25, filter_release: 110ms",
    );
    for (lbl, form) in [
        (
            "Wavetable_filter_adsr_dict",
            "filter_env: 0.6, filter_adsr: Adsr(40ms, 160ms, 0.25, 110ms)",
        ),
        (
            "Wavetable_filter_adsr_arr",
            "filter_env: 0.6, filter_adsr: [40ms, 160ms, 0.25, 110ms]",
        ),
    ] {
        assert_pcm_equiv(lbl, &mk_wt(form), &wt_exp);
    }

    let mk_fm = |mid: &str| {
        format!(
            "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\np = Fm(algo: 2, index: 2.2, cutoff: 900hz, {mid}, gain: -8db)\n#s 1bar {{\n    p [C4:2beats _ _]\n}}\nsong {{\n    #s\n}}\n"
        )
    };
    let fm_exp = mk_fm(
        "filter_env: 0.6, filter_attack: 40ms, filter_decay: 160ms, filter_sustain: 0.25, filter_release: 110ms",
    );
    for (lbl, form) in [
        (
            "Fm_filter_adsr_dict",
            "filter_env: 0.6, filter_adsr: Adsr(40ms, 160ms, 0.25, 110ms)",
        ),
        (
            "Fm_filter_adsr_arr",
            "filter_env: 0.6, filter_adsr: [40ms, 160ms, 0.25, 110ms]",
        ),
        (
            "Fm_filter_env_dict",
            "filter_env_amount: 0.6, filter_env: Adsr(40ms, 160ms, 0.25, 110ms)",
        ),
        (
            "Fm_filter_env_arr",
            "filter_env_amount: 0.6, filter_env: [40ms, 160ms, 0.25, 110ms]",
        ),
    ] {
        assert_pcm_equiv(lbl, &mk_fm(form), &fm_exp);
    }

    let fm_short = render_stereo(
        compile_clean_str(&mk_fm("filter_adsr: Adsr(2ms, 20ms, 0.0, 20ms)")),
        ENV_FRAMES_24000,
    );
    let fm_long = render_stereo(
        compile_clean_str(&mk_fm("filter_adsr: Adsr(2ms, 500ms, 1.0, 400ms)")),
        ENV_FRAMES_24000,
    );
    assert!(
        max_stereo_diff(&fm_short, &fm_long) > MIN_PARAM_DELTA,
        "Expected `Fm(..., filter_adsr: ...)` to audibly shape FM modulator operator envelopes"
    );
}

#[test]
fn r52_f05_lane_workspace_seq_and_contextual_ident_track_mutations() {
    let mut bare_decls =
        String::from("bpm: 120\nmastering: #raw\nautomix: off\nfx_bus = Reverb(mix: 0.15)\n");
    let mut bare_pats = String::new();
    for kw in BARE_17_TRACK_IDENTS {
        bare_decls.push_str(kw);
        bare_decls.push_str(" = Saw(cutoff: 900hz, gain: -18db)\n");
        bare_pats.push_str("    ");
        bare_pats.push_str(kw);
        bare_pats.push_str(" [G3:1bar]\n");
    }
    let bare_script = tona_fmt(&format!(
        "{bare_decls}seq -> fx_bus\neff.duck(seq, synth, amount: 0.5)\nmix {{\n    seq -6db\n}}\n#m 1bar {{\n{bare_pats}}}\nsong {{\n    #m\n}}\n"
    ));
    let ws_bare = match explode_into_lane_files(&bare_script) {
        Ok(ws) => ws,
        Err(err) => panic!("`explode_into_lane_files` failed: {err}"),
    };
    let got: Vec<&str> = ws_bare.lanes.iter().map(|l| l.track.as_str()).collect();
    assert_eq!(got, BARE_17_TRACK_IDENTS);
    assert_eq!(join_lane_files(&ws_bare), bare_script);

    let ws_after_seq = match rename_lane(&ws_bare, "seq", "seq_renamed")
        .and_then(|w| {
            let joined_ren = join_lane_files(&w);
            assert!(joined_ren.contains("seq_renamed -> fx_bus"));
            assert!(joined_ren.contains("eff.duck(seq_renamed, synth, amount: 0.5)"));
            let _g = compile_clean_str(&joined_ren);
            rename_lane(&w, "seq_renamed", "seq")
        })
        .and_then(|w| delete_lane(&w, "seq"))
        .and_then(|w| add_lane(&w, "seq", "Saw(cutoff: 900hz, gain: -18db)"))
        .and_then(|w| add_lane(&w, "as", "Sine(gain: -18db)"))
        .and_then(|w| rename_lane(&w, "as", "sample_pack"))
        .and_then(|w| delete_lane(&w, "sample_pack"))
    {
        Ok(ws) => ws,
        Err(err) => panic!("`seq`/`as`/`sample_pack` lane mutations failed: {err}"),
    };
    let joined_final = join_lane_files(&ws_after_seq);
    assert_eq!(format_script(&joined_final), joined_final);
    let _g_final = compile_clean_str(&joined_final);

    for reserved in ["bpm", "loop"] {
        assert!(
            matches!(
                add_lane(&ws_after_seq, reserved, "Saw()"),
                Err(LaneWorkspaceError::InvalidTrackName(_))
            ),
            "Reserved keyword `{reserved}` must remain rejected by `validate_track_name`"
        );
    }
}
