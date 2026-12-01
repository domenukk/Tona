//! `ML.70c` Round-55 Gate R regression suite covering `R55-F03`..`R55-F06`:
//! - `R55-F03`: `BandPass`/`Notch` constructor & anonymous-pipe SVF parity with `.bpf(...)` /
//!   `.notch(...)` while preserving `type: #ladder`, `HighPass(..., drv:)` `#hp24` `LadderFilter`
//!   promotion (constructors, anonymous pipes, LFO modulation, and clones), 3rd-generation
//!   `LowPass` clone `drv:`/`drive:`/`res:`/`q:` normalization, and OOB `drv:`/`drive:` diagnostics.
//! - `R55-F04`: `apply_mix_row`, `find_chain_tail`, and `resolve_audio_chain_exit` keep track-owned
//!   insert FX chains scoped to the track when piping into a user-declared bus (`a -> sat_bus`),
//!   splicing `a_strip` and post-fader sends between `a`'s insert tail and `sat_bus`.
//! - `R55-F05`: Dotted stage `lpf#1.drv:` / `hpf#1.drv:` promotion to `LadderFilter`, 3rd-gen
//!   track/FX/preset dotted `#k` and alias (`distortion.drv:`) overrides, and the 20-case OOB
//!   range/unit/tag diagnostic matrix across FX clones, track clones, and nested presets.
//! - `R55-F06`: `SPEC.md` §8.2 / §9 `.gain(...)` and `.width(...)` / `.wid(...)` utility
//!   device-chain stage insertion (`Amplifier` and `StereoImager`).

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
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_MOD_PCM_DELTA: f32 = 2.0e-3;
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
fn r55_f03a_bandpass_and_notch_ctor_and_anon_pipe_svf_and_ladder_parity() {
    let hdr = "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n";
    let tail = "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n";
    let ref_bp = "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db).bpf(1.2khz, res: 0.55)\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n";
    let ref_notch = "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db).notch(1.2khz, res: 0.55)\n#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n";
    let ref_bp_lad =
        format!("{hdr}fx_r = LadderFilter(cutoff: 1.2khz, filter_type: 2)\na -> fx_r\n{tail}");
    let ref_notch_lad =
        format!("{hdr}fx_r = LadderFilter(cutoff: 1.2khz, filter_type: 3)\na -> fx_r\n{tail}");

    for (lbl, body, rhs) in [
        (
            "bp_ctor_decl_svf",
            "fx = BandPass(1.2khz, res: 0.55)\na -> fx",
            ref_bp,
        ),
        (
            "bp_ctor_brace_svf",
            "fx = BandPass { cutoff: 1.2khz, res: 0.55 }\na -> fx",
            ref_bp,
        ),
        (
            "bp_anon_pipe_svf",
            "a -> BandPass(1.2khz, res: 0.55)",
            ref_bp,
        ),
        (
            "notch_ctor_decl_svf",
            "fx = Notch(1.2khz, res: 0.55)\na -> fx",
            ref_notch,
        ),
        (
            "notch_ctor_brace_svf",
            "fx = Notch { cutoff: 1.2khz, res: 0.55 }\na -> fx",
            ref_notch,
        ),
        (
            "notch_anon_pipe_svf",
            "a -> Notch(1.2khz, res: 0.55)",
            ref_notch,
        ),
        (
            "bp_ctor_ladder24",
            "fx = BandPass(1.2khz, type: #ladder)\na -> fx",
            ref_bp_lad.as_str(),
        ),
        (
            "notch_ctor_ladder24",
            "fx = Notch(1.2khz, type: #ladder)\na -> fx",
            ref_notch_lad.as_str(),
        ),
    ] {
        assert_pcm_equiv(lbl, &format!("{hdr}{body}\n{tail}"), rhs);
    }
}

