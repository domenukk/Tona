//! `ML.70c` Round-18 Gate R regression suite covering `R18-F01` .. `R18-F05`:
//! - `R18-F01`: `CompiledGraph::resolve_query_target` never matches the `DrumMachine` root
//!   generator as a downstream FX stage on sub-pad queries (`"drums.snare"`), preserving master
//!   kit `gain` while still resolving real chained FX stages (`"drums.reverb"`).
//! - `R18-F02`: 3-segment dotted selectors with unknown intermediate device stages
//!   (`lead.nonexistent_stage.cutoff`) emit `SEVERITY_ERROR` across `>`, `->`, and `#section`
//!   ramps without fallback `midi`/`in`/`input` wires.
//! - `R18-F03`: Sequential live and `macro` updates to `Fm` `algo` and `index` preserve runtime
//!   `locked_param_baselines` when computing companion operator levels (`op2_level`..`op4_level`).
//! - `R18-F04`: `module Name { ... }` validates statements against its namespaced module scope,
//!   accepting valid module-local pipes and reporting unknown target ports accurately.
//! - `R18-F05`: [`DrumMachineNode::set_parameter`] enforces finite domain clamps matching
//!   [`DrumMachineState::set_parameter`] and produces `0` non-finite samples.

use std::sync::Arc;

use audio_engine::{
    buffer_pool::AudioBufferPool,
    data_model::NodeState,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::drum_machine::{DrumMachineNode, DrumMachineState, NOTE_CLAP, NOTE_KICK, NOTE_SNARE},
};
use tonalang::{
    compile, compile_to_serialized_graph,
    runtime::AudioRuntime,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
};

const SR_48K: f32 = 48_000.0;
const BLOCK_64: usize = 64;
const STEREO_CH: usize = 2;
const MONO_CH: usize = 1;
const SAMPLE_LEN_FRAMES: usize = 12_000;
const SAMPLE_PHASE_STEP: f32 = 0.08;
const SAMPLE_AMP: f32 = 0.7;

const MIDI_CH_0: u8 = 0;
const TIMING_0: u32 = 0;
const TIMING_8: u32 = 8;
const TIMING_16: u32 = 16;
const VEL_HIGH: f32 = 0.95;
const RENDER_BLOCKS_4: usize = 4;

const FRAMES_250MS: usize = 12_000;
const FRAMES_750MS: usize = 36_000;
const FRAMES_1000MS: usize = 48_000;

const ZERO_VAL: f32 = 0.0;
const UNITY_VAL: f32 = 1.0;
const MIN_SNARE_RMS: f32 = 0.02;
const MIN_KICK_RMS: f32 = 0.05;
const MAX_MUTED_RMS: f32 = 1.0e-5;
const LIVE_REVERB_MIX_080: f32 = 0.80;
const QUERY_SNARE_GAIN_025: f64 = 0.25;
const QUERY_BEAT_1: f64 = 1.0;
const PARAM_TOL: f32 = 1.0e-4;
const PARAM_TOL_F64: f64 = 1.0e-4;

const FM_ALGO_4: f32 = 4.0;
const FM_ALGO_6: f32 = 6.0;
const FM_INDEX_4: f32 = 4.0;
const EXPECTED_FM_OP2_DEFAULT: f32 = 0.42;
const EXPECTED_FM_MOD_FULL: f32 = 1.0;
const EXPECTED_FM_ADD_OP3: f32 = 0.75;
const EXPECTED_FM_ADD_OP4: f32 = 0.50;

