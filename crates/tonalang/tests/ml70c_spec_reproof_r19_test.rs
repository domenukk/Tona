//! `ML.70c` Round-19 Gate R regression suite covering `R19-F01` .. `R19-F05`:
//! - `R19-F01`: `#section` sub-pad ramps (`drums.snare.gain -> ...`), `#section` assignments
//!   (`drums.snare.gain = ...`), and `CompiledGraph::param_at_beat` on chained `Drum` tracks
//!   (`drums = Drum(...).hpf(...).reverb(...)`) resolve onto the root `DrumMachine` pad parameter
//!   without clobbering master kit `gain` or downstream FX stages.
//! - `R19-F02`: Modulation pipes targeting a `DrumMachine` sub-pad (`wob * 0.2 -> drums.snare.gain`)
//!   wire a `ModMap` into the per-pad CV port, synchronize `ModMap` `center` across live updates
//!   and `hot_reload_quantized`, and audibly modulate the target pad without affecting other pads.
//! - `R19-F03`: `Fm` runtime parameter aliases `"algorithm"` and `"depth"` resolve to canonical
//!   `"algo"` and `"fm_depth"`, updating companion operator levels (`op2_level`..`op4_level`).
//! - `R19-F04`: Nested `module outer { module inner { ... } }` scopes recursively rewrite
//!   `RuntimeValue::NodeRef` entries inside nested `RuntimeValue::Module` environments.
//! - `R19-F05`: `DrumMachineState` matches `DrumMachineNode` across kit-wide broadcast parameters
//!   and implements `set_parameter_fast` / `get_parameter_fast` for indices `0..=3`, while
//!   `size_of::<DrumMachineNode>() < 1024`.

use std::sync::atomic::Ordering;

use audio_engine::{
    data_model::NodeState,
    graph::{DataValue, GraphNode},
    modules::drum_machine::{DrumMachineNode, DrumMachineState, PAD_IDX_TAMBOURINE},
};
use tonalang::{
    audio_engine_bridge::resolve_canonical_module,
    compile, compile_to_serialized_graph,
    runtime::{AUDIO_CMD_ERROR_COUNT, AudioRuntime},
    types::{CompiledGraph, constants::SEVERITY_ERROR},
};

const SR_48K: f32 = 48_000.0;
const FRAMES_HALF_SEC: usize = 24_000;
const FRAMES_ONE_BAR_120BPM: usize = 96_000;
const FRAMES_ONE_BAR_SETTLED: usize = 98_000;
const MAX_NODE_BYTES: usize = 1024;

const BEAT_1: f64 = 1.0;
const BEAT_2: f64 = 2.0;
const BEAT_4: f64 = 4.0;

const ZERO_F32: f32 = 0.0;
const UNITY_F32: f32 = 1.0;
const UNITY_F64: f64 = 1.0;
const SNARE_MID_F64: f64 = 0.625;
const SNARE_END_F64: f64 = 0.25;
const SNARE_END_F32: f32 = 0.25;
const SNARE_ASSIGN_F64: f64 = 0.45;
const SNARE_ASSIGN_F32: f32 = 0.45;
const SNARE_LIVE_F32: f32 = 0.60;
const REV_END_F64: f64 = 0.75;
const REV_END_F32: f32 = 0.75;

const PARAM_TOL: f32 = 1.0e-4;
const PARAM_TOL_F64: f64 = 1.0e-4;
const RAMP_MID_TOL_F64: f64 = 0.02;
const RT_RAMP_TOL: f32 = 0.01;
const TIGHT_EPS: f32 = 1.0e-6;
const MIN_MOD_DIFF: f32 = 0.05;
const MIN_SNARE_MOD_RATIO: f32 = 1.35;
const MAX_KICK_BLEED_DIFF: f32 = 1.0e-5;
const MIN_KICK_RMS: f32 = 0.05;

const FM_ALGO_4: f32 = 4.0;
const FM_ALGO_6: f32 = 6.0;
const FM_DEPTH_3: f32 = 3.0;
const FM_TOL: f32 = 1.0e-3;
const EXPECTED_ALGO4_OPS: (f32, f32, f32) = (0.42, 1.0, 0.0);
const EXPECTED_ALGO6_OPS: (f32, f32, f32) = (0.75, 0.5625, 0.375);