#[test]
fn r55_f03b_highpass_drv_promotes_to_hp24_ladder_and_multigen_lowpass_clones() {
    let hdr = "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n";
    let tail = "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n";
    let ref_hp_drv4 = format!(
        "{hdr}fx_r = LadderFilter(cutoff: 800hz, drive: 4, filter_type: 1)\na -> fx_r\n{tail}"
    );
    let ref_hp_drv0 = format!(
        "{hdr}fx_r = LadderFilter(cutoff: 800hz, drive: 0, filter_type: 1)\na -> fx_r\n{tail}"
    );
    let pcm_hp_drv0 = render_stereo(compile_clean_str(&ref_hp_drv0), DETERMINISM_FRAMES_2048);

    for (lbl, body) in [
        ("hp_ctor_decl_drv4", "fx = HighPass(800hz, drv: 4)\na -> fx"),
        (
            "hp_ctor_brace_drv4",
            "fx = HighPass { cutoff: 800hz, drv: 4 }\na -> fx",
        ),
        ("hp_anon_pipe_drv4", "a -> HighPass(800hz, drv: 4)"),
        (
            "hp_call_clone_drv4",
            "fx1 = HighPass(800hz)\nfx2 = fx1(drv: 4)\na -> fx2",
        ),
        (
            "hp_brace_clone_drv4",
            "fx1 = HighPass(800hz)\nfx2 = fx1 { drv: 4 }\na -> fx2",
        ),
    ] {
        let lhs = format!("{hdr}{body}\n{tail}");
        assert_pcm_equiv(lbl, &lhs, &ref_hp_drv4);
        let pcm_drv4 = render_stereo(compile_clean_str(&lhs), DETERMINISM_FRAMES_2048);
        assert!(
            max_stereo_diff(&pcm_drv4, &pcm_hp_drv0) > MIN_MOD_PCM_DELTA,
            "`{lbl}` HighPass `drv: 4` must audibly differ from `drive: 0`"
        );
    }

    let hp_lfo_lhs = format!(
        "{hdr}lfo = Lfo(3hz, shape: #sine)\nfx = HighPass(800hz, drv: 3 + lfo * 2)\na -> fx\n{tail}"
    );
    let hp_lfo_ref = format!(
        "{hdr}lfo = Lfo(3hz, shape: #sine)\nfx = LadderFilter(cutoff: 800hz, drive: 3 + lfo * 2, filter_type: 1)\na -> fx\n{tail}"
    );
    assert_pcm_equiv("hp_ctor_lfo_drv_mod", &hp_lfo_lhs, &hp_lfo_ref);

    let ref_g3_single =
        format!("{hdr}fx_r = LadderFilter(cutoff: 1.8khz, res: 0.25, drive: 6)\na -> fx_r\n{tail}");
    assert_pcm_equiv(
        "3rd_gen_single_lp_clone_drv_drive_res_q",
        &format!(
            "{hdr}fx1 = LowPass(1.8khz, 0.65)\nfx2 = fx1(drv: 4)\nfx3 = fx2 {{ drive: 6, res: 0.45 }}\nfx4 = fx3(q: 0.25)\na -> fx4\n{tail}"
        ),
        &ref_g3_single,
    );
    assert_pcm_equiv(
        "3rd_gen_single_lp_brace_clone_drv_drive_res_q",
        &format!(
            "{hdr}fx1 = LowPass(1.8khz, 0.65)\nfx2 = fx1 {{ drv: 4 }}\nfx3 = fx2(drive: 6, res: 0.45)\nfx4 = fx3 {{ q: 0.25 }}\na -> fx4\n{tail}"
        ),
        &ref_g3_single,
    );
    assert_pcm_equiv(
        "3rd_gen_multi_lp_chorus_clone_drv_drive_q",
        &format!(
            "{hdr}fx1 = LowPass(1.8khz, 0.6).chorus(0.2)\nfx2 = fx1(drv: 4)\nfx3 = fx2 {{ drive: 6, cutoff: 1.5khz, mix: 0.25 }}\nfx4 = fx3(q: 0.35)\na -> fx4\n{tail}"
        ),
        &format!(
            "{hdr}fx_r = LadderFilter(cutoff: 1.5khz, res: 0.35, drive: 6).chorus(0.2, mix: 0.25)\na -> fx_r\n{tail}"
        ),
    );
}