const OOB_MASTER_TUNE: f32 = 500.0;
const OOB_PAD_FINE: f32 = 1_000.0;
const OOB_PAD_PITCH: f32 = 500.0;
const OOB_SLICE_START_NEG: f32 = -10.0;
const OOB_SLICE_LEN: f32 = 99.0;
const OOB_CHOKE_HIGH: f32 = 999.0;
const OOB_CHOKE_NEG: f32 = -5.0;
const OOB_PAD_DECAY: f32 = 99.0;
const OOB_PAD_MODEL: f32 = 999.0;
const EXPECTED_MAX_PITCH: f32 = 1.5;
const EXPECTED_MAX_CHOKE: f32 = 16.0;
const MAX_ALLOWED_MODEL_BOUND: f32 = 16.0;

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
        return ZERO_VAL;
    }
    let sum_sq: f64 = samples.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn read_runtime_node_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let id_opt = rt.name_to_node_id.get(node_name).copied().or_else(|| {
        let suffix = node_name
            .rsplit_once('_')
            .map_or(node_name, |(_, stage)| stage);
        let mid_tag = format!("_{suffix}_");
        rt.name_to_node_id
            .iter()
            .find(|(k, _)| k.contains(&mid_tag))
            .map(|(_, &id)| id)
    });
    id_opt
        .and_then(|id| rt.context.state.node_id_to_dense.get(&id))
        .and_then(|&dense| rt.context.state.nodes.get(dense))
        .and_then(Option::as_ref)
        .and_then(|node| node.get_parameter(param))
        .and_then(|val| val.as_control())
        .unwrap_or(f32::NAN)
}

#[must_use]
fn count_fallback_audio_or_midi_wires(graph: &CompiledGraph, target_name: &str) -> usize {
    let (sg, name_to_id) = compile_to_serialized_graph(graph);
    let target_id = name_to_id.get(target_name).copied();
    sg.wires
        .iter()
        .filter(|w| {
            Some(w.target_node) == target_id
                && matches!(w.target_port.as_str(), "midi" | "in" | "input")
        })
        .count()
}

#[must_use]
fn find_input_idx(node: &dyn GraphNode, port_name: &str) -> usize {
    node.definition()
        .inputs
        .iter()
        .position(|p| p.name == port_name)
        .unwrap_or_else(|| panic!("Missing input port `{port_name}`"))
}

