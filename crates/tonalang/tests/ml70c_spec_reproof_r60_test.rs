//! `ML.70c` Round-60 Gate R regression suite covering `R60-F01`, `R60-F02`, `R60-F03`,
//! `R60-F05`, and `R60-F06`:
//! - `R60-F01`: Rest-sequenced cloned tracks preserve companion `{track}_filter`, secondary
//!   `carrier`/`sidechain` cables, and terminal wires; un-sequenced clone templates sever only
//!   their terminal wire; and external `-> track.drive` / `-> track.drv` modulation pipes on
//!   `PolySynth` redirect to `{track}_filter.drive` instead of rewriting to `"timbre"`.
//! - `R60-F02`: Named `db` bindings in constructors (`Saw(gain: lvl)`, `lvl + wob * 0.25`) and
//!   `Voice(..., gain: vox_lvl)` plus instrument/FX `preset` `db` formal parameters convert to
//!   linear amplitude with strict outer `__db_unit__*` lexical isolation.
//! - `R60-F03`: `module` bodies isolate parser `db_const_bindings` / `const_value_bindings` /
//!   `non_scalar_bindings`, and `UPPER_SNAKE_CASE` constants work in non-`=` `#section` sweeps.
//! - `R60-F05`: FX-fragment `preset` calls reject duplicate shorthand + canonical kwargs.
//! - `R60-F06`: Named-constant out-of-bounds and wrong-unit arguments emit strict diagnostics
//!   across constructors, chain methods, clone overrides, and `#section` sweeps with zero FPs.

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const DETERMINISM_FRAMES_2048: usize = 2_048;
const FRAMES_EIGHTH_BEAT: usize = 3_000;
const FRAMES_ONE_BEAT: usize = 24_000;
const FRAMES_FOUR_BEATS: usize = 96_000;
const TELEMETRY_STEPS_24: usize = 24;
const PCM_EQUIV_TOL: f32 = 1.0e-5;
const MIN_AUDIBLE_RMS: f32 = 2.0e-4;
const HALF_F32: f32 = 0.5;
const POW_TWO_I32: i32 = 2;
const EXPECTED_CUTOFF_3500_HZ: f64 = 3_500.0;
const EXPECTED_RES_020: f64 = 0.20;
const CUTOFF_TOL_HZ: f64 = 1.0;
const RES_TOL: f64 = 1.0e-3;
const EXPECTED_DRIVE_MID: f32 = 1.60;
const DRIVE_MID_TOL: f32 = 0.14;
const MIN_DRIVE_SWING: f32 = 0.20;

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
    let lhs_pcm = render_stereo(lhs_graph, frames);
    let rhs_pcm = render_stereo(rhs_graph, frames);
    assert!(
        stereo_rms(&lhs_pcm) > MIN_AUDIBLE_RMS,
        "`{label}` rendered silent PCM (rms={:.6e}, ref_rms={:.6e})",
        stereo_rms(&lhs_pcm),
        stereo_rms(&rhs_pcm)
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

#[must_use]
fn read_live_param(rt: &AudioRuntime, node_name: &str, param: &str) -> Option<f32> {
    let nid = rt.name_to_node_id.get(node_name)?;
    let dense = *rt.context.state.node_id_to_dense.get(nid)?;
    rt.context
        .state
        .nodes
        .get(dense)?
        .as_ref()?
        .get_parameter(param)?
        .as_control()
}

fn verify_rest_clone_chains_and_aux_cables() {
    let arch_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "b1 = Bass(cutoff: 300hz + Lfo(3hz, shape: #sine) * 200hz, res: 0.5, filter_env_amount: 0, pitch_drift: 0, gain: -3db)\n",
        "b2 = b1(cutoff: 3.5khz, res: 0.2)\n",
        "b3 = b2(cutoff: 800hz + Lfo(6hz, shape: #sine) * 400hz)\n",
        "#s 1bar { b1 [_] ; b2 [_] ; b3 [C3:1bar] }\n",
        "song { #s }\n",
    );
    let g = compile_clean_str(arch_src);
    assert!(
        g.connections
            .iter()
            .any(|c| c.is_modulation && c.target_id == "b1_filter"),
        "b1_filter must retain inline LFO modulation wire when b1 [_] is sequenced"
    );
    let b2_cut = g
        .nodes
        .get("b2_filter")
        .and_then(|n| n.params.get("cutoff"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("Expected numeric cutoff on b2_filter"));
    let b2_res = g
        .nodes
        .get("b2_filter")
        .and_then(|n| n.params.get("res").or_else(|| n.params.get("resonance")))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("Expected numeric res/resonance on b2_filter"));
    assert!((b2_cut - EXPECTED_CUTOFF_3500_HZ).abs() <= CUTOFF_TOL_HZ);
    assert!((b2_res - EXPECTED_RES_020).abs() <= RES_TOL);
    assert!(g.connections.iter().any(|c| {
        !c.is_modulation
            && c.source_id == "b1_filter"
            && c.target_param.is_none()
            && matches!(c.target_id.as_str(), "out" | "master")
    }));

    let aux_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        r#"car = Saw(sustain: 1.0, gain: 0db)
kick = Drum(#kick, gain: 0db)
"#,
        "vox1 = Saw(sustain: 1.0, gain: 0db).vocoder(carrier: car, bands: 16, mix: 1.0)\n",
        r#"vox2 = vox1(gain: -3db, vocoder.mix: 0.85)
vox3 = vox2(gain: -1db)
"#,
        "pad1 = Saw(sustain: 1.0, gain: -3db).compress(sidechain: kick, ratio: 4, thresh: -18db)\n",
        r#"pad2 = pad1(gain: -5db)
pad3 = pad2(gain: -6db)
"#,
        r#"#s 1bar {
    vox1 [_] ; vox2 [_] ; vox3 [C3:1bar]
    pad1 [_] ; pad2 [_] ; pad3 [E3:1bar]
}
"#,
        "song { #s }\n",
    );
    let g_aux = compile_clean_str(aux_src);
    assert!(g_aux.connections.iter().any(|c| {
        !c.is_modulation
            && c.target_param.as_deref() == Some("carrier")
            && c.target_id.starts_with("vox2_vocoder")
            && c.source_id == "car"
    }));
    assert!(g_aux.connections.iter().any(|c| {
        !c.is_modulation
            && matches!(c.target_param.as_deref(), Some("sidechain" | "sc"))
            && c.target_id.starts_with("pad2_compress")
            && c.source_id == "kick"
    }));
}