#[test]
fn r55_f03c_anon_pipe_and_highpass_and_gen3_clone_oob_drv_diagnostics() {
    for (lbl, bad) in [
        ("lp_ctor_oob_drv", "fx = LowPass(1.8khz, drv: 999)"),
        ("lp_anon_pipe_oob_drv", "a -> LowPass(1.8khz, drv: -2)"),
        ("hp_ctor_oob_drv", "fx = HighPass(800hz, drv: 999)"),
        ("hp_anon_pipe_oob_drv", "a -> HighPass(800hz, drv: 999)"),
        (
            "single_lp_clone_oob_drv",
            "fx1 = LowPass(1.8khz)\nfx2 = fx1 { drv: 999 }",
        ),
        (
            "single_hp_clone_oob_drv",
            "fx1 = HighPass(800hz)\nfx2 = fx1(drv: 999)",
        ),
        (
            "gen3_lp_clone_oob_drive",
            "fx1 = LowPass(1.8khz)\nfx2 = fx1(drv: 4)\nfx3 = fx2(drive: 999)",
        ),
    ] {
        let diags = compile(&format!("bpm: 120\na = Saw()\n{bad}\na [C3]\n")).diagnostics;
        assert!(
            diags.iter().any(|d| d.severity == SEVERITY_ERROR),
            "`{lbl}` (`{bad}`) failed to emit SEVERITY_ERROR; got: {diags:?}"
        );
    }
}