#[test]
fn r18_f01_drum_subpad_live_and_query_do_not_clobber_master_kit_gain() {
    let snare_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db)\n\
        #s1 1bar {\n    drums [snare snare snare snare]\n}\n\
        song {\n    #s1 x4\n}\n";
    let mut rt_snare = AudioRuntime::new(SR_48K);
    rt_snare.load_graph(compile_clean_graph(snare_src), false);
    rt_snare.play();
    let (snare_pre_l, _) = rt_snare.process_block(FRAMES_1000MS);
    assert!(
        rms_slice(&snare_pre_l) > MIN_SNARE_RMS,
        "Expected audible snare before mute"
    );
    rt_snare.update_parameter_live("drums.snare", "gain", ZERO_VAL);
    let (_, _) = rt_snare.process_block(FRAMES_250MS);
    let (snare_post_l, snare_post_r) = rt_snare.process_block(FRAMES_750MS);
    let snare_muted_rms = rms_slice(&snare_post_l).max(rms_slice(&snare_post_r));
    assert!(
        snare_muted_rms < MAX_MUTED_RMS,
        "Expected snare D2 muted (< {MAX_MUTED_RMS}), got {snare_muted_rms}"
    );

    let kick_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db)\n\
        #s1 1bar {\n    drums [x x x x]\n}\n\
        song {\n    #s1 x4\n    drums.snare.gain 1: 0.25\n}\n";
    let g_kick = compile_clean_graph(kick_src);
    let queried_snare = g_kick
        .param_at_beat("drums.snare", "gain", QUERY_BEAT_1)
        .unwrap_or(f64::NAN);
    let queried_kit = g_kick
        .param_at_beat("drums", "gain", QUERY_BEAT_1)
        .unwrap_or(f64::NAN);
    assert!(
        (queried_snare - QUERY_SNARE_GAIN_025).abs() < PARAM_TOL_F64,
        "Expected param_at_beat(\"drums.snare\", \"gain\") == 0.25, got {queried_snare}"
    );
    assert!(
        (queried_kit - f64::from(UNITY_VAL)).abs() < PARAM_TOL_F64,
        "Expected master kit param_at_beat(\"drums\", \"gain\") == 1.0, got {queried_kit}"
    );

    let mut rt_kick = AudioRuntime::new(SR_48K);
    rt_kick.load_graph(g_kick, false);
    rt_kick.play();
    rt_kick.update_parameter_live("drums.snare", "gain", ZERO_VAL);
    let kit_gain = read_runtime_node_param(&rt_kick, "drums", "gain");
    let pad1_gain = read_runtime_node_param(&rt_kick, "drums", "pad1_gain");
    assert!(
        (pad1_gain - ZERO_VAL).abs() < PARAM_TOL,
        "Expected pad1_gain == 0.0 after drums.snare mute, got {pad1_gain}"
    );
    assert!(
        (kit_gain - UNITY_VAL).abs() < PARAM_TOL,
        "Expected master drums.gain == 1.0 untouched, got {kit_gain}"
    );
    let (kick_l, _) = rt_kick.process_block(FRAMES_1000MS);
    let kick_rms = rms_slice(&kick_l);
    assert!(
        kick_rms > MIN_KICK_RMS,
        "Expected kick C2 loud (> {MIN_KICK_RMS}) when snare is muted, got {kick_rms}"
    );

    let fx_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db).reverb(mix: 0.2)\n\
        #s1 1bar {\n    drums [kick _ snare _]\n}\n\
        song {\n    #s1\n}\n";
    let mut rt_fx = AudioRuntime::new(SR_48K);
    rt_fx.load_graph(compile_clean_graph(fx_src), false);
    rt_fx.play();
    rt_fx.update_parameter_live("drums.reverb", "mix", LIVE_REVERB_MIX_080);
    let rev_mix = read_runtime_node_param(&rt_fx, "drums_reverb", "mix");
    assert!(
        (rev_mix - LIVE_REVERB_MIX_080).abs() < PARAM_TOL,
        "Expected drums_reverb mix == {LIVE_REVERB_MIX_080}, got {rev_mix}"
    );
}

#[test]
fn r18_f02_three_segment_unknown_stage_selectors_emit_errors_without_bad_wires() {
    let gt_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw().lpf(cutoff: 2000hz)\n\
        wob = Lfo(rate: 4hz)\n\
        wob > lead.nonexistent_stage.cutoff\n\
        #s1 1bar {\n    lead [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let arrow_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw().lpf(cutoff: 2000hz)\n\
        wob = Lfo(rate: 4hz)\n\
        wob -> lead.nonexistent_stage.cutoff\n\
        #s1 1bar {\n    lead [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let ramp_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw().lpf(cutoff: 2000hz)\n\
        #s1 1bar {\n    lead.nonexistent_stage.cutoff -> 400hz over 1bar\n    lead [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";

    for (label, src) in [("gt", gt_src), ("arrow", arrow_src), ("ramp", ramp_src)] {
        let res = compile(src);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("nonexistent_stage")),
            "Expected SEVERITY_ERROR mentioning `nonexistent_stage` in {label}, got: {:?}",
            res.diagnostics
        );
        if let Some(ref g) = res.graph {
            assert_eq!(
                count_fallback_audio_or_midi_wires(g, "lead"),
                0,
                "Expected 0 fallback midi/in/input wires on `lead` in {label}"
            );
        }
    }

    let valid_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw().lpf(cutoff: 2000hz)\n\
        drums = Drum()\n\
        wob = Lfo(rate: 4hz)\n\
        wob -> lead.lpf.cutoff\n\
        wob -> drums.kick.decay\n\
        #s1 1bar {\n\
            lead.lpf.cutoff -> 400hz over 1bar\n\
            lead [C3:1bar]\n\
            drums [x _ x _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let res_valid = compile(valid_src);
    assert!(
        res_valid
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Expected 0 SEVERITY_ERROR diagnostics on valid 3-segment paths, got: {:?}",
        res_valid.diagnostics
    );
}

