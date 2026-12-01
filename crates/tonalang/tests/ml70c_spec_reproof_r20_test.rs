//! `ML.70c` Round-20 Gate R regression suite covering `R20-F01` .. `R20-F03`:
//! - `R20-F01`: Target-only `DrumMachine` sub-pad `decay` ramps (`drums.kick.decay -> 0.80s`)
//!   resolve implicit `from` in SI seconds (`1.0s` default or explicit `Drum(decay: 400ms)` ->
//!   `0.40s`) across both `CompiledGraph::param_at_beat` and `AudioRuntime` playback.
//! - `R20-F02`: `Fm` `DualPair` (`algo: 3`) activates both `op2_level` and `op4_level` (`1.0`)
//!   at build time and across live `algo` / `index` companion parameter updates.
//! - `R20-F03`: `song { #part }`, track rows `syn 1 #part`, and `live { #part then ... }` resolve
//!   sections and tracks imported from nested modules via `use outer.mid.inner`.

use tonalang::{
    audio_engine_bridge::resolve_canonical_module,
    compile,
    evaluator::{Evaluator, live::LiveTransition},
    runtime::AudioRuntime,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
};

const SR_48K: f32 = 48_000.0;
const START_BLOCK_FRAMES: usize = 64;
const FRAMES_HALF_SEC: usize = 24_000;
const FRAMES_ONE_SEC: usize = 48_000;
const FRAMES_SETTLE_TAIL: usize = 50_000;

const BEAT_0: f64 = 0.0;
const BEAT_2: f64 = 2.0;
const BEAT_4: f64 = 4.0;

const ZERO_F32: f32 = 0.0;
const PARAM_TOL: f32 = 1.0e-4;
const PARAM_TOL_F64: f64 = 1.0e-4;
const RAMP_MID_TOL_F64: f64 = 0.02;
const RT_RAMP_TOL: f32 = 0.02;

const DEFAULT_DECAY_SI: f64 = 1.0;
const MID_DECAY_SI: f64 = 0.90;
const TARGET_DECAY_SI: f64 = 0.80;
const DEFAULT_NORM_DECAY: f32 = 0.50;
const MID_NORM_DECAY: f32 = 0.45;
const TARGET_NORM_DECAY: f32 = 0.40;

const EXPLICIT_DECAY_SI: f64 = 0.40;
const EXPLICIT_MID_DECAY_SI: f64 = 0.80;
const EXPLICIT_END_DECAY_SI: f64 = 1.20;
const EXPLICIT_INIT_NORM: f32 = 0.20;
const EXPLICIT_MID_NORM: f32 = 0.40;
const EXPLICIT_END_NORM: f32 = 0.60;

const FM_ALGO_DUAL_PAIR: f32 = 3.0;
const FM_TEST_INDEX: f32 = 2.4;
const FM_OP4_RATIO_LOW: f32 = 2.0;
const FM_OP4_RATIO_HIGH: f32 = 7.0;
const FM_EXPECTED_DUAL_PAIR_OPS: (f32, f32, f32) = (1.0, 0.18, 1.0);
const FM_TOL: f32 = 1.0e-3;
const MIN_FM_DUAL_PAIR_DIFF: f32 = 1.0e-2;
const MIN_MODULE_AUDIO_RMS: f32 = 0.02;

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let errs: Vec<&str> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_ref())
        .collect();
    assert!(
        errs.is_empty(),
        "Expected 0 SEVERITY_ERROR diagnostics, got: {errs:?}"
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
fn sample_pad0_decay_trajectory(graph: CompiledGraph) -> (f32, f32, f32, f32) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let drum_id = find_runtime_node_by_module(&rt, "DrumMachine");
    let init_dec = read_runtime_node_param(&rt, &drum_id, "pad0_decay");
    let (_l0, _r0) = rt.process_block(START_BLOCK_FRAMES);
    let start_dec = read_runtime_node_param(&rt, &drum_id, "pad0_decay");
    let (_l1, _r1) = rt.process_block(FRAMES_ONE_SEC - START_BLOCK_FRAMES);
    let mid_dec = read_runtime_node_param(&rt, &drum_id, "pad0_decay");
    let (_l2, _r2) = rt.process_block(FRAMES_SETTLE_TAIL);
    let end_dec = read_runtime_node_param(&rt, &drum_id, "pad0_decay");
    (init_dec, start_dec, mid_dec, end_dec)
}