#[test]
fn r55_f04_insert_chain_pipe_to_user_bus_splices_mix_strip_and_sends_pre_bus() {
    let bus_hdr = "bpm: 120\nseed: 21\nmastering: #raw\nautomix: off\nfx1 = Bus().reverb(mix: 0.25)\nsat_bus = Distortion(drive: 7, mix: 1.0)\n";
    let bus_ref = format!(
        "{bus_hdr}a_ref = Saw(gain: -9db).lpf(900hz).chorus(0.2)\ng_stage = Amplifier(gain: -12db)\na_ref -> g_stage -> sat_bus\nmix {{\n    g_stage 0db fx1: -6db\n}}\n#m 1bar {{\n    a_ref [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
    );

    for (lbl, a_setup) in [
        (
            "inline_chain_pipe_to_sat_bus_with_mix_fader",
            "a = Saw(gain: -9db).lpf(900hz).chorus(0.2)\na -> sat_bus\n",
        ),
        (
            "standalone_multiline_pipe_to_sat_bus_with_mix_fader",
            "a = Saw(gain: -9db)\na\n    .lpf(900hz)\n    .chorus(0.2)\na -> sat_bus\n",
        ),
        (
            "standalone_multistmt_pipe_to_sat_bus_with_mix_fader",
            "a = Saw(gain: -9db)\na\n    .lpf(900hz)\na\n    .chorus(0.2)\na -> sat_bus\n",
        ),
    ] {
        let lhs = format!(
            "{bus_hdr}{a_setup}mix {{\n    a -12db fx1: -6db\n}}\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
        );
        assert_pcm_equiv(lbl, &lhs, &bus_ref);
    }

    assert_pcm_equiv(
        "resample_captures_standalone_multistmt_insert_chain",
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\na\n    .lpf(650hz)\na\n    .chorus(0.25)\nr = resample(a, dur: 1bar, notes: [C3:1bar])\n#m 1bar {\n    a [_]\n    r [C3:1bar]\n}\nsong {\n    #m\n}\n",
        "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db).lpf(650hz).chorus(0.25)\nr = resample(a, dur: 1bar, notes: [C3:1bar])\n#m 1bar {\n    a [_]\n    r [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
}

#[test]
fn r55_f05a_dotted_stage_drv_promotion_and_3rd_gen_track_and_nested_preset_clones() {
    let hdr = "bpm: 120\nseed: 13\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n";
    let tail = "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n";

    assert_pcm_equiv(
        "dotted_lpf1_drv4_promotes_lowpass_stage_to_ladder",
        &format!(
            "{hdr}fx1 = LowPass(1.8khz).lpf(900hz, res: 0.3).reverb(mix: 0.15)\nfx2 = fx1(lpf#1.drv: 4, lpf#2.cutoff: 720hz)\nfx3 = fx2 {{ lpf#1.cutoff: 1.5khz, reverb.mix: 0.25 }}\na -> fx3\n{tail}"
        ),
        &format!(
            "{hdr}fx_r = LadderFilter(cutoff: 1.5khz, drive: 4).lpf(720hz, res: 0.3).reverb(mix: 0.25)\na -> fx_r\n{tail}"
        ),
    );

    assert_pcm_equiv(
        "dotted_hpf1_drv4_promotes_highpass_stage_to_hp24_ladder",
        &format!(
            "{hdr}fx1 = HighPass(800hz).reverb(mix: 0.15)\nfx2 = fx1(hpf#1.drv: 4)\nfx3 = fx2 {{ hpf#1.cutoff: 650hz, reverb.mix: 0.25 }}\na -> fx3\n{tail}"
        ),
        &format!(
            "{hdr}fx_r = LadderFilter(cutoff: 650hz, drive: 4, filter_type: 1).reverb(mix: 0.25)\na -> fx_r\n{tail}"
        ),
    );

    assert_pcm_equiv(
        "3rd_gen_track_clone_dotted_lpf1_lpf2_brace_override",
        concat!(
            "bpm: 120\nseed: 13\nmastering: #raw\nautomix: off\n",
            "t1 = Saw(gain: -9db).lpf(1.8khz).distortion(drv: 3, mix: 0.4).lpf(900hz, res: 0.3).reverb(mix: 0.15)\n",
            "t2 = t1(lpf#1.cutoff: 2.2khz, distortion.drv: 5)\nt3 = t2 { lpf#2.cutoff: 720hz, reverb.mix: 0.28 }\n#m 1bar {\n    t3 [C3:1bar]\n}\nsong {\n    #m\n}\n",
        ),
        "bpm: 120\nseed: 13\nmastering: #raw\nautomix: off\nt_r = Saw(gain: -9db).lpf(2.2khz).distortion(drv: 5, mix: 0.4).lpf(720hz, res: 0.3).reverb(mix: 0.28)\n#m 1bar {\n    t_r [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );

    let preset_hdr = concat!(
        "bpm: 120\nseed: 13\nmastering: #raw\nautomix: off\n",
        "preset Inner = Saw(gain: -9db).lpf(1.8khz).delay(time: 120ms, mix: 0.2)\npreset Outer = Inner().lpf(900hz, res: 0.3).reverb(mix: 0.15)\n",
    );
    assert_pcm_equiv(
        "nested_preset_call_and_brace_lpf1_lpf2_overrides",
        &format!(
            "{preset_hdr}p = Outer(lpf#1.cutoff: 2.1khz, delay.time: 180ms)\np2 = p {{ lpf#2.cutoff: 740hz, reverb.mix: 0.25 }}\n#m 1bar {{\n    p2 [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
        ),
        "bpm: 120\nseed: 13\nmastering: #raw\nautomix: off\np_r = Saw(gain: -9db).lpf(2.1khz).delay(time: 180ms, mix: 0.2).lpf(740hz, res: 0.3).reverb(mix: 0.25)\n#m 1bar {\n    p_r [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
}

#[test]
fn r55_f05b_root_dotted_and_preset_clone_oob_bounds_matrix() {
    let oob_base = concat!(
        "bpm: 120\na = Saw()\n",
        "preset Inner = Saw(gain: -9db).lpf(1.8khz).delay(time: 120ms, mix: 0.2)\n",
        "preset Outer = Inner().lpf(900hz, res: 0.3).compressor(thresh: -18db, ratio: 4).reverb(mix: 0.15)\n",
        "fx1 = LowPass(1.8khz).delay(time: 120ms, mix: 0.2).compressor(thresh: -18db, ratio: 4).lpf(900hz, res: 0.3).reverb(mix: 0.15)\n",
        "t1 = Saw(cutoff: 1.2khz).lpf(1.8khz).lpf(900hz, res: 0.3).reverb(mix: 0.15)\nt2 = t1(lpf#1.cutoff: 1.5khz)\n",
    );
    let oob_cases: [(&str, &str); 20] = [
        (
            "fx_call_lpf1_cutoff_oob_hz",
            "bad = fx1(lpf#1.cutoff: 999khz)",
        ),
        (
            "fx_brace_lpf2_cutoff_oob_hz",
            "bad = fx1 { lpf#2.cutoff: 1hz }",
        ),
        ("fx_call_lpf1_drv_oob", "bad = fx1(lpf#1.drv: 999)"),
        ("fx_brace_lpf1_drv_oob", "bad = fx1 { lpf#1.drv: -2 }"),
        (
            "fx_call_delay_time_oob_ms",
            "bad = fx1(delay.time: 99000ms)",
        ),
        ("fx_brace_delay_time_oob_s", "bad = fx1 { delay.time: 99s }"),
        (
            "fx_call_comp_thresh_oob_db",
            "bad = fx1(compressor.thresh: 24db)",
        ),
        (
            "fx_brace_comp_ratio_oob",
            "bad = fx1 { compressor.ratio: 999 }",
        ),
        ("fx_call_removed_pct_literal", "bad = fx1(reverb.mix: 50%)"),
        (
            "fx_brace_bad_enum_tag",
            "bad = fx1 { reverb.mode: #nonexistent_mode }",
        ),
        (
            "trk_gen3_brace_lpf2_cutoff_oob",
            "t3 = t2 { lpf#2.cutoff: 999khz }",
        ),
        ("trk_gen3_call_lpf9_bad_idx", "t3 = t2(lpf#9.cutoff: 800hz)"),
        ("trk_call_root_cutoff_oob", "bad = t1(cutoff: 999khz)"),
        ("trk_brace_root_cutoff_oob", "bad = t1 { cutoff: 999khz }"),
        ("trk_brace_root_pan_oob", "bad = t1 { pan: 5.0 }"),
        (
            "preset_call_lpf1_cutoff_oob",
            "bad = Outer(lpf#1.cutoff: 999khz)",
        ),
        (
            "preset_brace_lpf2_cutoff_oob",
            "bad = Outer { lpf#2.cutoff: 999khz }",
        ),
        ("preset_call_delay_time_oob", "bad = Outer(delay.time: 99s)"),
        (
            "preset_brace_reverb_mix_oob",
            "bad = Outer { reverb.mix: 5.0 }",
        ),
        (
            "preset_call_bad_enum_tag",
            "bad = Outer(reverb.mode: #nonexistent_mode)",
        ),
    ];
    for (lbl, bad_stmt) in oob_cases {
        let diags = compile(&format!("{oob_base}{bad_stmt}\na [C3]\n")).diagnostics;
        assert!(
            diags.iter().any(|d| d.severity == SEVERITY_ERROR),
            "`{lbl}` (`{bad_stmt}`) failed to emit SEVERITY_ERROR; got: {diags:?}"
        );
    }
}

fn assert_hat_and_width_utility_stages() {
    const EXPECTED_HAT_GAIN: f64 = 0.22;
    const EXPECTED_UNITY_GAIN: f64 = 1.0;
    const EXPECTED_HAT_PAN: f64 = -0.18;
    const EXPECTED_WIDTH: f64 = 1.4;
    const PARAM_TOL: f64 = 1.0e-6;
    const MIN_LEFT_PAN_RATIO: f32 = 1.15;

    let hat_src = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "hat_c = Drum(#hat_closed, decay: 34ms, gain: 0.22).gain(0db, pan: -0.18)\n",
        "#m 1bar {\n    hat_c [x x x x]\n}\nsong {\n    #m\n}\n",
    );
    let hat_ref = concat!(
        "bpm: 120\nseed: 7\nmastering: #raw\nautomix: off\n",
        "hat_c = Drum(#hat_closed, decay: 34ms, gain: 0.22)\namp = Amplifier(gain: 0db, pan: -0.18)\nhat_c -> amp\n",
        "#m 1bar {\n    hat_c [x x x x]\n}\nsong {\n    #m\n}\n",
    );
    let hat_graph = compile_clean_str(hat_src);
    let Some(hat_node) = hat_graph.nodes.get("hat_c") else {
        panic!("Expected 'hat_c' node in graph");
    };
    let hat_gain = hat_node
        .params
        .get("gain")
        .and_then(serde_json::Value::as_f64);
    assert!(
        hat_gain.is_some_and(|g| (g - EXPECTED_HAT_GAIN).abs() <= PARAM_TOL),
        "Drum gain must stay 0.22, got {hat_gain:?}"
    );
    assert!(
        hat_graph.nodes.values().any(|n| {
            n.module_type == "Amplifier"
                && n.params
                    .get("gain")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|g| (g - EXPECTED_UNITY_GAIN).abs() <= PARAM_TOL)
                && n.params
                    .get("pan")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|p| (p - EXPECTED_HAT_PAN).abs() <= PARAM_TOL)
        }),
        "Expected Amplifier(gain: 1.0, pan: -0.18) stage in graph: {:?}",
        hat_graph.nodes
    );
    let hat_pcm = render_stereo(hat_graph, DETERMINISM_FRAMES_2048);
    let (l_rms, r_rms) = (slice_rms(&hat_pcm.0), slice_rms(&hat_pcm.1));
    assert!(
        l_rms > r_rms * MIN_LEFT_PAN_RATIO,
        "Expected left-panned hat_c (`L_rms > R_rms`), got L={l_rms:.6}, R={r_rms:.6}"
    );
    assert_pcm_equiv(
        "hat_c_inline_gain_pan_vs_explicit_amplifier",
        hat_src,
        hat_ref,
    );

    for callee in ["width", "wid"] {
        let width_src = format!(
            "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\nlead = Saw(gain: -9db).chorus(0.35).{callee}(1.4)\n#m 1bar {{\n    lead [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
        );
        let width_ref = concat!(
            "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\n",
            "lead = Saw(gain: -9db).chorus(0.35)\nim = StereoImager(width: 1.4)\nlead -> im\n",
            "#m 1bar {\n    lead [C3:1bar]\n}\nsong {\n    #m\n}\n",
        );
        let width_graph = compile_clean_str(&width_src);
        assert!(
            width_graph.nodes.values().any(|n| {
                n.module_type == "StereoImager"
                    && n.params
                        .get("width")
                        .and_then(serde_json::Value::as_f64)
                        .is_some_and(|w| (w - EXPECTED_WIDTH).abs() <= PARAM_TOL)
            }),
            "Expected StereoImager(width: 1.4) for `.{callee}(1.4)`, got: {:?}",
            width_graph.nodes
        );
        assert_pcm_equiv(
            &format!("inline_{callee}_1_4_vs_stereo_imager"),
            &width_src,
            width_ref,
        );
    }
}

