//! `ML.70c` Round-59 Gate R regression suite covering `R59-F02`, `R59-F03`, and `R59-F04`:
//! - `R59-F02`: Instrument `preset` (`SynthDefinition`) calls resolve shorthand & case-insensitive
//!   kwargs (`drv:`, `DRIVE:`, `wid:`) to formal parameters across multi-sink bodies, required
//!   formals, nested presets, and module-qualified presets without leaking onto root synth params.
//! - `R59-F03`: Multi-stage track clone `{ stereo_imager.wid:, reverb.wid:, mid_side.wid: }`
//!   matches `"Mid/Side"` via `mid_side` and normalizes `.wid`, and `Lfo -> a.reverb.wid`
//!   (plus `mid_side.wid` / `stereo_imager.wid`) wires modulation onto the `"width"` port.
//! - `R59-F04`: Lexical `fn` bodies isolate `db_const_bindings` / `const_value_bindings`,
//!   non-`=` `#section` ramps (`a.amp.gain -12db -> hi_g`, `a.amp.gain -g -> g`,
//!   `a.lpf.cutoff (lo_f * 2) -> hi_f`) parse and evaluate cleanly, and cross-file
//!   `use "lib/levels.tona"` preserves dB-unit provenance on named ramp endpoints.

use tonalang::{
    compile, compile_file,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const FRAMES_ONE_BEAT: usize = 24_000;
const FRAMES_FOUR_BEATS: usize = 96_000;
const FRAMES_EIGHT_BEATS: usize = 192_000;
const PCM_EQUIV_TOL: f32 = 1.0e-6;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const MIN_MOD_STEREO_DIFF: f32 = 1.0e-4;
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
fn r59_f02_instrument_preset_shorthand_multisink_required_and_module_kwargs() {
    let hdr = concat!(
        r#"bpm: 120
seed: 89
mastering: #raw
automix: off
"#,
        "preset AcidVoice(cutoff = 900hz, drive = 2.5) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)\n",
        "preset DualPolish(width = 1.0) = Saw(gain: -9db).chorus(0.25, mix: 0.35).width(width).reverb(0.45, wid: width * 0.5)\n",
        "preset WetPulse(width = 1.0) = Pulse(voices: 1, unison: 0, pitch_drift: 0, pw: 0.25, gain: -9db).reverb(0.45, wid: width)\n",
        "preset ReqAcid(cutoff, drive) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)\n",
        r#"module Synths {
    preset AcidVoice(cutoff = 900hz, drive = 2.5) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)
}
"#,
    );
    let tail_a = r#"#m 1bar {
    a [C2:1bar]
}
song {
    #m
}
"#;
    let bare_hdr = r#"bpm: 120
