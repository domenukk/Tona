//! `ML.70c` Round-21 Gate R regression suite covering `R21-F01` .. `R21-F04`:
//! - `R21-F01`: Single-voice `Drum(#voice)` target-only `decay` ramps (`kick.decay -> 0.40s`)
//!   resolve implicit `from` in SI seconds (`1.00s` / `rt = 0.50`) with zero beat-0 jump.
//! - `R21-F02`: Dotted sub-pad constructor kwargs (`Drum(kick.decay: 300ms, snare.decay: 1.4s)`)
//!   parse as named arguments, and kit-wide `Drum(decay: 600ms, snare.decay: 1.2s)` broadcasts
//!   kit `decay` across pads `0..16` before applying dotted per-pad overrides deterministically.
//! - `R21-F03`: `DrumPadBank::default()` copies `DEFAULT_PADS[idx].decay` so `DrumMachineNode::new()`
//!   matches `DrumMachineState::default()` on `PAD_IDX_TAMBOURINE` (`0.45` = `0.90s` SI).
//! - `R21-F04`: Partial `op*_level` overrides on `Fm` `DualPair` (`algo: 3`) preserve the explicit
//!   operator level while still activating the non-overridden companion modulator across build,
//!   live parameter updates, and `hot_reload_quantized`.

use audio_engine::{
    constants::DRUM_PAD_COUNT,
    data_model::NodeState,
    dsp::DEFAULT_PADS,
    graph::{DataValue, GraphNode},
    modules::drum_machine::{DrumMachineNode, DrumMachineState, PAD_IDX_TAMBOURINE},
};
use tonalang::{
    audio_engine_bridge::resolve_canonical_module,
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const BLOCK_64: usize = 64;
const HOT_RELOAD_SETTLE_BLOCKS: usize = 4;
const FRAMES_HALF_SEC: usize = 24_000;
const FRAMES_ONE_SEC: usize = 48_000;
const FRAMES_TWO_SEC: usize = 96_000;
const TAIL_BLOCKS_16: usize = 16;
const SEED_TRIALS: usize = 8;

const BEAT_0: f64 = 0.0;
const BEAT_2: f64 = 2.0;
const BEAT_4: f64 = 4.0;
const BEAT_8: f64 = 8.0;

const PARAM_TOL: f32 = 1.0e-4;
const PARAM_TOL_F64: f64 = 1.0e-4;
const RAMP_TOL: f32 = 2.5e-2;
const RAMP_TOL_F64: f64 = 2.5e-2;
const MAX_BEAT0_JUMP_NORM: f32 = 2.0e-2;

const KICK_DEF_SI: f64 = 1.00;
const KICK_S1_MID_SI: f64 = 0.70;
const KICK_S1_END_SI: f64 = 0.40;
const KICK_S2_END_SI: f64 = 1.60;
const KICK_DEF_RT: f32 = 0.50;
const KICK_S1_MID_RT: f32 = 0.35;
const KICK_S1_END_RT: f32 = 0.20;
const KICK_S2_MID_RT: f32 = 0.50;
const KICK_S2_END_RT: f32 = 0.80;

const CTOR_KICK_SI: f64 = 0.30;
const CTOR_KICK_RT: f32 = 0.15;
const CTOR_SNARE_SI: f64 = 1.40;
const CTOR_SNARE_RT: f32 = 0.70;
const KIT_WIDE_SI: f64 = 0.60;
const KIT_WIDE_RT: f32 = 0.30;
const KIT_SNARE_OVR_SI: f64 = 1.20;
const KIT_SNARE_OVR_RT: f32 = 0.60;

const TAMBOURINE_DEF_NORM: f32 = 0.45;
const TAMBOURINE_DEF_SI: f64 = 0.90;
const TAMBOURINE_TARGET_SI: f64 = 0.50;
const TAMBOURINE_TARGET_RT: f32 = 0.25;

const FM_ALGO_DUAL_PAIR: f32 = 3.0;
const FM_LIVE_INDEX: f32 = 3.1;
const FM_ACTIVE_MOD_LEVEL: f32 = 1.0;
const FM_PARTIAL_OVR_LEVEL: f32 = 0.25;
const QUANTIZE_IMMEDIATE: f64 = 0.0;

#[derive(Debug, Clone, Copy)]
struct TwoBarDecaySample {
    init_rt: f32,
    b0_64: f32,
    b2_rt: f32,
    b4_rt: f32,
    b6_rt: f32,
    b8_rt: f32,
    max_jump: f32,
}

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} [{}]: {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings, got: {issues:?}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

#[must_use]
fn param_si_at(graph: &CompiledGraph, target: &str, param: &str, beat: f64) -> f64 {
    graph.param_at_beat(target, param, beat).unwrap_or(f64::NAN)
}

#[must_use]
fn find_runtime_node_by_module(rt: &AudioRuntime, canonical_mod: &str) -> String {
    let graph = rt
        .current_graph
        .as_ref()
        .unwrap_or_else(|| panic!("Expected loaded graph"));
    graph
        .nodes
        .iter()
        .find(|(_, cfg)| {
            resolve_canonical_module(&cfg.module_type).eq_ignore_ascii_case(canonical_mod)
        })
        .map_or_else(
            || panic!("Missing runtime node for module `{canonical_mod}`"),
            |(id, _)| id.clone(),
        )
}

#[must_use]
fn read_runtime_node_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let id = rt
        .name_to_node_id
        .get(node_name)
        .copied()
        .or_else(|| {
            rt.name_to_node_id
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(node_name))
                .map(|(_, &nid)| nid)
        })
        .unwrap_or_else(|| panic!("Missing node id for `{node_name}`"));
    let dense = *rt
        .context
        .state
        .node_id_to_dense
        .get(&id)
        .unwrap_or_else(|| panic!("Missing dense slot for `{node_name}`"));
    let node = rt
        .context
        .state
        .nodes
        .get(dense)
        .and_then(Option::as_ref)
        .unwrap_or_else(|| panic!("Missing live node for `{node_name}`"));
    node.get_parameter(param)
        .and_then(|val| val.as_control())
        .unwrap_or(f32::NAN)
}