#[must_use]
fn render_fm_dual_pair_half_sec(op4_ratio: f32) -> (Vec<f32>, f32, f32) {
    let src = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm = Fm(algo: 3, index: 2.4, op4_ratio: {op4_ratio}, sustain: 1.0)\n\
        #s1 1bar {{\n    fm [C3:1bar]\n}}\n\
        song {{\n    #s1\n}}\n"
    );
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(compile_clean_graph(&src), false);
    rt.play();
    let op2 = read_runtime_node_param(&rt, "fm", "op2_level");
    let op4 = read_runtime_node_param(&rt, "fm", "op4_level");
    let (left, _right) = rt.process_block(FRAMES_HALF_SEC);
    (left, op2, op4)
}

#[test]
fn r20_f01_drum_subpad_target_only_decay_ramp_si_seconds_invariance() {
    let default_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db).hpf(cutoff: 40hz).reverb(mix: 0.2)\n\
        #s1 1bar {\n\
            drums.kick.decay -> 0.80s over 1bar #lin\n\
            drums [x:4 x:4 x:4 x:4]\n\
        }\n\
        song {\n    #s1\n}\n";
    let g_def = compile_clean_graph(default_src);

    let q_b0 = g_def
        .param_at_beat("drums.kick", "decay", BEAT_0)
        .unwrap_or(f64::NAN);
    let q_b2 = g_def
        .param_at_beat("drums.kick", "decay", BEAT_2)
        .unwrap_or(f64::NAN);
    let q_b4 = g_def
        .param_at_beat("drums.kick", "decay", BEAT_4)
        .unwrap_or(f64::NAN);
    let q_snare_def = g_def
        .param_at_beat("drums.snare", "decay", BEAT_0)
        .unwrap_or(f64::NAN);
    assert!(
        (q_b0 - DEFAULT_DECAY_SI).abs() < PARAM_TOL_F64
            && (q_b2 - MID_DECAY_SI).abs() < RAMP_MID_TOL_F64
            && (q_b4 - TARGET_DECAY_SI).abs() < PARAM_TOL_F64
            && (q_snare_def - DEFAULT_DECAY_SI).abs() < PARAM_TOL_F64,
        "Expected SI decay query (1.0 -> 0.90 -> 0.80, snare=1.0), got ({q_b0}, {q_b2}, {q_b4}, snare={q_snare_def})"
    );

    let (init_d, start_d, mid_d, end_d) = sample_pad0_decay_trajectory(g_def);
    assert!(
        (init_d - DEFAULT_NORM_DECAY).abs() < PARAM_TOL
            && (start_d - DEFAULT_NORM_DECAY).abs() < RT_RAMP_TOL
            && (mid_d - MID_NORM_DECAY).abs() < RT_RAMP_TOL
            && (end_d - TARGET_NORM_DECAY).abs() < RT_RAMP_TOL,
        "Expected runtime pad0_decay (0.50 -> 0.45 -> 0.40), got ({init_d}, {start_d}, {mid_d}, {end_d})"
    );

    let explicit_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(decay: 400ms, gain: 0db).hpf(cutoff: 40hz)\n\
        #s1 1bar {\n\
            drums.kick.decay -> 1.2s over 1bar #lin\n\
            drums [x:4 x:4 x:4 x:4]\n\
        }\n\
        song {\n    #s1\n}\n";
    let g_exp = compile_clean_graph(explicit_src);
    let e_b0 = g_exp
        .param_at_beat("drums.kick", "decay", BEAT_0)
        .unwrap_or(f64::NAN);
    let e_b2 = g_exp
        .param_at_beat("drums.kick", "decay", BEAT_2)
        .unwrap_or(f64::NAN);
    let e_b4 = g_exp
        .param_at_beat("drums.kick", "decay", BEAT_4)
        .unwrap_or(f64::NAN);
    assert!(
        (e_b0 - EXPLICIT_DECAY_SI).abs() < PARAM_TOL_F64
            && (e_b2 - EXPLICIT_MID_DECAY_SI).abs() < RAMP_MID_TOL_F64
            && (e_b4 - EXPLICIT_END_DECAY_SI).abs() < PARAM_TOL_F64,
        "Expected explicit 400ms SI decay query (0.40 -> 0.80 -> 1.20), got ({e_b0}, {e_b2}, {e_b4})"
    );

    let (ei, es, em, ee) = sample_pad0_decay_trajectory(g_exp);
    assert!(
        (ei - EXPLICIT_INIT_NORM).abs() < PARAM_TOL
            && (es - EXPLICIT_INIT_NORM).abs() < RT_RAMP_TOL
            && (em - EXPLICIT_MID_NORM).abs() < RT_RAMP_TOL
            && (ee - EXPLICIT_END_NORM).abs() < RT_RAMP_TOL,
        "Expected explicit 400ms runtime pad0_decay (0.20 -> 0.40 -> 0.60), got ({ei}, {es}, {em}, {ee})"
    );
}