seed: 89
mastering: #raw
automix: off
"#;

    assert_pcm_equiv(
        "inst_preset_acid_voice_shorthand_drv",
        &format!(
            r#"{hdr}a = AcidVoice(drv: 6.5)
{tail_a}"#
        ),
        &format!(
            r#"{bare_hdr}a = Saw(cutoff: 900hz, gain: -9db).overdrive(drive: 6.5)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "inst_preset_acid_voice_case_insensitive_DRIVE",
        &format!(
            r#"{hdr}a = AcidVoice(DRIVE: 6.5)
{tail_a}"#
        ),
        &format!(
            r#"{bare_hdr}a = Saw(cutoff: 900hz, gain: -9db).overdrive(drive: 6.5)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "inst_preset_dual_polish_shorthand_wid_propagates_to_all_sinks",
        &format!("{hdr}a = DualPolish(wid: 1.8)\n{tail_a}"),
        &format!(
            r#"{bare_hdr}a = Saw(gain: -9db).chorus(0.25, mix: 0.35).width(1.8).reverb(0.45, width: 0.9)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "inst_preset_wet_pulse_shorthand_wid_preserves_pulse_duty",
        &format!(
            r#"{hdr}a = WetPulse(wid: 0.15)
{tail_a}"#
        ),
        &format!(
            r#"{bare_hdr}a = Pulse(voices: 1, unison: 0, pitch_drift: 0, pw: 0.25, gain: -9db).reverb(0.45, width: 0.15)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "inst_preset_required_formal_satisfied_via_shorthand_drv",
        &format!("{hdr}a = ReqAcid(1.2khz, drv: 4.5)\n{tail_a}"),
        &format!(
            r#"{bare_hdr}a = Saw(cutoff: 1.2khz, gain: -9db).overdrive(drive: 4.5)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "module_qualified_inst_preset_shorthand_drv",
        &format!(
            r#"{hdr}a = Synths.AcidVoice(drv: 6.5)
{tail_a}"#
        ),
        &format!(
            r#"{bare_hdr}a = Saw(cutoff: 900hz, gain: -9db).overdrive(drive: 6.5)
{tail_a}"#
        ),
    );
}

#[test]
fn r59_f02_instrument_preset_shorthand_diagnostics_and_zero_fp_boundary() {
    let hdr = concat!(
        r#"bpm: 120
seed: 107
mastering: #raw
automix: off
"#,
        "preset L1Acid(cutoff = 900hz, drive = 2.5) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)\n",
        "preset L2Acid(cutoff = 1.1khz, drive = 3.0) = L1Acid(cutoff, drive)\n",
        "preset WetHall(width = 1.0) = Saw(gain: -9db).reverb(0.45, wid: width)\n",
        "preset two_lpf = .lpf(3.2khz).overdrive(drive: 2.0).lpf(1.2khz)\n",
        "preset FilteredSaw = Saw(gain: -9db).two_lpf()\n",
        "module Lib {\n",
        "    preset ReqAcid(cutoff, drive) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)\n",
        "}\n",
    );
    for (lbl, bad_stmt) in [
        (
            "inst_preset_dup_pos_and_shorthand_drv",
            "bad = L1Acid(900hz, 2.5, drv: 4.0)",
        ),
        (
            "nested_inst_preset_shorthand_drv_oob_low",
            "bad = L2Acid(drv: 0.2)",
        ),
        (
            "nested_inst_preset_shorthand_drv_oob_high",
            "bad = L2Acid(drv: 99.0)",
        ),
        (
            "wet_hall_shorthand_wid_exceeds_reverb_max_2",
            "bad = WetHall(wid: 2.5)",
        ),
        (
            "module_preset_missing_required_drive",
            "bad = Lib.ReqAcid(900hz)",
        ),
        (
            "module_preset_extra_pos_arg",
            "bad = Lib.ReqAcid(900hz, 2.5, 999hz)",
        ),
        (
            "module_preset_dup_pos_and_shorthand_drv",
            "bad = Lib.ReqAcid(900hz, 2.5, drv: 3.5)",
        ),
        (
            "module_preset_shorthand_drv_oob_high",
            "bad = Lib.ReqAcid(900hz, drv: 99.0)",
        ),
        (
            "stage_index_out_of_bounds_lpf_hash9",
            "bad = FilteredSaw { lpf#9.cutoff: 900hz }",
        ),
        (
            "stage_index_zero_lpf_hash0",
            "bad = FilteredSaw { lpf#0.cutoff: 900hz }",
        ),
        (
            "stage_index_hash2_cutoff_oob_high",
            "bad = FilteredSaw { lpf#2.cutoff: 999khz }",
        ),
        (
            "stage_index_hash1_wrong_unit_ms",
            "bad = FilteredSaw(lpf#1.cutoff: 20ms)",
        ),
    ] {
        assert_has_error(lbl, &format!("{hdr}{bad_stmt}\nbad [C2]\n"));
    }

    let ctx = concat!(
        "bpm: 120\n",
        "r_trk = Saw(gain: -9db).reverb(mode: #spring, mix: 0.4, wid: 0.8)\n",
        "m_trk = Saw(gain: -9db).mid_side(wid: 1.2)\n",
        "s_trk = Saw(gain: -9db).width(1.4)\n",
    );
    for (lbl, bad_sec) in [
        ("sec_non_eq_reverb_wid_oob_high", "r_trk.reverb.wid -> 2.5"),
        (
            "sec_non_eq_reverb_wid_neg_start",
            "r_trk.reverb.wid -0.5 -> 1.0",
        ),
        (
            "sec_non_eq_midside_wid_oob_neg",
            "m_trk.mid_side.wid 0.5 -> -0.5",
        ),
        (
            "sec_non_eq_imager_wid_oob_high",
            "s_trk.stereo_imager.wid 1.0 -> 3.5",
        ),
    ] {
        assert_has_error(
            lbl,
            &format!(
                r#"{ctx}#m 1bar {{
    r_trk [C3:1bar]
    {bad_sec}
}}
song {{
    #m
}}
"#
            ),
        );
    }

    let valid = concat!(
        "bpm: 120\n",
        "preset ReqAcid(cutoff, drive) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)\n",
        "preset DualPolish(width = 1.0) = Saw(gain: -9db).width(width).reverb(0.4, wid: width * 0.5)\n",
        "wob = Lfo(rate: 2hz, shape: #sine)\n",
        "a1 = ReqAcid(1.2khz, drv: 4.5).reverb(mode: #spring, pre_delay: 0ms, wid: 0.0)\n",
        "a2 = DualPolish(wid: 2.0).reverb(mode: #shimmer, pre_delay: 200ms, wid: 2.0).mid_side(wid: 2.0)\n",
        "wob * 0.5 -> a2.reverb.wid\n",
        r#"#m 1bar {
    a1 [C2:1bar]
    a2 [G3:1bar]
}
song {
    #m
}
"#,
    );
    assert!(!compile_clean_str(valid).nodes.is_empty());
}

#[test]
fn r59_f03_track_clone_three_wid_stages_and_lfo_wid_modulation_cables() {
    let hdr = concat!(
        r#"bpm: 120
seed: 97
mastering: #raw
automix: off
"#,
        "preset polish(width = 1.0) = .chorus(0.25, mix: 0.35).width(width)\n",
        "preset SpatialChain = Saw(gain: -9db).polish(1.2).reverb(0.4, wid: 0.3).mid_side(wid: 1.4)\n",
    );
    let bare_hdr = r#"bpm: 120
seed: 97
mastering: #raw
automix: off
"#;
    let tail_a = r#"#m 1bar {
    a [C2:1bar]
}
song {
    #m
}
"#;
    let spatial_ref = format!(
        r#"{bare_hdr}a = Saw(gain: -9db).chorus(0.25, mix: 0.35).width(1.85).reverb(0.4, width: 0.9).mid_side(width: 0.25)
{tail_a}"#
    );

    assert_pcm_equiv(
        "spatial_chain_call_kwargs_three_wid_stages",
        &format!(
            "{hdr}a = SpatialChain(stereo_imager.wid: 1.85, reverb.wid: 0.9, mid_side.wid: 0.25)\n{tail_a}"
        ),
        &spatial_ref,
    );
    assert_pcm_equiv(
        "spatial_chain_track_clone_three_wid_stages",
        &format!(
            "{hdr}s0 = SpatialChain()\na = s0 {{ stereo_imager.wid: 1.85, reverb.wid: 0.9, mid_side.wid: 0.25 }}\n{tail_a}"
        ),
        &spatial_ref,
    );

    let mod_src = format!(
        r#"{bare_hdr}wob = Lfo(rate: 4hz, shape: #sine)
a = Saw(gain: -9db).chorus(0.25, mix: 0.4).reverb(mix: 0.85, wid: 1.0).mid_side(wid: 1.0)
wob * 0.95 -> a.reverb.wid
wob * 0.5 -> a.mid_side.wid
{tail_a}"#
    );
    let mod_graph = compile_clean_str(&mod_src);
    let (ser_graph, _) = tonalang::compile_to_serialized_graph(&mod_graph);
    let width_wire_count = ser_graph
        .wires
        .iter()
        .filter(|w| w.target_port == "width")
        .count();
    let has_reverb_width_cable = mod_graph.connections.iter().any(|c| {
        c.is_modulation
            && c.target_id.contains("reverb")
            && c.target_param.as_deref() == Some("width")
    });
    let has_mid_side_width_cable = mod_graph.connections.iter().any(|c| {
        c.is_modulation
            && c.target_id.contains("mid_side")
            && c.target_param.as_deref() == Some("width")
    });
    assert!(
        has_reverb_width_cable && width_wire_count >= 2,
        "Expected modulation cable to `reverb` port `width`, got connections: {:?}, wires: {:?}",
        mod_graph.connections,
        ser_graph.wires
    );
    assert!(
        has_mid_side_width_cable,
        "Expected modulation cable to `mid_side` port `width`, got connections: {:?}",
        mod_graph.connections
    );

    let unmod_mid_src = format!(
        r#"{bare_hdr}a = Saw(gain: -9db).chorus(0.25, mix: 0.4).reverb(mix: 0.85, wid: 1.0).mid_side(wid: 1.0)
{tail_a}"#
    );
    let mod_pcm = render_stereo(mod_graph, FRAMES_ONE_BEAT);
    let unmod_pcm = render_stereo(compile_clean_str(&unmod_mid_src), FRAMES_ONE_BEAT);
    assert!(
        max_stereo_diff(&mod_pcm, &unmod_pcm) > MIN_MOD_STEREO_DIFF,
        "Expected audible stereo modulation on `.wid` cables, got max_diff={:.6e}",
        max_stereo_diff(&mod_pcm, &unmod_pcm)
    );
}