#[must_use]
fn sample_two_bar_pad0_decay(graph: CompiledGraph) -> TwoBarDecaySample {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let drum_id = find_runtime_node_by_module(&rt, "DrumMachine");
    let init_rt = read_runtime_node_param(&rt, &drum_id, "pad0_decay");
    let mut prev = init_rt;
    let mut max_jump = 0.0_f32;
    let (mut b0_64, mut b2_rt, mut b4_rt, mut b6_rt) = (f32::NAN, f32::NAN, f32::NAN, f32::NAN);
    for blk in 0..((FRAMES_TWO_SEC * 2) / BLOCK_64) {
        let (_left, _right) = rt.process_block(BLOCK_64);
        let cur = read_runtime_node_param(&rt, &drum_id, "pad0_decay");
        max_jump = max_jump.max((cur - prev).abs());
        prev = cur;
        match (blk + 1) * BLOCK_64 {
            BLOCK_64 => b0_64 = cur,
            FRAMES_ONE_SEC => b2_rt = cur,
            FRAMES_TWO_SEC => b4_rt = cur,
            n if n == FRAMES_TWO_SEC + FRAMES_ONE_SEC => b6_rt = cur,
            _ => {}
        }
    }
    let (_tail_l, _tail_r) = rt.process_block(BLOCK_64 * TAIL_BLOCKS_16);
    let b8_rt = read_runtime_node_param(&rt, &drum_id, "pad0_decay");
    TwoBarDecaySample {
        init_rt,
        b0_64,
        b2_rt,
        b4_rt,
        b6_rt,
        b8_rt,
        max_jump,
    }
}