#[test]
fn r18_f03_fm_sequential_live_and_macro_algo_index_companion_levels() {
    let live_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm2 = Fm(sustain: 1.0)\n\
        #s1 1bar {\n    fm2 [C4:1bar]\n}\n\
        song {\n    #s1 x2\n}\n";
    let mut rt_live = AudioRuntime::new(SR_48K);
    rt_live.load_graph(compile_clean_graph(live_src), false);
    rt_live.play();

    rt_live.update_parameter_live("fm2", "algo", FM_ALGO_4);
    rt_live.update_parameter_live("fm2", "index", FM_INDEX_4);
    let live_a4_op2 = read_runtime_node_param(&rt_live, "fm2", "op2_level");
    let live_a4_op3 = read_runtime_node_param(&rt_live, "fm2", "op3_level");
    assert!(
        (live_a4_op2 - EXPECTED_FM_OP2_DEFAULT).abs() < PARAM_TOL
            && (live_a4_op3 - EXPECTED_FM_MOD_FULL).abs() < PARAM_TOL,
        "Live algo=4 + index=4 expected op2=0.42, op3=1.0, got op2={live_a4_op2}, op3={live_a4_op3}"
    );

    rt_live.update_parameter_live("fm2", "algo", FM_ALGO_6);
    let live_a6_op2 = read_runtime_node_param(&rt_live, "fm2", "op2_level");
    let live_a6_op3 = read_runtime_node_param(&rt_live, "fm2", "op3_level");
    let live_a6_op4 = read_runtime_node_param(&rt_live, "fm2", "op4_level");
    assert!(
        (live_a6_op2 - EXPECTED_FM_MOD_FULL).abs() < PARAM_TOL
            && (live_a6_op3 - EXPECTED_FM_ADD_OP3).abs() < PARAM_TOL
            && (live_a6_op4 - EXPECTED_FM_ADD_OP4).abs() < PARAM_TOL,
        "Live algo=6 drawbars expected (1.0, 0.75, 0.50), got ({live_a6_op2}, {live_a6_op3}, {live_a6_op4})"
    );

    let macro_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        fm = Fm(sustain: 1.0)\n\
        macro m_algo = 0.0 {\n    fm.algo: 0.0..6.0\n}\n\
        macro m_idx = 0.0 {\n    fm.index: 0.0..4.0\n}\n\
        #s1 1bar {\n    fm [C4:1bar]\n}\n\
        song {\n    #s1 x2\n}\n";
    let mut rt_mac = AudioRuntime::new(SR_48K);
    rt_mac.load_graph(compile_clean_graph(macro_src), false);
    rt_mac.play();

    rt_mac.update_parameter_live("m_algo", "value", FM_ALGO_4 / FM_ALGO_6);
    rt_mac.update_parameter_live("m_idx", "value", UNITY_VAL);
    let mac_a4_op2 = read_runtime_node_param(&rt_mac, "fm", "op2_level");
    let mac_a4_op3 = read_runtime_node_param(&rt_mac, "fm", "op3_level");
    assert!(
        (mac_a4_op2 - EXPECTED_FM_OP2_DEFAULT).abs() < PARAM_TOL
            && (mac_a4_op3 - EXPECTED_FM_MOD_FULL).abs() < PARAM_TOL,
        "Macro algo=4 + index=4 expected op2=0.42, op3=1.0, got op2={mac_a4_op2}, op3={mac_a4_op3}"
    );

    rt_mac.update_parameter_live("m_algo", "value", UNITY_VAL);
    let mac_a6_op2 = read_runtime_node_param(&rt_mac, "fm", "op2_level");
    let mac_a6_op3 = read_runtime_node_param(&rt_mac, "fm", "op3_level");
    let mac_a6_op4 = read_runtime_node_param(&rt_mac, "fm", "op4_level");
    assert!(
        (mac_a6_op2 - EXPECTED_FM_MOD_FULL).abs() < PARAM_TOL
            && (mac_a6_op3 - EXPECTED_FM_ADD_OP3).abs() < PARAM_TOL
            && (mac_a6_op4 - EXPECTED_FM_ADD_OP4).abs() < PARAM_TOL,
        "Macro algo=6 drawbars expected (1.0, 0.75, 0.50), got ({mac_a6_op2}, {mac_a6_op3}, {mac_a6_op4})"
    );
}

#[test]
fn r18_f04_module_def_valid_pipes_clean_and_unknown_ports_flagged() {
    let valid_mod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module rig {\n\
            syn = Saw()\n\
            rev = Reverb(mix: 0.3)\n\
            syn > rev > out\n\
            syn [C3 E3 G3 C4]\n\
        }\n";
    let res_valid = compile(valid_mod_src);
    let valid_errs: Vec<&str> = res_valid
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_ref())
        .collect();
    assert!(
        valid_errs.is_empty(),
        "Expected 0 SEVERITY_ERROR diagnostics on valid `module rig`, got: {valid_errs:?}"
    );

    let inv_mod_pipe_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module rig {\n\
            syn = Saw()\n\
            wob = Lfo(rate: 4hz)\n\
            wob > syn.nonexistent_port\n\
            syn [C3 E3 G3 C4]\n\
        }\n";
    let res_inv_mod = compile(inv_mod_pipe_src);
    let inv_mod_errs: Vec<&str> = res_inv_mod
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_ref())
        .collect();
    assert!(
        inv_mod_errs
            .iter()
            .any(|m| m.contains("Unrecognized parameter 'nonexistent_port'")),
        "Expected `Unrecognized parameter 'nonexistent_port'` on `wob > syn.nonexistent_port`, got: {inv_mod_errs:?}"
    );
    assert!(
        inv_mod_errs.iter().all(|m| !m.contains("Unknown")),
        "Module-local `syn`/`wob` must not be misclassified as unknown tracks: {inv_mod_errs:?}"
    );

    let inv_aud_pipe_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module rig {\n\
            syn = Saw()\n\
            rev = Reverb(mix: 0.3)\n\
            syn > rev.nonexistent_port\n\
            rev > out\n\
            syn [C3 E3 G3 C4]\n\
        }\n";
    let res_inv_aud = compile(inv_aud_pipe_src);
    let inv_aud_errs: Vec<&str> = res_inv_aud
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_ref())
        .collect();
    assert!(
        inv_aud_errs
            .iter()
            .any(|m| m.contains("Unrecognized parameter 'nonexistent_port'")),
        "Expected `Unrecognized parameter 'nonexistent_port'` on `syn > rev.nonexistent_port`, got: {inv_aud_errs:?}"
    );
    assert!(
        inv_aud_errs.iter().all(|m| !m.contains("Unknown")),
        "Module-local `syn`/`rev` must not be misclassified as unknown tracks: {inv_aud_errs:?}"
    );
}