const EXTREME_LOW: f32 = -999.0;
const EXTREME_HIGH: f32 = 999.0;
const FAST_IN_DOMAIN: f32 = 0.44;
const TAMBOURINE_DEFAULT_TONE: f32 = 0.92;

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn rms_slice(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(ZERO_F32, f32::max)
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
fn all_mod_map_centers(rt: &AudioRuntime) -> Vec<f32> {
    let mut ids: Vec<_> = rt.context.state.node_id_to_dense.keys().copied().collect();
    ids.sort_by_key(|id| id.0);
    let mut centers = Vec::new();
    for id in ids {
        let Some(&dense) = rt.context.state.node_id_to_dense.get(&id) else {
            continue;
        };
        let Some(Some(node)) = rt.context.state.nodes.get(dense) else {
            continue;
        };
        let def_name = node.definition().name;
        if def_name == "Mod Map" || def_name == "ModMap" {
            let center = node
                .get_parameter("center")
                .and_then(|v| v.as_control())
                .unwrap_or(f32::NAN);
            centers.push(center);
        }
    }
    centers
}

#[must_use]
fn count_fallback_wires(graph: &CompiledGraph, target_substr: &str) -> usize {
    let (sg, name_to_id) = compile_to_serialized_graph(graph);
    let suffix = format!("__{target_substr}");
    let matching_ids: Vec<_> = name_to_id
        .iter()
        .filter(|(name, _)| name.as_str() == target_substr || name.ends_with(&suffix))
        .map(|(_, &id)| id)
        .collect();
    sg.wires
        .iter()
        .filter(|w| {
            matching_ids.contains(&w.target_node)
                && matches!(w.target_port.as_str(), "midi" | "in" | "input")
        })
        .count()
}

#[must_use]
fn render_one_bar_left(source: &str) -> Vec<f32> {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(compile_clean_graph(source), false);
    rt.play();
    let (left, _right) = rt.process_block(FRAMES_ONE_BAR_120BPM);
    left
}

#[test]
fn r19_f01_chained_drum_subpad_section_ramps_locks_and_param_at_beat() {
    let ramp_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db).hpf(cutoff: 40hz).reverb(mix: 0.2)\n\
        #s1 1bar {\n\
            drums.snare.gain -> 0.25 over 1bar #lin\n\
            drums.reverb.mix -> 0.75 over 1bar #lin\n\
            drums [kick snare kick snare]\n\
        }\n\
        song {\n    #s1\n}\n";
    let g_ramp = compile_clean_graph(ramp_src);

    let master_b2 = g_ramp
        .param_at_beat("drums", "gain", BEAT_2)
        .unwrap_or(f64::NAN);
    let master_b4 = g_ramp
        .param_at_beat("drums", "gain", BEAT_4)
        .unwrap_or(f64::NAN);
    let snare_b2 = g_ramp
        .param_at_beat("drums.snare", "gain", BEAT_2)
        .unwrap_or(f64::NAN);
    let snare_b4 = g_ramp
        .param_at_beat("drums.snare", "gain", BEAT_4)
        .unwrap_or(f64::NAN);
    let rev_b4 = g_ramp
        .param_at_beat("drums.reverb", "mix", BEAT_4)
        .unwrap_or(f64::NAN);

    assert!(
        (master_b2 - UNITY_F64).abs() < PARAM_TOL_F64
            && (master_b4 - UNITY_F64).abs() < PARAM_TOL_F64,
        "Expected master drums.gain == 1.0 at beats 2 & 4, got ({master_b2}, {master_b4})"
    );
    assert!(
        (snare_b2 - SNARE_MID_F64).abs() < RAMP_MID_TOL_F64,
        "Expected drums.snare.gain == 0.625 at beat 2.0, got {snare_b2}"
    );
    assert!(
        (snare_b4 - SNARE_END_F64).abs() < PARAM_TOL_F64,
        "Expected drums.snare.gain == 0.25 at beat 4.0, got {snare_b4}"
    );
    assert!(
        (rev_b4 - REV_END_F64).abs() < PARAM_TOL_F64,
        "Expected drums.reverb.mix == 0.75 at beat 4.0, got {rev_b4}"
    );

    let mut rt_ramp = AudioRuntime::new(SR_48K);
    rt_ramp.load_graph(g_ramp, false);
    rt_ramp.play();
    let drum_id = find_runtime_node_by_module(&rt_ramp, "DrumMachine");
    let rev_id = find_runtime_node_by_module(&rt_ramp, "Reverb");
    let (_l, _r) = rt_ramp.process_block(FRAMES_ONE_BAR_SETTLED);

    let rt_pad1 = read_runtime_node_param(&rt_ramp, &drum_id, "pad1_gain");
    let rt_master = read_runtime_node_param(&rt_ramp, &drum_id, "gain");
    let rt_rev = read_runtime_node_param(&rt_ramp, &rev_id, "mix");
    assert!(
        (rt_pad1 - SNARE_END_F32).abs() < RT_RAMP_TOL
            && (rt_master - UNITY_F32).abs() < PARAM_TOL
            && (rt_rev - REV_END_F32).abs() < RT_RAMP_TOL,
        "Expected runtime (pad1_gain=0.25, gain=1.0, rev.mix=0.75), got ({rt_pad1}, {rt_master}, {rt_rev})"
    );

    let assign_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db).hpf(cutoff: 40hz).reverb(mix: 0.2)\n\
        #s1 1bar {\n\
            drums.snare.gain = 0.45\n\
            drums [kick snare kick snare]\n\
        }\n\
        song {\n    #s1\n}\n";
    let g_assign = compile_clean_graph(assign_src);
    let assign_b1 = g_assign
        .param_at_beat("drums.snare", "gain", BEAT_1)
        .unwrap_or(f64::NAN);
    assert!(
        (assign_b1 - SNARE_ASSIGN_F64).abs() < PARAM_TOL_F64,
        "Expected #section assignment drums.snare.gain == 0.45 at beat 1.0, got {assign_b1}"
    );
    let mut rt_assign = AudioRuntime::new(SR_48K);
    rt_assign.load_graph(g_assign, false);
    rt_assign.play();
    let assign_drum_id = find_runtime_node_by_module(&rt_assign, "DrumMachine");
    let (_al, _ar) = rt_assign.process_block(FRAMES_HALF_SEC);
    let rt_assign_pad1 = read_runtime_node_param(&rt_assign, &assign_drum_id, "pad1_gain");
    let rt_assign_master = read_runtime_node_param(&rt_assign, &assign_drum_id, "gain");
    assert!(
        (rt_assign_pad1 - SNARE_ASSIGN_F32).abs() < PARAM_TOL
            && (rt_assign_master - UNITY_F32).abs() < PARAM_TOL,
        "Expected #section assignment runtime (pad1_gain=0.45, gain=1.0), got ({rt_assign_pad1}, {rt_assign_master})"
    );
}