#[test]
fn r21_f01_single_voice_drum_target_only_decay_ramp_no_beat0_jump() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        kick = Drum(#kick)\n\
        #s1 1bar {\n\
            kick.decay -> 0.40s over 1bar #lin\n\
            kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n\
        }\n\
        #s2 1bar {\n\
            kick.decay -> 1.60s over 1bar #lin\n\
            kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n\
        }\n\
        song {\n    #s1\n    #s2\n}\n";
    let graph = compile_clean_graph(src);
    let (q0, q2, q4, q8) = (
        param_si_at(&graph, "kick", "decay", BEAT_0),
        param_si_at(&graph, "kick", "decay", BEAT_2),
        param_si_at(&graph, "kick", "decay", BEAT_4),
        param_si_at(&graph, "kick", "decay", BEAT_8),
    );
    assert!(
        (q0 - KICK_DEF_SI).abs() < PARAM_TOL_F64
            && (q2 - KICK_S1_MID_SI).abs() < RAMP_TOL_F64
            && (q4 - KICK_S1_END_SI).abs() < RAMP_TOL_F64
            && (q8 - KICK_S2_END_SI).abs() < PARAM_TOL_F64,
        "Expected kick.decay SI trajectory (1.0 -> 0.70 -> 0.40 -> 1.60), got ({q0}, {q2}, {q4}, {q8})"
    );

    let s = sample_two_bar_pad0_decay(graph);
    assert!(
        (s.init_rt - KICK_DEF_RT).abs() < PARAM_TOL
            && (s.b0_64 - KICK_DEF_RT).abs() < RAMP_TOL
            && (s.b2_rt - KICK_S1_MID_RT).abs() < RAMP_TOL
            && (s.b4_rt - KICK_S1_END_RT).abs() < RAMP_TOL
            && (s.b6_rt - KICK_S2_MID_RT).abs() < RAMP_TOL
            && (s.b8_rt - KICK_S2_END_RT).abs() < RAMP_TOL
            && s.max_jump < MAX_BEAT0_JUMP_NORM,
        "Expected smooth pad0_decay (0.50 -> 0.35 -> 0.20 -> 0.50 -> 0.80, max_jump < {MAX_BEAT0_JUMP_NORM}), got {s:?}"
    );
}

