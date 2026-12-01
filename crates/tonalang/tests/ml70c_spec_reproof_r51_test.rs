//! `ML.70c` Round-51 Gate R regression suite covering `R51-F01` .. `R51-F06`:
//! - `R51-F01`: `Parser::parse_additive` and `Parser::looks_like_postfix_slice_range` enforce
//!   same-line / true-delimiter disambiguation so next-line unary `-expr` / `+expr` and `[0..4]`
//!   never attach onto the previous line's expression.
//! - `R51-F02`: Multi-stage non-generator FX chains (`HighPass(...).distortion(...).chorus(...).reverb(...)`)
//!   preserve all upstream stages across `fx2 = fx_chain(...)` / `fx2 = fx_chain { ... }` clones
//!   and `mix { a 0db fx_chain: -6db }` post-fader sends; `tona_fmt_fix` rewrites `.send(...)`
//!   into `mix { ... }` (with deduplicated `RemovedSpelling` diagnostic); and `.duck(a, ...)`
//!   scopes `find_chain_tail` to `a`'s own inline stages rather than walking through `fx_chain`.
//! - `R51-F03`: `Adsr(...)` (`MODULE_ENVELOPE`) modulators mirror note gate triggers from their
//!   modulated target tracks, and synth/sampler constructors accept `env: Adsr(...)`,
//!   `adsr: Adsr(...)`, `filter_env: Adsr(...)`, and `filter_adsr: Adsr(...)` dictionaries.
//! - `R51-F04`: `LaneWorkspace::delete_lane` uses token-bounded call argument splicing so deleting
//!   `"syn"` or `"a"` never corrupts `"synth"` or `"amount: 0.6"`.
//! - `R51-F05`: Legacy declaration prefixes (`let`, `const`, `synth`, `syn`, `inst`, `instrument`,
//!   `fx`, `eff`, `effect`, `filt`, `filter`, `smp`, `sample`, `plugin`, `mod`, `seq`, `drum`,
//!   `drums`, `drumkit`) have full parity across `tona_fmt`, `tona_fmt_fix`, and `strict_diagnostics`
//!   without stripping bare keyword track names.
//! - `R51-F06`: `LaneWorkspace` records and replays Group-5 routing statement slots (`stmt_slots`)
//!   so interleaved `main.tona` cables and lane-owned routing statements round-trip byte-for-byte.