#[test]
fn r59_f04_fn_scope_db_isolation_and_non_eq_signed_paren_section_ramps() {
    let hdr = r#"bpm: 120
seed: 101
mastering: #raw
automix: off
"#;

    assert_pcm_equiv_frames(
        "fn_local_db_assignment_must_not_clobber_outer_db_const_binding",
        &format!(
            r#"{hdr}g = -18db
fn unused_fn() {{
    g = 0db
    return 1
}}
fn id_fn(g) {{
    return g + 1
}}
_x = id_fn(2)
a = Saw(gain: -6db).gain(-18db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = g -> -6db
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}a = Saw(gain: -6db).gain(-18db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain = -18db -> -6db
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );

    assert_pcm_equiv_frames(
        "non_eq_neg_db_lit_to_named_ident_ramp",
        &format!(
            r#"{hdr}hi_g = 0db
a = Saw(gain: -6db).gain(-12db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain -12db -> hi_g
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
    a.amp.gain -12db -> 0db over 1bar
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );

    assert_pcm_equiv_frames(
        "non_eq_signed_neg_g_to_pos_g_ramp",
        &format!(
            r#"{hdr}g = 6db
a = Saw(gain: -9db).gain(-6db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain -g -> g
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
    a.amp.gain -6db -> 6db over 1bar
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );

    assert_pcm_equiv_frames(
        "non_eq_paren_expr_to_named_ident_cutoff_ramp",
        &format!(
            r#"{hdr}lo_f = 300hz
hi_f = 3.2khz
a = Saw(gain: -6db).lpf(600hz, res: 0.35)
#m 1bar {{
    a [C3:1bar]
    a.lpf.cutoff (lo_f * 2) -> hi_f
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}a = Saw(gain: -6db).lpf(600hz, res: 0.35)
#m 1bar {{
    a [C3:1bar]
    a.lpf.cutoff 600hz -> 3.2khz over 1bar
}}
song {{
    #m
}}
"#
        ),
        FRAMES_FOUR_BEATS,
    );
}

#[test]
fn r59_f04_cross_file_use_named_db_constants_ramp_parity() {
    let tmp = tempfile::tempdir().expect("create r59_f04 tempdir");
    let dir = tmp.path();
    let lib_dir = dir.join("lib");
    if let Err(err) = std::fs::create_dir_all(&lib_dir) {
        panic!("Failed to create {}: {err}", lib_dir.display());
    }
    if let Err(err) = std::fs::write(
        lib_dir.join("levels.tona"),
        r#"lo_g = -12db
hi_g = 0db
boost_g = 3db
"#,
    ) {
        panic!("Failed to write levels.tona: {err}");
    }
    let main_src = concat!(
        r#"bpm: 120
seed: 103
mastering: #raw
automix: off
"#,
        "use \"lib/levels.tona\"\n",
        "a = Saw(gain: -9db).gain(-12db)\n",
        r#"#verse 2bars {
    a [C3:2bars]
    a.amp.gain = lo_g -> hi_g -> boost_g
}
"#,
        r#"song {
    #verse
}
"#,
    );
    let main_path = dir.join("main.tona");
    if let Err(err) = std::fs::write(&main_path, main_src) {
        panic!("Failed to write main.tona: {err}");
    }
    let imp_res = compile_file(&main_path);
    if let Err(err) = std::fs::remove_dir_all(dir) {
        panic!("Failed to remove scratch dir {}: {err}", dir.display());
    }
    let issues: Vec<String> = imp_res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("[{}] {}", d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected clean cross-file compile, got: {issues:?}"
    );
    let Some(imp_graph) = imp_res.graph else {
        panic!("Expected CompiledGraph for cross-file main.tona");
    };
    let ref_src = concat!(
        r#"bpm: 120
seed: 103
mastering: #raw
automix: off
"#,
        "a = Saw(gain: -9db).gain(-12db)\n",
        r#"#verse 2bars {
    a [C3:2bars]
    a.amp.gain = -12db -> 0db -> 3db
}
"#,
        r#"song {
    #verse
}
"#,
    );
    let imp_pcm = render_stereo(imp_graph, FRAMES_EIGHT_BEATS);
    let ref_pcm = render_stereo(compile_clean_str(ref_src), FRAMES_EIGHT_BEATS);
    let diff = max_stereo_diff(&imp_pcm, &ref_pcm);
    assert!(
        diff <= PCM_EQUIV_TOL,
        "Cross-file `use \"lib/levels.tona\"` named dB ramp diverged: max_diff={diff:.6e}"
    );
}