#[test]
fn r19_f02_drum_subpad_modulation_pipe_wires_mod_map_and_syncs_center() {
    let cmd_err_before = AUDIO_CMD_ERROR_COUNT.load(Ordering::SeqCst);
    let subpad_v1 = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db).hpf(cutoff: 40hz).reverb(mix: 0.25)\n\
        wob = Lfo(rate: 4hz, depth: 0.5, shape: #sine)\n\
        wob * 0.2 -> drums.snare.gain\n\
        #s1 1bar {\n    drums [kick snare kick snare]\n}\n\
        #s2 1bar {\n    drums [kick snare kick snare]\n}\n\
        song {\n    #s1\n    #s2\n}\n";
    let subpad_v2 = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db).hpf(cutoff: 40hz).reverb(mix: 0.25)\n\
        wob = Lfo(rate: 4hz, depth: 0.5, shape: #sine)\n\
        wob * 0.2 -> drums.snare.gain\n\
        #s1 1bar {\n    drums [kick snare kick snare]\n}\n\
        #s2 1bar {\n    drums.snare.gain = 0.45\n    drums [kick snare kick snare]\n}\n\
        song {\n    #s1\n    #s2\n}\n";

    let g_v1 = compile_clean_graph(subpad_v1);
    let g_v2 = compile_clean_graph(subpad_v2);
    let mod_conns = g_v1.connections.iter().filter(|c| c.is_modulation).count();
    assert!(
        mod_conns >= 1,
        "Expected >= 1 modulation connection for `wob * 0.2 -> drums.snare.gain`, got {mod_conns}"
    );
    let (sg, _) = compile_to_serialized_graph(&g_v1);
    let has_mod_map_wire = sg.wires.iter().any(|w| {
        sg.nodes
            .get(&w.source_node)
            .is_some_and(|n| n.module_type == "ModMap" || n.module_type == "Mod Map")
    });
    assert!(has_mod_map_wire, "Expected ModMap wire in SerializedGraph");

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g_v1, false);
    rt.play();
    let c_init = all_mod_map_centers(&rt);
    rt.update_parameter_live("drums.snare", "gain", SNARE_LIVE_F32);
    let c_live = all_mod_map_centers(&rt);
    let (_l1, _r1) = rt.process_block(FRAMES_HALF_SEC);
    rt.load_graph(g_v2, true);
    let (_l2, _r2) = rt.process_block(FRAMES_ONE_BAR_120BPM);
    let c_swap = all_mod_map_centers(&rt);
    let cmd_err_delta = AUDIO_CMD_ERROR_COUNT
        .load(Ordering::SeqCst)
        .saturating_sub(cmd_err_before);

    assert_eq!(cmd_err_delta, 0, "Expected 0 audio command errors");
    assert!(
        c_init
            .first()
            .is_some_and(|&c| (c - UNITY_F32).abs() < PARAM_TOL)
            && c_live
                .first()
                .is_some_and(|&c| (c - SNARE_LIVE_F32).abs() < PARAM_TOL)
            && c_swap
                .first()
                .is_some_and(|&c| (c - SNARE_ASSIGN_F32).abs() < PARAM_TOL),
        "Expected ModMap center (1.0 -> 0.60 -> 0.45), got init={c_init:?}, live={c_live:?}, swap={c_swap:?}"
    );

    let snare_dry = render_one_bar_left(
        "bpm: 120\nmastering: #raw\nautomix: off\ndrums = Drum(gain: 0db)\n\
        #s1 1bar {\n    drums [snare snare snare snare]\n}\nsong {\n    #s1\n}\n",
    );
    let snare_mod = render_one_bar_left(
        "bpm: 120\nmastering: #raw\nautomix: off\ndrums = Drum(gain: 0db)\n\
        wob = Lfo(rate: 0.5hz, depth: 1.0, shape: #sine)\nwob * 0.8 -> drums.snare.gain\n\
        #s1 1bar {\n    drums [snare snare snare snare]\n}\nsong {\n    #s1\n}\n",
    );
    let snare_b1_rms = rms_slice(&snare_mod[FRAMES_HALF_SEC..FRAMES_HALF_SEC * 2]);
    let snare_b3_rms = rms_slice(&snare_mod[FRAMES_HALF_SEC * 3..FRAMES_ONE_BAR_120BPM]);
    assert!(
        max_abs_diff(&snare_mod, &snare_dry) > MIN_MOD_DIFF
            && snare_b1_rms > snare_b3_rms * MIN_SNARE_MOD_RATIO,
        "Expected audible snare modulation (b1_rms={snare_b1_rms}, b3_rms={snare_b3_rms})"
    );

    let kick_dry = render_one_bar_left(
        "bpm: 120\nmastering: #raw\nautomix: off\ndrums = Drum(gain: 0db)\n\
        #s1 1bar {\n    drums [x x x x]\n}\nsong {\n    #s1\n}\n",
    );
    let kick_mod = render_one_bar_left(
        "bpm: 120\nmastering: #raw\nautomix: off\ndrums = Drum(gain: 0db)\n\
        wob = Lfo(rate: 0.5hz, depth: 1.0, shape: #sine)\nwob * 0.8 -> drums.snare.gain\n\
        #s1 1bar {\n    drums [x x x x]\n}\nsong {\n    #s1\n}\n",
    );
    assert!(
        rms_slice(&kick_mod) > MIN_KICK_RMS
            && max_abs_diff(&kick_mod, &kick_dry) < MAX_KICK_BLEED_DIFF,
        "Expected kick amplitude unmodulated by drums.snare.gain pipe"
    );
}

struct FmAliasCase {
    algo: f32,
    depth: f32,
    algo_alias: &'static str,
    depth_alias: &'static str,
    expected: (f32, f32, f32),
}

#[test]
fn r19_f03_fm_algorithm_and_depth_aliases_update_companion_operators() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm = Fm(sustain: 1.0)\n\
        #s1 1bar {\n    fm [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let graph = compile_clean_graph(src);

    let cases = [
        FmAliasCase {
            algo: FM_ALGO_4,
            depth: FM_DEPTH_3,
            algo_alias: "algorithm",
            depth_alias: "fm_depth",
            expected: EXPECTED_ALGO4_OPS,
        },
        FmAliasCase {
            algo: FM_ALGO_6,
            depth: FM_DEPTH_3,
            algo_alias: "algorithm",
            depth_alias: "depth",
            expected: EXPECTED_ALGO6_OPS,
        },
    ];

    for case in &cases {
        let FmAliasCase {
            algo,
            depth,
            algo_alias,
            depth_alias,
            expected,
        } = *case;
        let mut rt_ab = AudioRuntime::new(SR_48K);
        rt_ab.load_graph(graph.clone(), false);
        rt_ab.update_parameter_live("fm", algo_alias, algo);
        rt_ab.update_parameter_live("fm", depth_alias, depth);
        let got_ab = (
            read_runtime_node_param(&rt_ab, "fm", "op2_level"),
            read_runtime_node_param(&rt_ab, "fm", "op3_level"),
            read_runtime_node_param(&rt_ab, "fm", "op4_level"),
        );
        assert!(
            (got_ab.0 - expected.0).abs() <= FM_TOL
                && (got_ab.1 - expected.1).abs() <= FM_TOL
                && (got_ab.2 - expected.2).abs() <= FM_TOL,
            "Order ({algo_alias}={algo} -> {depth_alias}={depth}) expected {expected:?}, got {got_ab:?}"
        );

        let mut rt_ba = AudioRuntime::new(SR_48K);
        rt_ba.load_graph(graph.clone(), false);
        rt_ba.update_parameter_live("fm", depth_alias, depth);
        rt_ba.update_parameter_live("fm", algo_alias, algo);
        let got_ba = (
            read_runtime_node_param(&rt_ba, "fm", "op2_level"),
            read_runtime_node_param(&rt_ba, "fm", "op3_level"),
            read_runtime_node_param(&rt_ba, "fm", "op4_level"),
        );
        assert!(
            (got_ba.0 - expected.0).abs() <= FM_TOL
                && (got_ba.1 - expected.1).abs() <= FM_TOL
                && (got_ba.2 - expected.2).abs() <= FM_TOL,
            "Order ({depth_alias}={depth} -> {algo_alias}={algo}) expected {expected:?}, got {got_ba:?}"
        );
    }
}