#[test]
fn r60_f01_companion_filter_rest_clones_and_external_drive_pipe_regressions() {
    verify_rest_clone_chains_and_aux_cables();

    let ext_drv_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        "lfo = Lfo(3hz, shape: #sine)\n",
        "b = Bass(cutoff: 900hz, res: 0.25, drive: 0.0, filter_env_amount: 0, pitch_drift: 0, gain: -9db)\n",
        "0.6 + lfo * 0.3 -> b.drive\n",
        r#"#s 1bar {
    b [C3:1bar]
}
song {
    #s
}
"#,
    );
    let g_mod = compile_clean_str(ext_drv_src);
    let (sg, ids) = compile_to_serialized_graph(&g_mod);
    let bf_id = ids
        .get("b_filter")
        .copied()
        .unwrap_or_else(|| panic!("Expected companion b_filter node in serialized graph"));
    assert!(
        sg.wires
            .iter()
            .any(|w| w.target_node == bf_id && w.target_port == "drive"),
        "Expected modulation wire onto b_filter.drive"
    );
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g_mod, false);
    rt.play();
    let (mut d_min, mut d_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for _ in 0..TELEMETRY_STEPS_24 {
        assert_eq!(
            rt.process_block(FRAMES_EIGHTH_BEAT).0.len(),
            FRAMES_EIGHTH_BEAT
        );
        if let Some(v) = read_live_param(&rt, "b_filter", "drive") {
            d_min = d_min.min(v);
            d_max = d_max.max(v);
        }
    }
    let d_mid = HALF_F32 * (d_min + d_max);
    assert!(
        d_max - d_min >= MIN_DRIVE_SWING && (d_mid - EXPECTED_DRIVE_MID).abs() <= DRIVE_MID_TOL,
        "Expected b_filter.drive ~1.60+-0.30, got {d_min:.4}..{d_max:.4} (mid={d_mid:.4})"
    );

    let hdr = concat!(
        r#"bpm: 120
seed: 97
mastering: #raw
automix: off
"#,
        "preset polish(width = 1.0) = .chorus(0.25, mix: 0.35).width(width)\n",
        "preset SpatialChain = Saw(gain: -9db).polish(1.2).reverb(0.4, wid: 0.3).mid_side(wid: 1.4)\n",
    );
    let bare = r#"bpm: 120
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
    assert_pcm_equiv(
        "unsequenced_spatial_chain_clone_template_severs_terminal_wire",
        &format!(
            "{hdr}s0 = SpatialChain()\na = s0 {{ stereo_imager.wid: 1.85, reverb.wid: 0.9, mid_side.wid: 0.25 }}\n{tail_a}"
        ),
        &format!(
            r#"{bare}a = Saw(gain: -9db).chorus(0.25, mix: 0.35).width(1.85).reverb(0.4, width: 0.9).mid_side(width: 0.25)
{tail_a}"#
        ),
    );
}