#[test]
fn r20_f02_fm_dual_pair_algo3_activates_both_op2_and_op4_modulators() {
    let (wave_r2, op2_r2, op4_r2) = render_fm_dual_pair_half_sec(FM_OP4_RATIO_LOW);
    let (wave_r7, op2_r7, op4_r7) = render_fm_dual_pair_half_sec(FM_OP4_RATIO_HIGH);
    let diff = max_abs_diff(&wave_r2, &wave_r7);

    assert!(
        (op2_r2 - FM_EXPECTED_DUAL_PAIR_OPS.0).abs() <= FM_TOL
            && (op4_r2 - FM_EXPECTED_DUAL_PAIR_OPS.2).abs() <= FM_TOL
            && (op2_r7 - FM_EXPECTED_DUAL_PAIR_OPS.0).abs() <= FM_TOL
            && (op4_r7 - FM_EXPECTED_DUAL_PAIR_OPS.2).abs() <= FM_TOL,
        "Expected build-time DualPair (op2_level=1.0, op4_level=1.0), got r2=({op2_r2}, {op4_r2}), r7=({op2_r7}, {op4_r7})"
    );
    assert!(
        diff > MIN_FM_DUAL_PAIR_DIFF,
        "Expected DualPair op4_ratio 2.0 vs 7.0 max_abs_diff > {MIN_FM_DUAL_PAIR_DIFF}, got {diff}"
    );

    let base_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm = Fm(sustain: 1.0)\n\
        #s1 1bar {\n    fm [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let base_graph = compile_clean_graph(base_src);

    for algo_first in [true, false] {
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(base_graph.clone(), false);
        if algo_first {
            rt.update_parameter_live("fm", "algo", FM_ALGO_DUAL_PAIR);
            rt.update_parameter_live("fm", "index", FM_TEST_INDEX);
        } else {
            rt.update_parameter_live("fm", "index", FM_TEST_INDEX);
            rt.update_parameter_live("fm", "algo", FM_ALGO_DUAL_PAIR);
        }
        let got = (
            read_runtime_node_param(&rt, "fm", "op2_level"),
            read_runtime_node_param(&rt, "fm", "op3_level"),
            read_runtime_node_param(&rt, "fm", "op4_level"),
        );
        assert!(
            (got.0 - FM_EXPECTED_DUAL_PAIR_OPS.0).abs() <= FM_TOL
                && (got.1 - FM_EXPECTED_DUAL_PAIR_OPS.1).abs() <= FM_TOL
                && (got.2 - FM_EXPECTED_DUAL_PAIR_OPS.2).abs() <= FM_TOL,
            "Expected live DualPair ops {FM_EXPECTED_DUAL_PAIR_OPS:?} (algo_first={algo_first}), got {got:?}"
        );
    }
}

#[test]
fn r20_f03_song_and_live_blocks_resolve_sections_imported_via_use_module() {
    let song_and_live_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module outer {\n\
            module mid {\n\
                module inner {\n\
                    syn = Saw()\n\
                    syn > out\n\
                    #part 1bar {\n                        syn [C3 E3 G3 C4]\n                    }\n\
                    #outro 1bar {\n                        syn [G3 E3 C3 G2]\n                    }\n\
                }\n\
            }\n\
        }\n\
        use outer.mid.inner\n\
        live {\n\
            #part then #outro\n\
            #outro then stop\n\
        }\n\
        song {\n    #part\n}\n";

    let res_song = compile(song_and_live_src);
    let song_errs: Vec<&str> = res_song
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_ref())
        .collect();
    assert!(
        song_errs.is_empty(),
        "Expected 0 SEVERITY_ERROR diagnostics for `use outer.mid.inner` + `song`/`live`, got: {song_errs:?}"
    );
    let graph_song = res_song
        .graph
        .unwrap_or_else(|| panic!("Expected graph for song_and_live_src"));
    let mut rt_song = AudioRuntime::new(SR_48K);
    rt_song.load_graph(graph_song, false);
    rt_song.play();
    let (left_song, _right_song) = rt_song.process_block(FRAMES_ONE_SEC);
    let song_rms = rms_slice(&left_song);
    assert!(
        song_rms > MIN_MODULE_AUDIO_RMS,
        "Expected audible output (rms > {MIN_MODULE_AUDIO_RMS}) from imported `#part`, got {song_rms}"
    );

    let ast = res_song
        .ast
        .unwrap_or_else(|| panic!("Expected AST for song_and_live_src"));
    let mut evaluator = Evaluator::new();
    let _compiled = evaluator.compile(&ast);
    let mut sm = evaluator
        .live_state_machine()
        .unwrap_or_else(|| panic!("Expected LiveStateMachine from live block"));
    let first_sec = sm.declared_sections[0].clone();
    sm.launch_section(&first_sec);
    assert_eq!(
        sm.on_section_iteration_end(),
        LiveTransition::LaunchSection("outer__mid__inner__outro".to_string())
    );
    assert_eq!(sm.on_section_iteration_end(), LiveTransition::Stop);

    let track_row_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module outer {\n\
            module mid {\n\
                module inner {\n\
                    syn = Saw().lpf(cutoff: 1800hz)\n\
                    syn > out\n\
                    #part 1bar {\n                        syn [C3 E3 G3 C4]\n                    }\n\
                }\n\
            }\n\
        }\n\
        use outer.mid.inner\n\
        song {\n    syn 1 #part\n}\n";
    let graph_trk = compile_clean_graph(track_row_src);
    let mut rt_trk = AudioRuntime::new(SR_48K);
    rt_trk.load_graph(graph_trk, false);
    rt_trk.play();
    let (left_trk, _right_trk) = rt_trk.process_block(FRAMES_ONE_SEC);
    let trk_rms = rms_slice(&left_trk);
    assert!(
        trk_rms > MIN_MODULE_AUDIO_RMS,
        "Expected audible output (rms > {MIN_MODULE_AUDIO_RMS}) from track row `syn 1 #part`, got {trk_rms}"
    );
}