#[test]
fn r21_f02_drum_dotted_subpad_ctor_args_and_kit_wide_decay_broadcast() {
    let subpad_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(kick.decay: 300ms, snare.decay: 1.4s, gain: 0db)\n\
        #s1 1bar {\n    drums [kick:4 snare:4 kick:4 snare:4]\n}\n\
        song {\n    #s1\n}\n";
    let g_sub = compile_clean_graph(subpad_src);
    let q_kick = param_si_at(&g_sub, "drums.kick", "decay", BEAT_0);
    let q_snare = param_si_at(&g_sub, "drums.snare", "decay", BEAT_0);
    let mut rt_sub = AudioRuntime::new(SR_48K);
    rt_sub.load_graph(g_sub, false);
    let rt_kick = read_runtime_node_param(&rt_sub, "drums", "pad0_decay");
    let rt_snare = read_runtime_node_param(&rt_sub, "drums", "pad1_decay");
    assert!(
        (q_kick - CTOR_KICK_SI).abs() < PARAM_TOL_F64
            && (q_snare - CTOR_SNARE_SI).abs() < PARAM_TOL_F64
            && (rt_kick - CTOR_KICK_RT).abs() < PARAM_TOL
            && (rt_snare - CTOR_SNARE_RT).abs() < PARAM_TOL,
        "Expected kick=(0.30s, rt=0.15) and snare=(1.40s, rt=0.70), got q=({q_kick}, {q_snare}), rt=({rt_kick}, {rt_snare})"
    );

    let kit_variants = [
        "bpm: 120\nmastering: #raw\nautomix: off\n\
            drums = Drum(decay: 600ms, snare.decay: 1.2s)\n\
            #s1 1bar {\n    drums [kick:4 snare:4 hat_c:4 snare:4]\n}\n\
            song {\n    #s1\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
            drums = Drum(snare.decay: 1.2s, decay: 600ms)\n\
            #s1 1bar {\n    drums [kick:4 snare:4 hat_c:4 snare:4]\n}\n\
            song {\n    #s1\n}\n",
    ];
    for trial in 0..SEED_TRIALS {
        let g_kit = compile_clean_graph(kit_variants[trial % kit_variants.len()]);
        let qk = param_si_at(&g_kit, "drums.kick", "decay", BEAT_0);
        let qs = param_si_at(&g_kit, "drums.snare", "decay", BEAT_0);
        let qh = param_si_at(&g_kit, "drums.hat", "decay", BEAT_0);
        assert!(
            (qk - KIT_WIDE_SI).abs() < PARAM_TOL_F64
                && (qs - KIT_SNARE_OVR_SI).abs() < PARAM_TOL_F64
                && (qh - KIT_WIDE_SI).abs() < PARAM_TOL_F64,
            "Trial {trial}: expected SI (kick=0.60, snare=1.20, hat=0.60), got ({qk}, {qs}, {qh})"
        );
        let mut rt_kit = AudioRuntime::new(SR_48K);
        rt_kit.load_graph(g_kit, false);
        for pad_idx in 0..DRUM_PAD_COUNT {
            let expected_rt = if pad_idx == 1 {
                KIT_SNARE_OVR_RT
            } else {
                KIT_WIDE_RT
            };
            let actual_rt =
                read_runtime_node_param(&rt_kit, "drums", &format!("pad{pad_idx}_decay"));
            assert!(
                (actual_rt - expected_rt).abs() < PARAM_TOL,
                "Trial {trial} pad{pad_idx}_decay: expected {expected_rt}, got {actual_rt}"
            );
        }
    }

    assert!(has_error_diagnostic(
        "drums = Drum(bogus.decay: 300ms)\n#s 1bar { drums [x] }\nsong { #s }"
    ));
    assert!(has_error_diagnostic(
        "drums = Drum(kick.bogus: 300ms)\n#s 1bar { drums [x] }\nsong { #s }"
    ));
}

#[test]
fn r21_f03_drum_pad_bank_default_matches_default_pads_tambourine_decay() {
    let fresh_node = DrumMachineNode::new();
    let default_state = DrumMachineState::default();
    assert_eq!(
        fresh_node.get_parameter("pad14_decay"),
        default_state.get_parameter("pad14_decay")
    );
    assert_eq!(
        fresh_node.get_parameter("pad14_decay"),
        Some(DataValue::Control(TAMBOURINE_DEF_NORM))
    );
    assert!((DEFAULT_PADS[PAD_IDX_TAMBOURINE].decay - TAMBOURINE_DEF_NORM).abs() < PARAM_TOL);
    for idx in 0..DRUM_PAD_COUNT {
        let key = format!("pad{idx}_decay");
        assert_eq!(
            fresh_node.get_parameter(&key),
            default_state.get_parameter(&key)
        );
    }

    let tamb_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        tamb = Drum(#tambourine)\n\
        #s1 1bar {\n\
            tamb.decay -> 0.50s over 1bar #lin\n\
            tamb [x _ x _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let g_tamb = compile_clean_graph(tamb_src);
    let q0 = param_si_at(&g_tamb, "tamb", "decay", BEAT_0);
    let q4 = param_si_at(&g_tamb, "tamb", "decay", BEAT_4);
    assert!(
        (q0 - TAMBOURINE_DEF_SI).abs() < PARAM_TOL_F64
            && (q4 - TAMBOURINE_TARGET_SI).abs() < PARAM_TOL_F64,
        "Expected tamb.decay SI (0.90 -> 0.50), got ({q0}, {q4})"
    );

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g_tamb, false);
    rt.play();
    let init_tamb = read_runtime_node_param(&rt, "tamb", "pad14_decay");
    let (_b0_l, _b0_r) = rt.process_block(BLOCK_64);
    let b0_tamb = read_runtime_node_param(&rt, "tamb", "pad14_decay");
    let (_rem_l, _rem_r) = rt.process_block(FRAMES_TWO_SEC + BLOCK_64 * TAIL_BLOCKS_16);
    let end_tamb = read_runtime_node_param(&rt, "tamb", "pad14_decay");
    assert!(
        (init_tamb - TAMBOURINE_DEF_NORM).abs() < PARAM_TOL
            && (b0_tamb - init_tamb).abs() < MAX_BEAT0_JUMP_NORM
            && (end_tamb - TAMBOURINE_TARGET_RT).abs() < RAMP_TOL,
        "Expected pad14_decay (0.45 -> 0.25 with 0 beat-0 jump), got init={init_tamb}, b0={b0_tamb}, end={end_tamb}"
    );
}

#[test]
fn r21_f04_fm_dual_pair_partial_operator_override_activates_other_modulator() {
    let ovr_op4_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm = Fm(algo: 3, index: 2.4, op4_level: 0.25, sustain: 1.0)\n\
        #s1 1bar {\n    fm [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let ovr_op4_reload_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm = Fm(algo: 3, index: 3.0, op4_level: 0.25, sustain: 1.0)\n\
        #s1 1bar {\n    fm [E3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let ovr_op2_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm = Fm(algo: 3, index: 2.4, op2_level: 0.25, sustain: 1.0)\n\
        #s1 1bar {\n    fm [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";

    let g_op4 = compile_clean_graph(ovr_op4_src);
    let g_op4_reload = compile_clean_graph(ovr_op4_reload_src);
    let g_op2 = compile_clean_graph(ovr_op2_src);

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g_op4, false);
    rt.play();
    let (build_op2, build_op4) = (
        read_runtime_node_param(&rt, "fm", "op2_level"),
        read_runtime_node_param(&rt, "fm", "op4_level"),
    );
    rt.update_parameter_live("fm", "index", FM_LIVE_INDEX);
    rt.update_parameter_live("fm", "algo", FM_ALGO_DUAL_PAIR);
    let (live_op2, live_op4) = (
        read_runtime_node_param(&rt, "fm", "op2_level"),
        read_runtime_node_param(&rt, "fm", "op4_level"),
    );
    let (_half_l, _half_r) = rt.process_block(FRAMES_HALF_SEC);
    rt.hot_reload_quantized(g_op4_reload, QUANTIZE_IMMEDIATE);
    let (_hr_l, _hr_r) = rt.process_block(BLOCK_64 * HOT_RELOAD_SETTLE_BLOCKS);
    let (hr_op2, hr_op4) = (
        read_runtime_node_param(&rt, "fm", "op2_level"),
        read_runtime_node_param(&rt, "fm", "op4_level"),
    );
    assert!(
        (build_op2 - FM_ACTIVE_MOD_LEVEL).abs() <= PARAM_TOL
            && (build_op4 - FM_PARTIAL_OVR_LEVEL).abs() <= PARAM_TOL
            && (live_op2 - FM_ACTIVE_MOD_LEVEL).abs() <= PARAM_TOL
            && (live_op4 - FM_PARTIAL_OVR_LEVEL).abs() <= PARAM_TOL
            && (hr_op2 - FM_ACTIVE_MOD_LEVEL).abs() <= PARAM_TOL
            && (hr_op4 - FM_PARTIAL_OVR_LEVEL).abs() <= PARAM_TOL,
        "Expected op4=0.25 with op2=1.0, got build=({build_op2}, {build_op4}), live=({live_op2}, {live_op4}), hr=({hr_op2}, {hr_op4})"
    );

    let mut rt2 = AudioRuntime::new(SR_48K);
    rt2.load_graph(g_op2, false);
    let (sym_build_op2, sym_build_op4) = (
        read_runtime_node_param(&rt2, "fm", "op2_level"),
        read_runtime_node_param(&rt2, "fm", "op4_level"),
    );
    rt2.update_parameter_live("fm", "index", FM_LIVE_INDEX);
    rt2.update_parameter_live("fm", "algo", FM_ALGO_DUAL_PAIR);
    let (sym_live_op2, sym_live_op4) = (
        read_runtime_node_param(&rt2, "fm", "op2_level"),
        read_runtime_node_param(&rt2, "fm", "op4_level"),
    );
    assert!(
        (sym_build_op2 - FM_PARTIAL_OVR_LEVEL).abs() <= PARAM_TOL
            && (sym_build_op4 - FM_ACTIVE_MOD_LEVEL).abs() <= PARAM_TOL
            && (sym_live_op2 - FM_PARTIAL_OVR_LEVEL).abs() <= PARAM_TOL
            && (sym_live_op4 - FM_ACTIVE_MOD_LEVEL).abs() <= PARAM_TOL,
        "Expected op2=0.25 with op4=1.0, got build=({sym_build_op2}, {sym_build_op4}), live=({sym_live_op2}, {sym_live_op4})"
    );
}