#[test]
fn r60_f02_named_db_bindings_in_constructors_voice_and_preset_formals() {
    let hdr = r#"bpm: 120
seed: 113
mastering: #raw
automix: off
"#;
    let tail_a = r#"#m 1bar {
    a [C3:1bar]
}
song {
    #m
}
"#;

    assert_pcm_equiv(
        "ctor_saw_gain_named_0db",
        &format!(
            r#"{hdr}lvl0 = 0db
a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: lvl0)
{tail_a}"#
        ),
        &format!(
            r#"{hdr}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: 0db)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "ctor_saw_gain_named_minus6db",
        &format!(
            r#"{hdr}lvl = -6db
a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: lvl)
{tail_a}"#
        ),
        &format!(
            r#"{hdr}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -6db)
{tail_a}"#
        ),
    );
    assert_pcm_equiv_frames(
        "ctor_saw_gain_named_db_plus_inline_mod",
        &format!(
            r#"{hdr}lvl = -6db
wob = Lfo(rate: 4hz, shape: #sine)
a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: lvl + wob * 0.25)
{tail_a}"#
        ),
        &format!(
            r#"{hdr}wob = Lfo(rate: 4hz, shape: #sine)
a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -6db + wob * 0.25)
{tail_a}"#
        ),
        FRAMES_ONE_BEAT,
    );

    let vox_tail = r#"#m 1bar {
    vox [C4:1bar]
    "la"
}
song {
    #m
}
"#;
    assert_pcm_equiv_frames(
        "voice_formant_gain_named_minus6db",
        &format!(
            r#"{hdr}vox_lvl = -6db
vox = Voice(voice: #nova, model: #formant, vowel: #a, gain: vox_lvl)
{vox_tail}"#
        ),
        &format!(
            r#"{hdr}vox = Voice(voice: #nova, model: #formant, vowel: #a, gain: -6db)
{vox_tail}"#
        ),
        FRAMES_ONE_BEAT,
    );

    let p_hdr = concat!(
        r#"bpm: 120
seed: 127
mastering: #raw
automix: off
"#,
        "preset WarmSaw(gain = -6db) = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: gain)\n",
        "preset TrimChain(lvl = -6db) = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).gain(lvl)\n",
        "preset polish_trim(lvl = -6db) = .chorus(0.25, mix: 0.35).gain(lvl)\n",
    );
    let bare_p = r#"bpm: 120
seed: 127
mastering: #raw
automix: off
"#;
    assert_pcm_equiv(
        "inst_preset_warmsaw_positional_minus12db",
        &format!(
            r#"{p_hdr}a = WarmSaw(-12db)
{tail_a}"#
        ),
        &format!(
            r#"{bare_p}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -12db)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "fx_preset_polish_trim_default_minus6db",
        &format!(
            r#"{p_hdr}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).polish_trim()
{tail_a}"#
        ),
        &format!(
            r#"{bare_p}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).chorus(0.25, mix: 0.35).gain(-6db)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "outer_db_binding_does_not_poison_unitless_fx_preset_arg",
        &format!(
            r#"{p_hdr}lvl = -12db
a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).polish_trim(0.5)
{tail_a}"#
        ),
        &format!(
            r#"{bare_p}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).chorus(0.25, mix: 0.35).gain(0.5)
{tail_a}"#
        ),
    );
    assert_pcm_equiv(
        "outer_db_binding_does_not_poison_unitless_inst_preset_arg",
        &format!("{p_hdr}lvl = -12db\na = TrimChain(0.5)\n{tail_a}"),
        &format!(
            r#"{bare_p}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).gain(0.5)
{tail_a}"#
        ),
    );
}

#[test]
fn r60_f03_module_db_scope_isolation_and_upper_snake_non_eq_section_ramps() {
    let hdr = r#"bpm: 120
seed: 131
mastering: #raw
automix: off
"#;
    let mod_iso_src = concat!(
        r#"bpm: 120
seed: 131
mastering: #raw
automix: off
"#,
        r#"lo_g = -12db
hi_g = 0db
"#,
        r#"fn local_shadow_helper() {
    hi_g = -24db
    lo_g = 0.5
    return hi_g
}
"#,
        "module InnerLevels {\n    hi_g = -24db\n    lo_g = -30db\n}\n",
        "a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).gain(-12db)\n",
        r#"#verse 1bar {
    a [C3:1bar]
    a.amp.gain = lo_g -> hi_g
}
"#,
        r#"song {
    #verse
}
"#,
    );
    let mod_iso_ref = concat!(
        r#"bpm: 120
seed: 131
mastering: #raw
automix: off
"#,
        "a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).gain(-12db)\n",
        r#"#verse 1bar {
    a [C3:1bar]
    a.amp.gain = -12db -> 0db
}
"#,
        r#"song {
    #verse
}
"#,
    );
    assert_pcm_equiv_frames(
        "module_and_fn_body_do_not_clobber_outer_db_consts",
        mod_iso_src,
        mod_iso_ref,
        FRAMES_FOUR_BEATS,
    );

    assert_pcm_equiv_frames(
        "non_eq_section_sweep_upper_snake_hi_gain_db",
        &format!(
            r#"{hdr}HI_GAIN = 0db
a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).gain(-12db)
#m 1bar {{
    a [C3:1bar]
    a.amp.gain -> HI_GAIN
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}a = Saw(voices: 1, unison: 0, pitch_drift: 0, gain: -9db).gain(-12db)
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
        "non_eq_section_sweep_upper_snake_max_cut_hz",
        &format!(
            r#"{hdr}MAX_CUT = 3.6khz
a = Saw(voices: 1, unison: 0, pitch_drift: 0, cutoff: 450hz, gain: -9db)
#m 1bar {{
    a [C3:1bar]
    a.cutoff -> MAX_CUT
}}
song {{
    #m
}}
"#
        ),
        &format!(
            r#"{hdr}a = Saw(voices: 1, unison: 0, pitch_drift: 0, cutoff: 450hz, gain: -9db)
#m 1bar {{
    a [C3:1bar]
    a.cutoff = 450hz -> 3.6khz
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
fn r60_f05_fx_preset_duplicate_shorthand_and_canonical_kwargs_rejected() {
    let hdr = concat!(
        "bpm: 120\n",
        "preset polish(width = 1.0) = .chorus(0.25, mix: 0.35).width(width)\n",
        "preset dirt(drive = 2.0) = .overdrive(drive: drive)\n",
        "preset hall_fx(damping = 0.4, room_size = 0.5) = .reverb(room: room_size, damp: damping)\n",
        "preset echo_fx(feedback = 0.4) = .delay(time: 120ms, fb: feedback)\n",
    );
    for (label, body) in [
        (
            "dup_wid_width",
            r#"a = Saw().polish(wid: 0.3, width: 1.8)
a [C3]
"#,
        ),
        (
            "dup_drv_drive",
            r#"a = Saw().dirt(drv: 1.5, drive: 7.0)
a [C3]
"#,
        ),
        (
            "dup_damp_damping",
            r#"a = Saw().hall_fx(damp: 0.2, damping: 0.8)
a [C3]
"#,
        ),
        (
            "dup_room_room_size",
            r#"a = Saw().hall_fx(room: 0.3, room_size: 0.8)
a [C3]
"#,
        ),
        (
            "dup_fb_feedback",
            r#"a = Saw().echo_fx(fb: 0.2, feedback: 0.7)
a [C3]
"#,
        ),
        (
            "pos_and_shorthand_wid",
            r#"a = Saw().polish(1.2, wid: 1.6)
a [C3]
"#,
        ),
    ] {
        assert_has_error(label, &format!("{hdr}{body}"));
    }
}

#[test]
fn r60_f06_named_constant_oob_and_unit_mismatch_diagnostics() {
    for (label, src) in [
        (
            "named_const_reverb_wid_above_max",
            r#"bpm: 120
bad_w = 5.0
a = Saw().reverb(wid: bad_w)
a [C3]
"#,
        ),
        (
            "named_const_reverb_wid_negative",
            r#"bpm: 120
bad_w = -0.5
a = Saw().reverb(wid: bad_w)
a [C3]
"#,
        ),
        (
            "named_const_saw_cutoff_above_max",
            r#"bpm: 120
bad_f = 50khz
a = Saw(cutoff: bad_f)
a [C3]
"#,
        ),
        (
            "named_const_overdrive_drv_above_max",
            r#"bpm: 120
bad_d = 25.0
a = Saw().overdrive(drv: bad_d)
a [C3]
"#,
        ),
        (
            "named_const_wrong_unit_hz_on_reverb_wid",
            r#"bpm: 120
bad_u = 500hz
a = Saw().reverb(wid: bad_u)
a [C3]
"#,
        ),
        (
            "named_const_clone_override_reverb_wid_oob",
            r#"bpm: 120
s0 = Saw().reverb(wid: 0.8)
bad_w = 4.5
a = s0 { reverb.wid: bad_w }
a [C3]
"#,
        ),
        (
            "named_const_section_sweep_reverb_wid_oob",
            r#"bpm: 120
bad_w = 4.5
a = Saw().reverb(wid: 0.8)
#m 1bar {
    a [C3:1bar]
    a.reverb.wid = 0.5 -> bad_w
}
song {
    #m
}
"#,
        ),
    ] {
        assert_has_error(label, src);
    }

    let valid_src = concat!(
        r#"bpm: 120
mastering: #raw
automix: off
"#,
        r#"ok_w0 = 0.0
ok_w2 = 2.0
ok_f = 18khz
ok_d = 9.5
bad_outer = 5.0
"#,
        "preset safe_space(bad_outer = 1.0) = .reverb(wid: bad_outer)\n",
        "a = Saw(cutoff: ok_f, gain: -9db).overdrive(drv: ok_d).reverb(mode: #spring, wid: ok_w0)\n",
        "b = Saw(cutoff: 20hz, gain: -9db).safe_space(ok_w2)\n",
        r#"#m 1bar {
    a [C2:1bar]
    b [C3:1bar]
    a.reverb.wid = ok_w0 -> ok_w2
}
"#,
        r#"song {
    #m
}
"#,
    );
    let _g = compile_clean_str(valid_src);
}