use tonalang::{
    compile, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
    lexer::Lexer,
    parser::Parser,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{
        add_lane, delete_lane, explode_into_lane_files, join_lane_files, rename_lane, reorder_lanes,
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const MOD_RENDER_FRAMES_12000: usize = 12_000;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_ENV_SWEEP_PCM_DELTA: f32 = 1.0e-2;
const HALF_F32: f32 = 0.5;
const EXPECTED_TWO_STMTS: usize = 2;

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
fn r51_f01_cross_newline_unary_plus_minus_and_slice_range_disambiguation() {
    let endings: [(&str, &str); 8] = [
        ("Identifier", "b1 * 180hz -> c1"),
        ("MemberAccess", "b1 * 180hz + 40hz -> c1.lpf"),
        ("MethodCall", "a = Saw(gain: -9db).lpf(900hz)"),
        ("FunctionCall", "a = Saw(gain: -9db)"),
        ("NoteLiteral", "n_ref = C4"),
        ("NumberLiteral", "f_ref = 440hz"),
        ("IndexAccess", "sel_p = arr_p[0]"),
        ("ArrayLiteral", "arr_v = [a1, b1]"),
    ];
    let followers: [(&str, &str); 4] = [
        ("paren_pipe", "(a1 + b1) * 0.35 -> d2.drive"),
        ("bracket_fanin", "[a1, b1] -> eb"),
        ("unary_minus_pipe", "-a1 * 0.35 -> d2.drive"),
        ("unary_plus_pipe", "+a1 * 0.35 -> d2.drive"),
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

    // Glued same-line `arr[0..2]` remains a postfix slice, while next-line `[0..2]` does not attach.
    assert_stmt_count(
        "same_line_slice",
        "x = arr[0..2]\ny = 1\n",
        EXPECTED_TWO_STMTS,
    );
    let nl_slice_toks = match Lexer::new("a = Saw(gain: -9db)\n[0..2]\n").tokenize() {
        Ok(toks) => toks,
        Err(err) => panic!("lex failed: {err}"),
    };
    assert_eq!(
        Parser::new(nl_slice_toks).parse().body.len(),
        EXPECTED_TWO_STMTS,
        "Next-line `[0..2]` must not attach as postfix `.slice_range` onto previous line"
    );

    // Explicit parenthesized multiline binary `+`/`-` and trailing-operator `+`/`-` still work.
    assert_stmt_count(
        "paren_multiline_add",
        "x = (a +\n    b)\ny = (c\n    - d)\n",
        EXPECTED_TWO_STMTS,
    );
    assert_stmt_count(
        "trailing_op_multiline_add",
        "x = a +\n    b\ny = 1\n",
        EXPECTED_TWO_STMTS,
    );

    let unary_order_a = concat!(
        "bpm: 120\nseed: 13\nmastering: #raw\nautomix: off\na1 = Lfo(2hz, shape: #sine)\nb1 = Lfo(4hz, shape: #triangle)\n",
        "c1 = Saw(gain: -10db).lpf(cutoff: 900hz, res: 0.3)\nd2 = Distortion(drv: 3.0, mix: 0.35)\n",
        "b1 * 180hz + 40hz -> c1.lpf\n-a1 * 0.35 -> d2.drive\nc1 -> d2 -> out\n",
        "#m 1bar {\n    c1 [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let unary_order_b = concat!(
        "bpm: 120\nseed: 13\nmastering: #raw\nautomix: off\na1 = Lfo(2hz, shape: #sine)\nb1 = Lfo(4hz, shape: #triangle)\n",
        "c1 = Saw(gain: -10db).lpf(cutoff: 900hz, res: 0.3)\nd2 = Distortion(drv: 3.0, mix: 0.35)\n",
        "a1 * -0.35 -> d2.drive\nb1 * 180hz + 40hz -> c1.lpf\nc1 -> d2 -> out\n",
        "#m 1bar {\n    c1 [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv(
        "member_dest_newline_unary_minus_pipe",
        unary_order_a,
        unary_order_b,
    );
}

#[test]
fn r51_f02a_b_cloned_multistage_fx_chain_and_mix_send_entry_resolution() {
    let clone_call_src = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_chain = HighPass(120hz).distortion(drv: 3.5, mix: 0.4).chorus(0.2).reverb(mix: 0.15)\n",
        "fx2 = fx_chain(mix: 0.25)\na -> fx2\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let clone_brace_src = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_chain = HighPass(120hz).distortion(drv: 3.5, mix: 0.4).chorus(0.2).reverb(mix: 0.15)\n",
        "fx2 = fx_chain { mix: 0.25 }\na -> fx2\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let clone_ref = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "hp = HighPass(120hz)\ndist = Distortion(drv: 3.5, mix: 0.4)\nchor = Chorus(0.2)\nrev = Reverb(mix: 0.25)\n",
        "a -> hp -> dist -> chor -> rev -> out\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv("cloned_4stage_fx_chain_call", clone_call_src, clone_ref);
    assert_pcm_equiv("cloned_4stage_fx_chain_brace", clone_brace_src, clone_ref);

    let mix_send_src = concat!(
        "bpm: 120\nseed: 15\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_chain = HighPass(120hz).distortion(drv: 4.0, mix: 1.0).chorus(0.3).reverb(mix: 1.0)\n",
        "mix {\n    a 0db fx_chain: -6db\n}\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let mix_send_bus_ref = concat!(
        "bpm: 120\nseed: 15\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_chain = Bus().hpf(120hz).distortion(drv: 4.0, mix: 1.0).chorus(0.3).reverb(mix: 1.0)\n",
        "mix {\n    a 0db fx_chain: -6db\n}\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv(
        "mix_send_to_4stage_fx_chain",
        mix_send_src,
        mix_send_bus_ref,
    );
}

#[test]
fn r51_f02c_d_tona_fmt_fix_send_rewrite_dedup_diag_and_duck_tail_scoping() {
    let legacy_send_raw = concat!(
        "bpm: 120\nseed: 15\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_chain = HighPass(120hz).distortion(drv: 4.0, mix: 1.0).chorus(0.3).reverb(mix: 1.0)\n",
        "a.send(fx_chain, -6db)\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let raw_diags: Vec<_> = compile(legacy_send_raw)
        .diagnostics
        .into_iter()
        .filter(|d| d.code == Some(DiagnosticCode::RemovedSpelling))
        .collect();
    assert_eq!(
        raw_diags.len(),
        1,
        "Expected exactly 1 deduplicated RemovedSpelling diagnostic on `.send(...)`, got: {raw_diags:?}"
    );

    let mix_send_bus_ref = concat!(
        "bpm: 120\nseed: 15\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_chain = Bus().hpf(120hz).distortion(drv: 4.0, mix: 1.0).chorus(0.3).reverb(mix: 1.0)\n",
        "mix {\n    a 0db fx_chain: -6db\n}\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let fixed_send = tona_fmt_fix(legacy_send_raw);
    assert_eq!(format_script(&fixed_send), fixed_send);
    assert_eq!(tona_fmt_fix(&fixed_send), fixed_send);
    assert_pcm_equiv(
        "tona_fmt_fix_send_to_4stage_fx_chain",
        &fixed_send,
        mix_send_bus_ref,
    );

    let duck_before_pipe = concat!(
        "bpm: 120\nseed: 21\nmastering: #raw\nautomix: off\n",
        "kick = Drum(#kick, gain: -6db)\na = Saw(gain: -10db).lpf(900hz).chorus(0.2)\nb = Sine(gain: -10db)\n",
        "fx_chain = HighPass(120hz).distortion(drv: 3.5, mix: 0.4).chorus(0.2).reverb(mix: 0.15)\n",
        "kick.duck(a, amount: 0.7)\n[a, b] -> fx_chain\n",
        "#m 1bar {\n    kick [X _ _ _  X _ _ _]\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let duck_after_pipe = concat!(
        "bpm: 120\nseed: 21\nmastering: #raw\nautomix: off\n",
        "kick = Drum(#kick, gain: -6db)\na = Saw(gain: -10db)\na\n    .lpf(900hz)\n    .chorus(0.2)\nb = Sine(gain: -10db)\n",
        "fx_chain = HighPass(120hz).distortion(drv: 3.5, mix: 0.4).chorus(0.2).reverb(mix: 0.15)\n",
        "[a, b] -> fx_chain\nkick.duck(a, amount: 0.7)\n",
        "#m 1bar {\n    kick [X _ _ _  X _ _ _]\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    assert_pcm_equiv(
        "duck_before_vs_after_multihop_fx_chain",
        duck_after_pipe,
        duck_before_pipe,
    );
}

#[test]
fn r51_f03_envelope_modulator_gate_mirroring_and_constructor_adsr_env_dicts() {
    let adsr_pos_mod_src = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "env1 = Adsr(attack: 5ms, decay: 120ms, sustain: 0.8, release: 80ms)\n",
        "t = Saw(gain: -8db).lpf(cutoff: 600hz, res: 0.4)\n",
        "env1 * 1800hz -> t.lpf\n#s 1bar {\n    t [C3:1beat _ E3:1beat _]\n}\nsong {\n    #s\n}\n",
    );
    let adsr_neg_mod_src = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "env1 = Adsr(attack: 5ms, decay: 120ms, sustain: 0.8, release: 80ms)\n",
        "t = Saw(gain: -8db).lpf(cutoff: 600hz, res: 0.4)\n",
        "env1 * -450hz -> t.lpf\n#s 1bar {\n    t [C3:1beat _ E3:1beat _]\n}\nsong {\n    #s\n}\n",
    );
    let pos_pcm = render_stereo(compile_clean_str(adsr_pos_mod_src), MOD_RENDER_FRAMES_12000);
    let neg_pcm = render_stereo(compile_clean_str(adsr_neg_mod_src), MOD_RENDER_FRAMES_12000);
    let sweep_delta = max_stereo_diff(&pos_pcm, &neg_pcm);
    assert!(
        sweep_delta > MIN_ENV_SWEEP_PCM_DELTA,
        "Expected Envelope modulator gate triggers to sweep cutoff audibly, got max_diff={sweep_delta:.6e}"
    );

    let ctor_env_dict = concat!(
        "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\n",
        "pad = PolySynth(#pad, env: Adsr(attack: 350ms, decay: 140ms, sustain: 0.25, release: 120ms), gain: -8db)\n",
        "#s 1bar {\n    pad [C4:2beats _ _]\n}\nsong {\n    #s\n}\n",
    );
    let ctor_adsr_dict = concat!(
        "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\n",
        "pad = PolySynth(#pad, adsr: Adsr(attack: 350ms, decay: 140ms, sustain: 0.25, release: 120ms), gain: -8db)\n",
        "#s 1bar {\n    pad [C4:2beats _ _]\n}\nsong {\n    #s\n}\n",
    );
    let ctor_env_explicit = concat!(
        "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\n",
        "pad = PolySynth(#pad, attack: 350ms, decay: 140ms, sustain: 0.25, release: 120ms, gain: -8db)\n",
        "#s 1bar {\n    pad [C4:2beats _ _]\n}\nsong {\n    #s\n}\n",
    );
    assert_pcm_equiv(
        "polysynth_env_adsr_dict_vs_explicit",
        ctor_env_dict,
        ctor_env_explicit,
    );
    assert_pcm_equiv(
        "polysynth_adsr_adsr_dict_vs_explicit",
        ctor_adsr_dict,
        ctor_env_explicit,
    );
}

#[test]
fn r51_f04_lane_workspace_delete_lane_token_bounded_call_stripping() {
    let orig = tona_fmt(concat!(
        "bpm: 122\nseed: 51\nmastering: #raw\nautomix: off\n\n",
        "inst = Pluck(cutoff: 1300hz, gain: -12db)\n",
        "synth = PolySynth(#pad, cutoff: 1200hz, gain: -12db)\n",
        "syn = Bass(cutoff: 360hz, res: 0.3, gain: -11db)\n",
        "a = Saw(cutoff: 1000hz, gain: -11db)\n",
        "fx = Sine(gain: -12db)\n\n",
        "fx.duck(inst, synth, syn, a, amount: 0.6)\n\n",
        "#intro 1bar {\n    inst [E4:1bar]\n    synth [C4:1bar]\n    syn [C2:1bar]\n    a [C3:1bar]\n    fx [G3:1bar]\n}\n\n",
        "song {\n    #intro\n}\n",
    ));
    let ws0 = match explode_into_lane_files(&orig) {
        Ok(ws) => ws,
        Err(err) => panic!("explode failed: {err}"),
    };
    let after_syn = match delete_lane(&ws0, "syn") {
        Ok(ws) => ws,
        Err(err) => panic!("delete_lane(syn) failed: {err}"),
    };
    let after_a = match delete_lane(&after_syn, "a") {
        Ok(ws) => ws,
        Err(err) => panic!("delete_lane(a) failed: {err}"),
    };
    let joined = join_lane_files(&after_a);
    assert!(
        joined.contains("fx.duck(inst, synth, amount: 0.6)"),
        "Expected token-bounded duck target removal preserving `synth` and `amount: 0.6`, got:\n{joined}"
    );
    let _g = compile_clean_str(&joined);
}

#[test]
fn r51_f05_legacy_declaration_prefix_parity_across_fmt_fix_and_strict_diags() {
    let legacy_and_bare = concat!(
        "bpm: 120\nmastering: #raw\nautomix: off\nlet x = 2hz\nconst c = 140hz\n",
        "synth s = PolySynth(#pad, cutoff: 900hz, gain: -11db)\ninst i_plk = Pluck(cutoff: 1200hz, gain: -11db)\n",
        "mod m_lfo = Lfo(x)\nfx f_rev = Reverb(mix: 0.15)\neff e_cho = Chorus(0.2)\neffect ef_ph = Phaser(mix: 0.15)\n",
        "filt fl_lp = LowPass(cutoff: 1100hz)\nfilter flt_hp = HighPass(cutoff: 120hz)\nsyn sy_b = Saw(cutoff: 800hz, gain: -11db)\n",
        "plugin pl_p = Sine(gain: -11db)\nsynth = PolySynth(#pad, cutoff: 1000hz, gain: -11db)\ninst = Pluck(cutoff: 1300hz, gain: -11db)\n",
        "#m 1bar {\n    s [C4:1bar]\n    i_plk [E4:1bar]\n    sy_b [G3:1bar]\n    pl_p [C5:1bar]\n    synth [G4:1bar]\n    inst [B4:1bar]\n}\n",
        "song {\n    #m\n}\nm_lfo * c -> synth.cutoff\nsy_b -> flt_hp -> fl_lp -> e_cho -> ef_ph -> f_rev\n",
    );
    let fmt_only = tona_fmt(legacy_and_bare);
    assert_eq!(tona_fmt(&fmt_only), fmt_only);
    let Some(song_pos) = fmt_only.find("song {") else {
        panic!("Expected `song {{` in formatted output:\n{fmt_only}");
    };
    for needle in [
        "let x",
        "const c",
        "synth s",
        "inst i_plk",
        "mod m_lfo",
        "fx f_rev",
        "eff e_cho",
        "effect ef_ph",
        "filt fl_lp",
        "filter flt_hp",
        "syn sy_b",
        "plugin pl_p",
        "synth ",
        "inst ",
    ] {
        let Some(pos) = fmt_only.find(needle) else {
            panic!("Missing `{needle}` in formatted output:\n{fmt_only}");
        };
        assert!(
            pos < song_pos,
            "`tona_fmt` ejected `{needle}` below `song {{}}`:\n{fmt_only}"
        );
    }

    let raw_removed = compile(legacy_and_bare)
        .diagnostics
        .into_iter()
        .filter(|d| d.code == Some(DiagnosticCode::RemovedSpelling))
        .count();
    assert!(
        raw_removed >= 12,
        "Expected RemovedSpelling diagnostics for all 12 legacy declaration prefixes, got {raw_removed}"
    );

    let fixed = tona_fmt_fix(legacy_and_bare);
    assert_eq!(format_script(&fixed), fixed);
    assert_eq!(tona_fmt_fix(&fixed), fixed);
    for unrewritten in [
        "eff e_cho",
        "filt fl_lp",
        "syn sy_b",
        "mod m_lfo",
        "fx f_rev",
    ] {
        assert!(
            !fixed.contains(unrewritten),
            "`tona_fmt_fix` failed to rewrite `{unrewritten}`:\n{fixed}"
        );
    }
    let _g = compile_clean_str(&fixed);
}

#[test]
fn r51_f06_lane_workspace_join_replays_interleaved_group5_routing_slots() {
    let orig = tona_fmt(concat!(
        "bpm: 122\nseed: 51\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\n",
        "w_mod = Lfo(2hz, shape: #sine)\n\n",
        "bus_a = Bus().reverb(mix: 0.12)\n",
        "synth = PolySynth(#pad, cutoff: 1200hz, gain: -12db)\n",
        "inst = Pluck(cutoff: 1300hz, gain: -12db)\n",
        "plugin = Pluck(cutoff: 1300hz, gain: -12db).lpf(900hz, res: 0.3)\n",
        "fx = Sine(gain: -12db)\n",
        "eff = Lead(cutoff: 1100hz, gain: -12db)\n",
        "fx_mid = Reverb(mix: 0.15)\n",
        "syn = Bass(cutoff: 360hz, res: 0.3, gain: -11db)\n",
        "a = Saw(cutoff: 1000hz, gain: -11db)\n",
        "vis = VideoOut(#neon_tunnel, theme: #cyberpunk, bloom: 0.5)\n",
        "fx_end = Delay(time: 1/8, mix: 0.2)\n\n",
        "eff -> fx_mid\na -> fx_end\nw_mod * 140hz -> plugin.lpf\nfx.duck(inst, synth, syn, a, amount: 0.6)\n\n",
        "mix {\n    synth -7db bus_a: -10db\n    inst -7db\n    plugin -6db\n    fx -7db\n    eff -6db\n    syn -5db\n    a -6db\n    bus_a -4db\n}\n\n",
        "#intro 2bars {\n    synth [C4:2bars]\n    inst [E4:2bars]\n    plugin [G4:2bars]\n    fx [G3:2bars]\n    eff [C4:2bars]\n    syn [C2:2bars]\n    a [C3:2bars]\n    vis.scene = #neon_tunnel\n}\n\n",
        "song {\n    #intro\n}\n",
    ));
    assert_eq!(format_script(&orig), orig);
    let ws0 = match explode_into_lane_files(&orig) {
        Ok(ws) => ws,
        Err(err) => panic!("explode failed: {err}"),
    };
    let rejoined = join_lane_files(&ws0);
    assert_eq!(
        rejoined, orig,
        "`join_lane_files(&ws0)` != `orig` byte-for-byte"
    );

    let mutated = rename_lane(&ws0, "synth", "lead_s")
        .and_then(|w| rename_lane(&w, "lead_s", "synth"))
        .and_then(|w| add_lane(&w, "lead_new", "Saw(cutoff: 900hz, gain: -12db)"))
        .and_then(|w| {
            let rev: Vec<String> = w.lanes.iter().rev().map(|l| l.track.clone()).collect();
            reorder_lanes(&w, &rev)
        })
        .and_then(|w| delete_lane(&w, "syn"))
        .and_then(|w| delete_lane(&w, "a"))
        .and_then(|w| delete_lane(&w, "lead_new"));
    let ws_done = match mutated {
        Ok(ws) => ws,
        Err(err) => panic!("mutation chain failed: {err}"),
    };
    let joined_done = join_lane_files(&ws_done);
    assert_eq!(format_script(&joined_done), joined_done);
    let _g = compile_clean_str(&joined_done);
}
