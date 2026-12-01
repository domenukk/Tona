//! `ML.70c` Round-53 Gate R regression suite covering `R53-F01` .. `R53-F05`:
//! - `R53-F01`: Cloned multi-stage FX chains select bare override targets via 3-tier priority
//!   (explicit param -> declared port -> bridge alias with `LowPass`->`LadderFilter` promotion)
//!   so downstream `LowPass` stages never steal `drv:` from `Distortion`, and out-of-range
//!   overrides like `fx1(drv: 999)` emit `SEVERITY_ERROR`.
//! - `R53-F02`: `Wavetable` (and generators lacking native `filter_env_amount`) attach a companion
//!   `{name}_fenv` (`Envelope`) modulating `{name}_filter.cutoff` when `filter_adsr` /
//!   `filter_attack..filter_release` / `filter_env_amount` are configured, with clone and
//!   section/macro update support.
//! - `R53-F03`: `tona_fmt_fix` rewrites standalone multiline `a\n    .send(...)` chains without
//!   leaving stray `a` statements, updates existing `<bus>:` sends in place without duplicating
//!   keys, and expands `;`-separated `mix { a -3db; b -5db }` in both `tona_fmt_fix` and `tona_fmt`.
//! - `R53-F04`: `FmAlgorithm::Cascade` accepts `#stack` as a `#[param_enum]` alias for `#cascade`.
//! - `R53-F05`: `LaneWorkspace` rejects reserved structural/block names (`mix`, `song`, `live`,
//!   `arrange`, `arrangement`, `perform`, `harmony`, `master`, `out`, `preset`, `macro`, `marker`,
//!   `at`, `last`, `every`) with `InvalidTrackName` and ignores contextual block headers in
//!   `name_references`.