#[test]
fn r19_f04_nested_module_scope_rewrites_noderefs_cleanly() {
    let valid_nested = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module outer {\n\
            module inner {\n\
                syn = Saw()\n\
                rev = Reverb(mix: 0.2)\n\
                syn > rev > out\n\
                syn [C3 E3 G3 C4]\n\
            }\n\
        }\n";
    let res_valid = compile(valid_nested);
    let valid_errs: Vec<&str> = res_valid
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_ref())
        .collect();
    assert!(
        valid_errs.is_empty(),
        "Expected 0 SEVERITY_ERROR diagnostics on valid nested module, got: {valid_errs:?}"
    );

    let invalid_nested = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module outer {\n\
            module inner {\n\
                syn = Saw()\n\
                rev = Reverb(mix: 0.2)\n\
                wob = Lfo(rate: 4hz)\n\
                wob > syn.nonexistent_port\n\
                syn > rev.nonexistent_port\n\
                rev > out\n\
                syn [C3 E3 G3 C4]\n\
            }\n\
        }\n";
    let res_inv = compile(invalid_nested);
    let inv_errs: Vec<&str> = res_inv
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_ref())
        .collect();
    let unrecognized_port_count = inv_errs
        .iter()
        .filter(|m| m.contains("Unrecognized parameter 'nonexistent_port'"))
        .count();
    assert_eq!(
        unrecognized_port_count, 2,
        "Expected 2 `Unrecognized parameter 'nonexistent_port'` diagnostics, got: {inv_errs:?}"
    );
    assert!(
        inv_errs.iter().all(|m| !m.contains("Unknown track")),
        "Nested module tracks must not be misclassified as `Unknown track`: {inv_errs:?}"
    );
    if let Some(ref g) = res_inv.graph {
        assert_eq!(
            count_fallback_wires(g, "syn"),
            0,
            "Expected 0 fallback wires on `syn` in invalid nested module"
        );
    }
}