#[test]
fn r59_f03_cloned_template_with_mix_block_qhr_hot_reload_stays_audible_and_click_free() {
    const MAX_QHR_SEAM_DELTA: f32 = 0.25;
    let v1 = concat!(
        r#"bpm: 126
root: D2
scale: #minor
seed: 83
harmony [Dm9:1bar | BbMaj7:1bar]
"#,
        "preset AcidVoice(cutoff = 900hz, drive = 2.5) = Saw(cutoff: cutoff, gain: -9db).overdrive(drive: drive)\n",
        "preset polish(w = 1.35) = .chorus(0.25, mix: 0.35).wid(w)\n",
        "kick = Drum(#kick, punch: 0.85)\n",
        "acid = AcidVoice(950hz, drv: 3.2).gain(-4db)\n",
        "pad = Pulse(voices: 4, width: 0.32, gain: -9db).hpf(180hz).polish(1.4).reverb(0.25, wid: 0.85).gain(-3db)\n",
        "pad_w = pad { width: 1.65, haas_ms: 5ms, reverb.wid: 0.95 }\n",
        "space = Bus().reverb(mix: 0.3, wid: 0.9)\n",
        "kick.duck(acid, pad_w, amount: 0.7, release: 80ms)\n",
        r#"mix {
    kick -1.5db
    acid -3db
    pad_w -6db space: -8db
}
"#,
        r#"#drop 2bars {
    kick [X _ _ _  X _ _ _]
    acid.follow(harmony, [1 _ 1 _  5 _ 1 _])
    pad_w [Dm9:1bar | BbMaj7:1bar].voice_lead()
}
song {
    #drop
}
"#,
    );
    let v2 = v1
        .replace("drv: 3.2", "drv: 4.5")
        .replace("width: 1.65", "width: 1.85");
    let g1 = compile_clean_str(v1);
    let g2 = compile_clean_str(&v2);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g1, false);
    rt.play();
    let b1 = rt.process_block(FRAMES_ONE_BEAT);
    rt.load_graph(g2, true);
    let b2 = rt.process_block(FRAMES_ONE_BEAT);
    let seam = (b2.0[0] - b1.0[FRAMES_ONE_BEAT - 1])
        .abs()
        .max((b2.1[0] - b1.1[FRAMES_ONE_BEAT - 1]).abs());
    assert!(stereo_rms(&b1) > MIN_AUDIBLE_RMS, "QHR block 1 was silent");
    assert!(stereo_rms(&b2) > MIN_AUDIBLE_RMS, "QHR block 2 was silent");
    assert!(seam <= MAX_QHR_SEAM_DELTA, "QHR seam click: {seam:.4}");
}