use tonalang::{
    compile, format_script,
    formatter::{tona_fmt, tona_fmt_fix},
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
const EARLY_WIN_START: usize = 960;
const LATE_WIN_START: usize = 12_000;
const CENTROID_WIN_LEN: usize = 4_800;
const MIN_CENTROID_SHIFT_HZ: f64 = 45.0;
const BIN_START_HZ: u32 = 100;
const BIN_END_HZ: u32 = 8_000;
const BIN_STEP_HZ: usize = 100;
const HANN_HALF: f64 = 0.5;
const HANN_ONE: f64 = 1.0;
const MIN_ENERGY_EPS: f64 = 1.0e-18;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_MOD_PCM_DELTA: f32 = 2.0e-3;
const HALF_F32: f32 = 0.5;
const AMP_DECAY_RATIO_MIN: f32 = 4.0;
const EXPECTED_SINGLE_SEND_KEY: usize = 1;

const RESERVED_17_TRACK_NAMES: [&str; 17] = [
    "bpm",
    "loop",
    "mix",
    "song",
    "live",
    "arrange",
    "arrangement",
    "perform",
    "harmony",
    "master",
    "out",
    "preset",
    "macro",
    "marker",
    "at",
    "last",
    "every",
];

const CONTEXTUAL_18_TRACK_IDENTS: [&str; 18] = [
    "seq",
    "as",
    "pack",
    "sample_pack",
    "assert",
    "mod",
    "plugin",
    "fx",
    "eff",
    "effect",
    "filt",
    "filter",
    "syn",
    "synth",
    "smp",
    "sample",
    "inst",
    "instrument",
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

#[must_use]
fn spectral_centroid_hz(samples: &[f32], sr: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let n_f = samples.len() as f64;
    let mut weighted = 0.0_f64;
    let mut total_e = 0.0_f64;
    for bin_hz in (BIN_START_HZ..=BIN_END_HZ).step_by(BIN_STEP_HZ) {
        let freq = f64::from(bin_hz);
        let omega = core::f64::consts::TAU * freq / sr;
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (i, &s) in samples.iter().enumerate() {
            let win = HANN_HALF * (HANN_ONE - (core::f64::consts::TAU * (i as f64) / n_f).cos());
            let x = f64::from(s) * win;
            let ang = omega * (i as f64);
            re += x * ang.cos();
            im -= x * ang.sin();
        }
        let energy = re * re + im * im;
        weighted += freq * energy;
        total_e += energy;
    }
    if total_e <= MIN_ENERGY_EPS {
        0.0
    } else {
        weighted / total_e
    }
}

fn assert_pcm_equiv_frames(label: &str, lhs_src: &str, rhs_src: &str, frames: usize) {
    let lhs_pcm = render_stereo(compile_clean_str(lhs_src), frames);
    let rhs_pcm = render_stereo(compile_clean_str(rhs_src), frames);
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

fn assert_pcm_equiv(label: &str, lhs_src: &str, rhs_src: &str) {
    assert_pcm_equiv_frames(label, lhs_src, rhs_src, DETERMINISM_FRAMES_2048);
}

#[test]
fn r53_f01_cloned_multistage_fx_bare_drv_routing_and_oob_validation() {
    let hdr = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx1 = LowPass(1.8khz).distortion(drv: 3, mix: 0.4).lpf(900hz, res: 0.3).reverb(mix: 0.15)\n",
        "fx2 = fx1(drv: 5, lpf#1.cutoff: 2.4khz, lpf#2.cutoff: 700hz, mix: 0.25)\n",
        "fx3 = fx2 { res: 0.5 }\n",
        "fx4 = fx3(distortion.mix: 0.6)\n",
    );
    let mk_ref = |lp1_cut: &str, drv: &str, d_mix: &str, lp2_cut: &str, lp2_res: &str, rm: &str| {
        format!(
            "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\nfx_ref = LowPass({lp1_cut}).distortion(drv: {drv}, mix: {d_mix}).lpf({lp2_cut}, res: {lp2_res}).reverb(mix: {rm})\na -> fx_ref\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
        )
    };
    let fx2_src = format!("{hdr}a -> fx2\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n");
    assert_pcm_equiv(
        "1st_gen_fx2_bare_drv_hits_distortion",
        &fx2_src,
        &mk_ref("2.4khz", "5", "0.4", "700hz", "0.3", "0.25"),
    );
    let fx3_src = format!("{hdr}a -> fx3\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n");
    assert_pcm_equiv(
        "2nd_gen_fx3_brace_res_on_last_lpf",
        &fx3_src,
        &mk_ref("2.4khz", "5", "0.4", "700hz", "0.5", "0.25"),
    );
    let fx4_src = format!("{hdr}a -> fx4\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n");
    assert_pcm_equiv(
        "3rd_gen_fx4_dotted_distortion_mix",
        &fx4_src,
        &mk_ref("2.4khz", "5", "0.6", "700hz", "0.5", "0.25"),
    );
    let fx5_src = format!(
        "{hdr}fx5 = fx4 {{ lpf#1.cutoff: 1.5khz, lpf#2.res: 0.7 }}\na -> fx5\n#m 1bar {{\n    a [C3:1bar]\n}}\nsong {{\n    #m\n}}\n"
    );
    assert_pcm_equiv(
        "4th_gen_fx5_brace_indexed_lpf1_and_lpf2",
        &fx5_src,
        &mk_ref("1.5khz", "5", "0.6", "700hz", "0.7", "0.25"),
    );

    let tier3_lp_clean = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_lp = LowPass(1.4khz).reverb(mix: 0.15)\nfx_lp_0 = fx_lp(drv: 0, mix: 0.2)\na -> fx_lp_0\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let tier3_lp_driven = concat!(
        "bpm: 120\nseed: 11\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\n",
        "fx_lp = LowPass(1.4khz).reverb(mix: 0.15)\nfx_lp_hot = fx_lp(drv: 6.0, mix: 0.2)\na -> fx_lp_hot\n",
        "#m 1bar {\n    a [C3:1bar]\n}\nsong {\n    #m\n}\n",
    );
    let pcm_lp0 = render_stereo(compile_clean_str(tier3_lp_clean), DETERMINISM_FRAMES_2048);
    let pcm_lph = render_stereo(compile_clean_str(tier3_lp_driven), DETERMINISM_FRAMES_2048);
    assert!(
        max_stereo_diff(&pcm_lp0, &pcm_lph) > MIN_MOD_PCM_DELTA,
        "Tier 3 LowPass->LadderFilter promotion must make bare `drv:` audibly active when no Distortion stage exists"
    );

    for (bad_lbl, bad_line) in [
        ("fx_oob_drv", "fx_oob = fx1(drv: 999)"),
        (
            "fx_oob_lp_only_drv",
            "fx_oob_lp = LowPass(1.4khz).reverb(mix: 0.15)\nfx_oob2 = fx_oob_lp(drv: 999)",
        ),
    ] {
        let bad_src = format!(
            "bpm: 120\na = Saw()\nfx1 = LowPass(1.8khz).distortion(drv: 3, mix: 0.4).lpf(900hz, res: 0.3).reverb(mix: 0.15)\n{bad_line}\na [C3]\n"
        );
        let diags = compile(&bad_src).diagnostics;
        assert!(
            diags.iter().any(|d| d.severity == SEVERITY_ERROR),
            "`{bad_lbl}` expected SEVERITY_ERROR for out-of-range `drv: 999`, got: {diags:?}"
        );
    }
}

#[test]
fn r53_f02_wavetable_companion_filter_envelope_and_runtime_updates() {
    let mk_wt = |extra: &str| {
        format!(
            "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\np = Wavetable(position: 0.5, cutoff: 420hz, adsr: Adsr(2ms, 500ms, 1.0, 100ms), {extra}, gain: -8db)\n#s 1bar {{\n    p [C4:2beats _ _]\n}}\nsong {{\n    #s\n}}\n"
        )
    };
    let pz = render_stereo(
        compile_clean_str(&mk_wt(
            "filter_adsr: Adsr(2ms, 800ms, 0.9, 200ms), filter_env_amount: 0.0",
        )),
        ENV_FRAMES_24000,
    );
    let pf = render_stereo(
        compile_clean_str(&mk_wt(
            "filter_adsr: Adsr(2ms, 30ms, 0.0, 20ms), filter_env_amount: 0.85",
        )),
        ENV_FRAMES_24000,
    );
    let ps = render_stereo(
        compile_clean_str(&mk_wt(
            "filter_adsr: Adsr(2ms, 800ms, 0.9, 200ms), filter_env_amount: 0.85",
        )),
        ENV_FRAMES_24000,
    );
    let d_zs = max_stereo_diff(&pz, &ps);
    let d_fs = max_stereo_diff(&pf, &ps);
    let c_lf = spectral_centroid_hz(
        &pf.0[LATE_WIN_START..LATE_WIN_START + CENTROID_WIN_LEN],
        f64::from(SR_48K),
    );
    let c_ls = spectral_centroid_hz(
        &ps.0[LATE_WIN_START..LATE_WIN_START + CENTROID_WIN_LEN],
        f64::from(SR_48K),
    );
    let p_med = render_stereo(
        compile_clean_str(&mk_wt(
            "res: 0.1, filter_adsr: Adsr(2ms, 260ms, 0.0, 20ms), filter_env_amount: 0.95",
        )),
        ENV_FRAMES_24000,
    );
    let c_em = spectral_centroid_hz(
        &p_med.0[EARLY_WIN_START..EARLY_WIN_START + CENTROID_WIN_LEN],
        f64::from(SR_48K),
    );
    let c_lm = spectral_centroid_hz(
        &p_med.0[ENV_FRAMES_24000 - CENTROID_WIN_LEN..ENV_FRAMES_24000],
        f64::from(SR_48K),
    );
    assert!(
        d_zs > MIN_MOD_PCM_DELTA && d_fs > MIN_MOD_PCM_DELTA,
        "Wavetable filter_adsr + filter_env_amount produced no audible modulation: d_zs={d_zs:.6e}, d_fs={d_fs:.6e}"
    );
    assert!(
        c_em > c_lm + MIN_CENTROID_SHIFT_HZ && c_ls > c_lf + MIN_CENTROID_SHIFT_HZ,
        "Expected Wavetable filter envelope centroid decay & sustain brightness shift: c_em={c_em:.1}Hz, c_lm={c_lm:.1}Hz, c_lf={c_lf:.1}Hz, c_ls={c_ls:.1}Hz"
    );

    assert_pcm_equiv_frames(
        "wavetable_filter_adsr_vs_explicit_filter_attack_decay_sustain_release",
        &mk_wt("filter_adsr: Adsr(5ms, 180ms, 0.35, 90ms), filter_env_amount: 0.65"),
        &mk_wt(
            "filter_attack: 5ms, filter_decay: 180ms, filter_sustain: 0.35, filter_release: 90ms, filter_env_amount: 0.65",
        ),
        ENV_FRAMES_24000,
    );

    let wt_no_explicit_cutoff_zero = "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\np = Wavetable(position: 0.5, adsr: Adsr(2ms, 500ms, 1.0, 100ms), filter_adsr: Adsr(2ms, 300ms, 0.8, 100ms), filter_env_amount: 0.0, gain: -8db)\n#s 1bar {\n    p [C4:2beats _ _]\n}\nsong {\n    #s\n}\n";
    let wt_no_explicit_cutoff_pos = "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\np = Wavetable(position: 0.5, adsr: Adsr(2ms, 500ms, 1.0, 100ms), filter_adsr: Adsr(2ms, 300ms, 0.8, 100ms), filter_env_amount: 0.75, gain: -8db)\n#s 1bar {\n    p [C4:2beats _ _]\n}\nsong {\n    #s\n}\n";
    let p_nc_z = render_stereo(
        compile_clean_str(wt_no_explicit_cutoff_zero),
        ENV_FRAMES_24000,
    );
    let p_nc_p = render_stereo(
        compile_clean_str(wt_no_explicit_cutoff_pos),
        ENV_FRAMES_24000,
    );
    assert!(
        max_stereo_diff(&p_nc_z, &p_nc_p) > MIN_MOD_PCM_DELTA,
        "Wavetable with filter_adsr/filter_env_amount and implicit cutoff must auto-attach companion filter + envelope"
    );

    let mk_wt_rt = |f_amt: &str, f_dec: &str| {
        format!(
            "bpm: 120\nseed: 12\nmastering: #raw\nautomix: off\nwt_t = Wavetable(position: 0.5, cutoff: 420hz, adsr: Adsr(2ms, 500ms, 1.0, 100ms), filter_adsr: Adsr(2ms, 30ms, 0.0, 20ms), filter_env_amount: 0.1, gain: -8db)\nmacro env_m = {f_amt} {{ wt_t.filter_env_amount: 0.0..0.9 }}\n#s 1bar {{\n    wt_t [C4:2beats _ _]\n    wt_t.filter_decay = {f_dec}\n}}\nsong {{\n    #s\n    env_m 1: {f_amt} 1.4: {f_amt}\n}}\n"
        )
    };
    let p_rt_lo = render_stereo(
        compile_clean_str(&mk_wt_rt("0.0", "30ms")),
        ENV_FRAMES_24000,
    );
    let p_rt_hi = render_stereo(
        compile_clean_str(&mk_wt_rt("1.0", "800ms")),
        ENV_FRAMES_24000,
    );
    assert!(
        max_stereo_diff(&p_rt_lo, &p_rt_hi) > MIN_MOD_PCM_DELTA,
        "Wavetable section `filter_decay` + macro `filter_env_amount` must audibly update companion filter envelope"
    );
}

#[test]
fn r53_f03_tona_fmt_fix_multiline_standalone_send_dedup_merge_and_semicolon_mix() {
    let base_hdr = "bpm: 120\nseed: 19\nmastering: #raw\nautomix: off\na = Saw(gain: -9db)\nb = Sine(gain: -11db)\nfx1 = Bus().hpf(120hz).reverb(mix: 0.25)\nfx2 = Bus().lpf(1.2khz).delay(time: 1/8, mix: 0.25)\n";
    let base_song = "#m 1bar {\n    a [C3:1bar]\n    b [G3:1bar]\n}\nsong {\n    #m\n}\n";

    let raw_standalone_multiline =
        format!("{base_hdr}a\n    .send(fx1, -6db)\n    .send(fx2, -9db)\n{base_song}");
    let canon_standalone_multiline =
        format!("{base_hdr}mix {{\n    a fx1: -6db fx2: -9db\n}}\n{base_song}");
    let fixed_standalone = tona_fmt_fix(&raw_standalone_multiline);
    assert_eq!(format_script(&fixed_standalone), fixed_standalone);
    assert_eq!(tona_fmt_fix(&fixed_standalone), fixed_standalone);
    assert!(!fixed_standalone.contains(".send("));
    assert_pcm_equiv(
        "fmt_fix_multiline_chained_send_stmt",
        &fixed_standalone,
        &canon_standalone_multiline,
    );

    let raw_update_send =
        format!("{base_hdr}a.send(fx1, -6db)\nmix {{\n    a -3db fx1: -12db\n}}\n{base_song}");
    let canon_update_send = format!("{base_hdr}mix {{\n    a -3db fx1: -6db\n}}\n{base_song}");
    let fixed_upd = tona_fmt_fix(&raw_update_send);
    assert_eq!(
        fixed_upd.matches("fx1:").count(),
        EXPECTED_SINGLE_SEND_KEY,
        "Expected existing `fx1:` send to be updated in place rather than duplicated:\n{fixed_upd}"
    );
    assert_eq!(format_script(&fixed_upd), fixed_upd);
    assert_eq!(tona_fmt_fix(&fixed_upd), fixed_upd);
    assert_pcm_equiv(
        "fmt_fix_existing_send_update_merge",
        &fixed_upd,
        &canon_update_send,
    );

    let raw_semicolon_mix = format!("{base_hdr}mix {{ a -3db; b -5db }}\n{base_song}");
    let canon_semicolon_mix = format!("{base_hdr}mix {{\n    a -3db\n    b -5db\n}}\n{base_song}");
    let fixed_semi = tona_fmt_fix(&raw_semicolon_mix);
    let fmt_semi = format_script(&raw_semicolon_mix);
    assert!(
        !fixed_semi.contains(';') && !fmt_semi.contains(';'),
        "Expected `;` inside `mix {{ ... }}` to expand to multi-line canonical rows:\nfixed:\n{fixed_semi}\nfmt:\n{fmt_semi}"
    );
    assert_eq!(format_script(&fixed_semi), fixed_semi);
    assert_eq!(format_script(&fmt_semi), fmt_semi);
    assert_pcm_equiv(
        "fmt_fix_semicolon_mix_without_send",
        &fixed_semi,
        &canon_semicolon_mix,
    );
}

#[test]
fn r53_f04_fm_stack_algorithm_alias_and_cascade_parity() {
    let mk_fm = |algo: &str, extra: &str| {
        format!(
            "bpm: 120\nseed: 9\nmastering: #raw\nautomix: off\np = Fm(algo: {algo}, index: 3.2, {extra}, gain: -8db)\n#s 1bar {{\n    p [C4:2beats _ _]\n}}\nsong {{\n    #s\n}}\n"
        )
    };
    assert_pcm_equiv_frames(
        "fm_stack_vs_cascade_alias_parity",
        &mk_fm("#stack", "adsr: Adsr(2ms, 300ms, 0.85, 150ms)"),
        &mk_fm("#cascade", "adsr: Adsr(2ms, 300ms, 0.85, 150ms)"),
        ENV_FRAMES_24000,
    );

    let short_amp = render_stereo(
        compile_clean_str(&mk_fm("#stack", "adsr: Adsr(2ms, 30ms, 0.0, 20ms)")),
        ENV_FRAMES_24000,
    );
    let sust_amp = render_stereo(
        compile_clean_str(&mk_fm("#stack", "env: Adsr(2ms, 300ms, 0.9, 200ms)")),
        ENV_FRAMES_24000,
    );
    let rms_s = slice_rms(&short_amp.0[LATE_WIN_START..LATE_WIN_START + CENTROID_WIN_LEN]);
    let rms_l = slice_rms(&sust_amp.0[LATE_WIN_START..LATE_WIN_START + CENTROID_WIN_LEN]);
    assert!(
        rms_l > MIN_AUDIBLE_RMS && rms_l > rms_s * AMP_DECAY_RATIO_MIN,
        "`Fm(#stack)` carrier envelope failed decay check: rms_s={rms_s:.5e}, rms_l={rms_l:.5e}"
    );
}

#[test]
fn r53_f05_lane_workspace_reserved_structural_names_rejected_and_block_headers_ignored() {
    let mut decls = String::from(
        "bpm: 122\nseed: 53\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\nfx_ret = Bus().reverb(mix: 0.15)\n",
    );
    let mut mix_rows = String::from("mix {\n");
    let mut sec_rows = String::from("#intro 1bar {\n");
    for kw in CONTEXTUAL_18_TRACK_IDENTS {
        decls.push_str(kw);
        decls.push_str(" = Saw(cutoff: 900hz, gain: -18db)\n");
        mix_rows.push_str("    ");
        mix_rows.push_str(kw);
        mix_rows.push_str(" -8db fx_ret: -14db\n");
        sec_rows.push_str("    ");
        sec_rows.push_str(kw);
        sec_rows.push_str(" [C3:1bar]\n");
    }
    mix_rows.push_str("    fx_ret -6db\n}\n");
    sec_rows.push_str("}\n");
    let orig = tona_fmt(&format!(
        "{decls}\n{mix_rows}\n{sec_rows}\nsong {{\n    #intro\n}}\n\nlive {{\n    launch: 1bar\n    #intro then stop\n}}\n"
    ));

    let ws0 = match explode_into_lane_files(&orig) {
        Ok(ws) => ws,
        Err(err) => panic!("`explode_into_lane_files` failed: {err}"),
    };
    let got: Vec<&str> = ws0.lanes.iter().map(|l| l.track.as_str()).collect();
    assert_eq!(got, CONTEXTUAL_18_TRACK_IDENTS);
    assert_eq!(join_lane_files(&ws0), orig);

    for reserved in RESERVED_17_TRACK_NAMES {
        let add_res = add_lane(&ws0, reserved, "Saw()");
        assert!(
            matches!(add_res, Err(LaneWorkspaceError::InvalidTrackName(_))),
            "`add_lane(..., \"{reserved}\", ...)` must return InvalidTrackName, got: {add_res:?}"
        );
        let ren_res = rename_lane(&ws0, "seq", reserved);
        assert!(
            matches!(ren_res, Err(LaneWorkspaceError::InvalidTrackName(_))),
            "`rename_lane(..., \"seq\", \"{reserved}\")` must return InvalidTrackName, got: {ren_res:?}"
        );
    }

    let ws_mutated = match rename_lane(&ws0, "seq", "seq_tmp")
        .and_then(|w| rename_lane(&w, "as", "seq"))
        .and_then(|w| rename_lane(&w, "seq_tmp", "as"))
        .and_then(|w| delete_lane(&w, "mod"))
        .and_then(|w| add_lane(&w, "mod", "Saw(cutoff: 800hz, gain: -18db)"))
    {
        Ok(ws) => ws,
        Err(err) => panic!("contextual lane mutations failed: {err}"),
    };
    let rejoined = join_lane_files(&ws_mutated);
    assert_eq!(format_script(&rejoined), rejoined);
    let _compiled = compile_clean_str(&rejoined);
}