#[test]
fn ml72_polysynth_preset_cutoff_override_preserves_filter_env_without_spurious_ladder() {
    const EXPECTED_CUT_530_HZ: f64 = 530.0;
    const EXPECTED_CUT_640_HZ: f64 = 640.0;
    const EXPECTED_CUT_260_HZ: f64 = 260.0;
    const EXPECTED_CUT_800_HZ: f64 = 800.0;
    const EXPECTED_CUT_900_HZ: f64 = 900.0;
    const EXPECTED_CUT_4000_HZ: f64 = 4_000.0;
    const EXPECTED_CUT_520_HZ: f64 = 520.0;
    const EXPECTED_RES_090: f64 = 0.90;

    let src = concat!(
        "use \"stdlib/instruments/plucks.tona\"\n",
        r#"bpm: 120
seed: 42
mastering: #raw
automix: off
"#,
        "SHARED_CUT = 640hz\n",
        "preset MonoSub = Synth(cutoff: 280hz, res: 0.4, filter_env_amount: 18)\n",
        "preset KickSamp = Sample(\"kick.wav\")\n",
        "preset WtPad = Wavetable(morph: 0.3)\n",
        "p = StaccatoLadderPluck(cutoff: 530hz, res: 0.9, drive: 0.14)\n",
        "bus_pad = StaccatoLadderPluck { cutoff: SHARED_CUT }\n",
        "m = MonoSub(cutoff: 520hz, res: 0.65)\n",
        "s = Sample(\"kick.wav\", cutoff: 800hz)\n",
        "s2 = KickSamp(cutoff: 800hz)\n",
        "p2 = StaccatoLadderPluck(lpf: 4khz)\n",
        "w = WtPad(cutoff: 900hz, res: 0.4)\n",
        "#s 1bar {\n",
        r#"    p [B4]
    bus_pad [D4]
    m [B2]
    s [C3]
    s2 [C3]
    p2 [F#4]
    w [B3]
"#,
        r#"}
song {
    #s
}
"#,
    );
    let g = compile_clean_str(src);

    for native_id in ["p_filter", "bus_pad_filter", "m_filter"] {
        assert!(
            !g.nodes.contains_key(native_id),
            "Native-filter synth preset override must NOT splice spurious `{native_id}`"
        );
    }
    let p_node = g.nodes.get("p").unwrap_or_else(|| panic!("Missing `p`"));
    let p_cut = p_node
        .params
        .get("cutoff")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("Missing `p.cutoff`"));
    let p_res = p_node
        .params
        .get("res")
        .or_else(|| p_node.params.get("resonance"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("Missing `p.res`"));
    assert!((p_cut - EXPECTED_CUT_530_HZ).abs() <= CUTOFF_TOL_HZ);
    assert!((p_res - EXPECTED_RES_090).abs() <= RES_TOL);

    let bp_cut = g
        .nodes
        .get("bus_pad")
        .and_then(|n| n.params.get("cutoff"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("Missing `bus_pad.cutoff`"));
    assert!((bp_cut - EXPECTED_CUT_640_HZ).abs() <= CUTOFF_TOL_HZ);

    let m_cut = g
        .nodes
        .get("m")
        .and_then(|n| n.params.get("cutoff"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("Missing `m.cutoff`"));
    assert!((m_cut - EXPECTED_CUT_520_HZ).abs() <= CUTOFF_TOL_HZ);

    for (flt_id, expected_hz) in [
        ("s_filter", EXPECTED_CUT_800_HZ),
        ("s2_filter", EXPECTED_CUT_800_HZ),
        ("p2_filter", EXPECTED_CUT_4000_HZ),
        ("w_filter", EXPECTED_CUT_900_HZ),
    ] {
        let flt = g
            .nodes
            .get(flt_id)
            .unwrap_or_else(|| panic!("Expected companion `{flt_id}` node"));
        assert_eq!(flt.module_type, "LadderFilter");
        let cut = flt
            .params
            .get("cutoff")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_else(|| panic!("Missing `{flt_id}.cutoff`"));
        assert!(
            (cut - expected_hz).abs() <= CUTOFF_TOL_HZ,
            "`{flt_id}.cutoff` expected {expected_hz}, got {cut}"
        );
    }
    let p2_native_cut = g
        .nodes
        .get("p2")
        .and_then(|n| n.params.get("cutoff"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("`p2` native PolySynth cutoff must remain intact under `lpf:`"));
    assert!((p2_native_cut - EXPECTED_CUT_260_HZ).abs() <= CUTOFF_TOL_HZ);

    let preset_pcm_src = concat!(
        "use \"stdlib/instruments/plucks.tona\"\n",
        r#"bpm: 134
seed: 7
mastering: #raw
automix: off
"#,
        "p = StaccatoLadderPluck(voices: 6, cutoff: 530hz, filter_env_amount: 34, pitch_drift: 0, gain: 0.8)\n",
        r#"#s 1bar {
    p [B4 A4 B4 F#4 D4 F#4 B3 _]
}
song {
    #s
}
"#,
    );
    let inline_pcm_src = concat!(
        r#"bpm: 134
seed: 7
mastering: #raw
automix: off
"#,
        "p = PolySynth(voices: 6, waveform: #triangle, waveform_secondary: #saw, osc_mix: 0.28, unison: 0, osc_detune: 0.004, pitch_drift: 0, slop: 0.24, spread: 0, filter_type: #ladder24, cutoff: 530hz, res: 0.9, filter_env_amount: 34, filter_attack: 1.2ms, filter_decay: 48ms, filter_sustain: 0, filter_release: 32ms, filter_decay_curve: -0.58, filter_keytrack: 0.85, pitch_env_amount: 0.55, pitch_attack: 0.4ms, pitch_decay: 8ms, pitch_sustain: 0, pitch_release: 8ms, attack: 1.8ms, decay: 96ms, sustain: 0, release: 32ms, decay_curve: -0.45, drive: 0.14, vel_to_amp: 0.84, vel_to_cutoff: 0, vel_to_filter_env: 0.24, keyboard_pan: 0, gain: 0.8).reverb(#plate, decay: 0.85s, damp: 0.54, er_level: 0.3, mix: 0.06)\n",
        r#"#s 1bar {
    p [B4 A4 B4 F#4 D4 F#4 B3 _]
}
song {
    #s
}
"#,
    );
    assert_pcm_equiv_frames(
        "staccato_ladder_pluck_cutoff_override_matches_inline_polysynth",
        preset_pcm_src,
        inline_pcm_src,
        FRAMES_ONE_BEAT,
    );
}