#[test]
fn r55_f06_device_chain_gain_and_width_insert_amplifier_and_stereo_imager_stages() {
    let bus_hdr = "bpm: 120\nseed: 21\nmastering: #raw\nautomix: off\nfx1 = Bus().reverb(mix: 0.25)\nsat_bus = Distortion(drive: 7, mix: 1.0)\n";
    let bus_ref = format!(
        "{bus_hdr}a_ref = Saw(gain: -9db).lpf(900hz).chorus(0.2).gain(-12db)\na_ref -> sat_bus\nmix {{\n    a_ref 0db fx1: -6db\n}}\n#m 1bar {{\n    a_ref [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
    );
    for (lbl, a_setup, mix_fader) in [
        (
            "inline_chain_vs_post_chorus_gain_stage",
            "a = Saw(gain: -9db).lpf(900hz).chorus(0.2)\na -> sat_bus\n",
            "-12db",
        ),
        (
            "standalone_multiline_vs_post_chorus_gain_stage",
            "a = Saw(gain: -9db)\na\n    .lpf(900hz)\n    .chorus(0.2)\na -> sat_bus\n",
            "-12db",
        ),
        (
            "standalone_multistmt_vs_post_chorus_gain_stage",
            "a = Saw(gain: -9db)\na\n    .lpf(900hz)\na\n    .chorus(0.2)\na -> sat_bus\n",
            "-12db",
        ),
        (
            "standalone_multiline_explicit_gain_stage",
            "a = Saw(gain: -9db)\na\n    .lpf(900hz)\n    .chorus(0.2)\n    .gain(-12db)\na -> sat_bus\n",
            "0db",
        ),
        (
            "standalone_multistmt_explicit_gain_stage",
            "a = Saw(gain: -9db)\na\n    .lpf(900hz)\na\n    .chorus(0.2)\na\n    .gain(-12db)\na -> sat_bus\n",
            "0db",
        ),
    ] {
        let lhs = format!(
            "{bus_hdr}{a_setup}mix {{\n    a {mix_fader} fx1: -6db\n}}\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
        );
        assert_pcm_equiv(lbl, &lhs, &bus_ref);
    }

    assert_hat_and_width_utility_stages();
}