#[test]
fn r18_f05_drum_machine_set_parameter_enforces_finite_domain_clamps() {
    let mut drum = DrumMachineNode::new();
    drum.activate(f64::from(SR_48K), BLOCK_64);
    let sample_pcm: Vec<f32> = (0..SAMPLE_LEN_FRAMES)
        .map(|i| ((i as f32) * SAMPLE_PHASE_STEP).sin() * SAMPLE_AMP)
        .collect();
    drum.handle_message(GraphMessage::LoadSample {
        note: NOTE_CLAP,
        data: Arc::new(sample_pcm),
        channels: Some(MONO_CH),
        sample_rate: Some(SR_48K),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: MIDI_CH_0,
    });

    drum.set_parameter("choke", DataValue::Control(OOB_CHOKE_HIGH));
    let kit_choke = drum
        .get_parameter("choke")
        .and_then(|v| v.as_control())
        .unwrap_or(f32::NAN);
    assert!(
        (kit_choke - EXPECTED_MAX_CHOKE).abs() < PARAM_TOL,
        "Expected `choke: 999.0` clamped to {EXPECTED_MAX_CHOKE}, got {kit_choke}"
    );

    let mut state = DrumMachineState::default();
    for &(param, raw, expected) in &[
        ("master_tune", OOB_MASTER_TUNE, UNITY_VAL),
        ("pad0_fine", OOB_PAD_FINE, UNITY_VAL),
        ("pad0_pitch", OOB_PAD_PITCH, EXPECTED_MAX_PITCH),
        ("pad0_slice_start", OOB_SLICE_START_NEG, ZERO_VAL),
        ("pad0_slice_len", OOB_SLICE_LEN, UNITY_VAL),
        ("pad0_choke", OOB_CHOKE_NEG, ZERO_VAL),
        ("pad0_decay", OOB_PAD_DECAY, UNITY_VAL),
    ] {
        drum.set_parameter(param, DataValue::Control(raw));
        state.set_parameter(param, DataValue::Control(raw));
        let got_node = drum
            .get_parameter(param)
            .and_then(|v| v.as_control())
            .unwrap_or(f32::NAN);
        let got_state = state
            .get_parameter(param)
            .and_then(|v| v.as_control())
            .unwrap_or(f32::NAN);
        assert!(
            (got_node - expected).abs() < PARAM_TOL && (got_node - got_state).abs() < PARAM_TOL,
            "Parameter `{param}` ({raw}) expected {expected} (state={got_state}), got {got_node}"
        );
    }

    drum.set_parameter("pad0_model", DataValue::Control(OOB_PAD_MODEL));
    state.set_parameter("pad0_model", DataValue::Control(OOB_PAD_MODEL));
    let node_model = drum
        .get_parameter("pad0_model")
        .and_then(|v| v.as_control())
        .unwrap_or(f32::NAN);
    let state_model = state
        .get_parameter("pad0_model")
        .and_then(|v| v.as_control())
        .unwrap_or(f32::NAN);
    assert!(
        (ZERO_VAL..=MAX_ALLOWED_MODEL_BOUND).contains(&node_model)
            && (node_model - state_model).abs() < PARAM_TOL,
        "Expected `pad0_model: 999.0` clamped to MAX_DRUM_MODEL_INDEX ({state_model}), got {node_model}"
    );

    let midi_idx = find_input_idx(&drum, "midi");
    let num_out = drum.definition().outputs.len();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    let mut non_finite = 0_usize;
    for blk in 0..RENDER_BLOCKS_4 {
        let mut batch = drum.create_input_batch(&mut pool);
        if blk == 0 {
            let mut mv = pool.get_midi_buffer();
            for &(timing, note) in &[
                (TIMING_0, NOTE_KICK),
                (TIMING_8, NOTE_SNARE),
                (TIMING_16, NOTE_CLAP),
            ] {
                mv.push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::NoteOn {
                        channel: MIDI_CH_0,
                        note,
                        velocity: VEL_HIGH,
                    },
                });
            }
            batch.set(midi_idx, DataValue::Midi(mv), &mut pool);
        }
        let outputs = drum.process_buffer(batch, BLOCK_64, &mut pool, &ctx);
        for out_idx in 0..num_out {
            if let Some(DataValue::Audio(buf)) = outputs.get(out_idx) {
                non_finite += buf.as_raw().iter().filter(|s| !s.is_finite()).count();
            }
        }
        outputs.return_to_pool(&mut pool);
    }
    assert_eq!(non_finite, 0, "Expected 0 non-finite drum output samples");
}