#[test]
fn r19_f05_drum_machine_state_kit_broadcast_and_fast_index_parity() {
    let node_bytes = core::mem::size_of::<DrumMachineNode>();
    assert!(
        node_bytes < MAX_NODE_BYTES,
        "Expected size_of::<DrumMachineNode>() < {MAX_NODE_BYTES}, got {node_bytes}"
    );

    let mut node = DrumMachineNode::new();
    let mut state = DrumMachineState::default();

    let broadcast_params: &[(&str, f32)] = &[
        ("choke", 5.0),
        ("decay", 0.32),
        ("tone", 0.64),
        ("brightness", 0.58),
        ("snap", 0.48),
        ("punch", 0.41),
        ("snappy", 0.37),
        ("noise", 0.29),
        ("comp", 0.71),
        ("fine", 0.58),
        ("pitch", 0.75),
    ];

    for &(pname, in_dom) in broadcast_params {
        for raw in [EXTREME_LOW, EXTREME_HIGH, in_dom] {
            node.set_parameter(pname, DataValue::Control(raw));
            state.set_parameter(pname, DataValue::Control(raw));
            let nv = node.get_parameter(pname).and_then(|v| v.as_control());
            let sv = state.get_parameter(pname).and_then(|v| v.as_control());
            assert!(
                nv.is_some() && sv == nv,
                "Broadcast `{pname}` ({raw}) mismatch: node={nv:?}, state={sv:?}"
            );
        }
    }

    let mut tamb_state = DrumMachineState::default();
    tamb_state.set_parameter("tone", DataValue::Control(0.64));
    assert!(
        (tamb_state.pads[PAD_IDX_TAMBOURINE].tone - TAMBOURINE_DEFAULT_TONE).abs() < TIGHT_EPS,
        "Expected tambourine pad tone preserved at {TAMBOURINE_DEFAULT_TONE} when tone >= 0.25"
    );

    let fast_specs: &[(&str, u32, f32, f32)] = &[
        ("gain", 0, 0.0, 4.0),
        ("pan", 1, -1.0, 1.0),
        ("spread", 2, 0.0, 2.0),
        ("master_tune", 3, 0.0, 1.0),
    ];
    for &(key, expected_idx, min_b, max_b) in fast_specs {
        assert_eq!(state.parameter_index(key), Some(expected_idx));
        for (raw, expected) in [
            (EXTREME_LOW, min_b),
            (EXTREME_HIGH, max_b),
            (FAST_IN_DOMAIN, FAST_IN_DOMAIN),
        ] {
            state.set_parameter_fast(expected_idx, raw);
            let got = state.get_parameter_fast(expected_idx).unwrap_or(f32::NAN);
            assert!(
                (got - expected).abs() < TIGHT_EPS,
                "Fast index {expected_idx} (`{key}`, raw={raw}) expected {expected}, got {got}"
            );
        }
    }
}
