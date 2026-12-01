//! `ML.70c` Round-16 Gate R regression suite covering `R16-F01` .. `R16-F06`:
//! - `R16-F01`: Relative attenuverter `ModMapNode`s feeding `NATIVE_RELATIVE_MOD_TARGETS`
//!   are excluded from `mod_map_targets`, while explicit cable offsets on absolute `ModMapNode`s
//!   are preserved across runtime parameter updates.
//! - `R16-F02`: [`DrumMachineNode`] exposes a sample-accurate `gain` input port for modulation
//!   cables, and `wire_modulation` never falls back unknown target ports onto `midi` or `in`.
//! - `R16-F03`: [`AudioRuntime::update_parameter_live`] resolves canonical aliases and updates
//!   `locked_param_baselines` / `active_step_locks` so step-locks respect live mutes.
//! - `R16-F04`: [`SynthNode::reset_impl`] restores `cutoff` and `resonance` from
//!   `last_cutoff_input` / `last_resonance_input` after MIDI CC74 / CC71 overrides.
//! - `R16-F05`: [`SynthNode::apply_synth_state`] and `sync_parameters_from_inputs` sanitize
//!   `NaN` and `±Inf` across all 24 `SynthState` / `DataBatch` input fields.
//! - `R16-F06`: `Parser::parse_statement_group` accepts identifier-like keyword tokens
//!   (`filter`, `filt`, `fx`, `mod`, `synth`, `sample`) as performance `macro` names.

use audio_engine::{
    buffer_pool::{AudioBufferPool, PooledBuffer},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode, ProcessContext},
    modules::{SynthNode, drum_machine::DrumMachineNode, synth::SynthState},
};
use tonalang::{
    compile, compile_to_serialized_graph,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const ONE_SEC: f32 = 1.0;
const TWO_SECS: f32 = 2.0;
const FOUR_SECS: f32 = 4.0;

const BLOCK_FRAMES_64: usize = 64;
const STEREO_CHANNELS: usize = 2;
const SYNTH_VOICES_8: usize = 8;
const SYNTH_VOICES_12: usize = 12;
const CHORD_PHRASE_BLOCKS: usize = 12;
const RECOVERY_BLOCKS: usize = 6;
const NOTE_SHIFT_BLOCK: usize = 4;
const NOTE_OFF_BLOCK: usize = 8;
const BAD_VAL_MODULO: usize = 3;

const MIDI_CH_0: u8 = 0;
const NOTE_C4: u8 = 60;
const NOTE_D4: u8 = 62;
const NOTE_E4: u8 = 64;
const NOTE_F4: u8 = 65;
const NOTE_G4: u8 = 67;
const NOTE_B4: u8 = 71;
const CC_RESONANCE_71: u8 = 71;
const CC_CUTOFF_74: u8 = 74;

const TIMING_0: u32 = 0;
const TIMING_4: u32 = 4;
const TIMING_8: u32 = 8;
const TIMING_12: u32 = 12;
const TIMING_16: u32 = 16;

const VEL_C4: f32 = 0.90;
const VEL_D4: f32 = 0.88;
const VEL_E4: f32 = 0.84;
const VEL_F4: f32 = 0.82;
const VEL_B4: f32 = 0.78;
const VEL_ZERO: f32 = 0.0;
const CC74_LOW_VAL: f32 = 0.15;
const CC71_HIGH_VAL: f32 = 0.85;

const ZERO_F32: f32 = 0.0;
const TEST_CUTOFF_2200: f32 = 2_200.0;
const TEST_CUTOFF_2400: f32 = 2_400.0;
const TEST_RESONANCE_035: f32 = 0.35;
const TEST_RESONANCE_025: f32 = 0.25;
const TEST_DRIVE_010: f32 = 0.10;
const TEST_LIVE_GAIN_050: f32 = 0.50;
const EXPECTED_OFFSET_CENTER_065: f32 = 0.65;

const S1_LOCK_START_S: f32 = 0.02;
const S1_LOCK_END_S: f32 = 0.45;
const S2_RESTORE_START_S: f32 = 0.53;
const S2_RESTORE_END_S: f32 = 0.95;
const DRUM_S1_START_S: f32 = 0.0;
const DRUM_S2_START_S: f32 = 0.50;
const MACRO_S1_START_S: f32 = 0.10;
const MACRO_S1_END_S: f32 = 1.90;
const MACRO_S2_START_S: f32 = 3.00;
const MACRO_S2_END_S: f32 = 3.95;

const FRAMES_100MS: usize = 4_800;
const FRAMES_ONE_BEAT_120BPM: usize = 24_000;

const MAX_LOCKED_HF_RATIO: f32 = 0.55;
const MIN_HF_RESTORE_RATIO: f32 = 0.85;
const MAX_HF_RESTORE_RATIO: f32 = 1.15;
const MIN_MACRO_HF_BOOST: f32 = 2.5;
const MIN_AUDIBLE_RMS: f32 = 0.02;
const MIN_RECOVERY_RMS: f32 = 0.01;
const MIN_LFO_MOD_DIFF: f32 = 0.01;
const MIN_DRUM_MOD_DIFF: f32 = 0.005;
const MIN_STEP1_GAIN_RATIO: f32 = 0.09;
const MAX_STEP1_GAIN_RATIO: f32 = 0.17;
const MIN_STEP2_GAIN_RESTORE: f32 = 0.95;
const MAX_STEP2_GAIN_RESTORE: f32 = 1.05;
const MAX_SILENT_FX_LEAK_RMS: f32 = 1.0e-6;
const MAX_LIVE_MUTE_RMS: f32 = 1.0e-5;
const MAX_STEP_LOCK_MUTE_RMS: f32 = 1.0e-6;
const TOL_PARAM_EXACT: f32 = 1.0e-5;

const PORT_MIDI: &str = "midi";
const PORT_GAIN: &str = "gain";
const PORT_IN: &str = "in";
const PORT_CENTER: &str = "center";

const CHORD_SYNTH_PRESET_PARAMS: &[(&str, f32)] = &[
    (PORT_GAIN, 0.65),
    ("pan", -0.20),
    ("cutoff", TEST_CUTOFF_2200),
    ("resonance", TEST_RESONANCE_035),
    ("drive", 0.25),
    ("spread", 0.75),
    ("unison", 0.65),
    ("detune", 0.012),
    ("glide", 0.08),
    ("vibrato_rate", 6.0),
    ("vibrato_depth", 0.40),
    ("vibrato_delay", 0.03),
    ("lfo_rate", 5.5),
    ("lfo_depth", 0.30),
    ("lfo_shape", 3.0),
    ("lfo_dest", 2.0),
    ("noise", 0.15),
    ("attack", 0.008),
    ("decay", 0.18),
    ("sustain", 0.70),
    ("release", 0.15),
];

#[must_use]
fn compile_clean_graph(script: &str) -> CompiledGraph {
    let res = compile(script);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for diag in &res.diagnostics {
        let msg = format!("L{}:C{} {}", diag.line, diag.column, diag.message);
        if diag.severity == SEVERITY_ERROR {
            errors.push(msg);
        } else if diag.severity == SEVERITY_WARNING {
            warnings.push(msg);
        }
    }
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    assert!(
        warnings.is_empty(),
        "Expected 0 compile warnings, got: {warnings:?}\nScript:\n{script}"
    );
    res.graph.expect("Expected compiled graph")
}

#[must_use]
fn compile_clean_and_render(
    script: &str,
    duration_secs: f32,
) -> (Vec<f32>, Vec<f32>, CompiledGraph) {
    let graph = compile_clean_graph(script);
    let mut runtime = AudioRuntime::new(SR_48K);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, graph)
}

#[must_use]
fn window_slice(samples: &[f32], start_sec: f32, end_sec: f32) -> &[f32] {
    let i0 = ((start_sec * SR_48K) as usize).min(samples.len());
    let i1 = ((end_sec * SR_48K) as usize).min(samples.len());
    if i1 <= i0 { &[] } else { &samples[i0..i1] }
}

#[must_use]
fn rms_slice(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn hf_diff_rms(samples: &[f32]) -> f32 {
    if samples.len() < STEREO_CHANNELS {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples
        .windows(STEREO_CHANNELS)
        .map(|w| {
            let d = f64::from(w[1]) - f64::from(w[0]);
            d * d
        })
        .sum();
    (sum_sq / ((samples.len() - 1) as f64)).sqrt() as f32
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(ZERO_F32, f32::max)
}

#[must_use]
fn stereo_max_diff(al: &[f32], ar: &[f32], bl: &[f32], br: &[f32]) -> f32 {
    max_abs_diff(al, bl).max(max_abs_diff(ar, br))
}

#[must_use]
fn find_input_port_idx(node: &dyn GraphNode, port_name: &str) -> usize {
    node.definition()
        .inputs
        .iter()
        .position(|p| p.name == port_name)
        .unwrap_or_else(|| panic!("Missing input port `{port_name}`"))
}

#[must_use]
const fn note_on(timing: u32, note: u8, velocity: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel: MIDI_CH_0,
            note,
            velocity,
        },
    }
}

#[must_use]
const fn note_off(timing: u32, note: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOff {
            channel: MIDI_CH_0,
            note,
            velocity: VEL_ZERO,
        },
    }
}

fn assert_cutoff_step_lock_restore(label: &str, decl: &str) {
    let locked_mod_src = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n{decl}\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\nwob * 0.5 -> syn.cutoff\n\
         #s1 1bar {{\n    syn [C3(cutoff: 320hz) _ _ _  D3 _ _ _  E3 _ _ _  F3 _ _ _]\n}}\n\
         song {{\n    #s1\n}}\n"
    );
    let unlocked_mod_src = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n{decl}\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\nwob * 0.5 -> syn.cutoff\n\
         #s1 1bar {{\n    syn [C3 _ _ _  D3 _ _ _  E3 _ _ _  F3 _ _ _]\n}}\n\
         song {{\n    #s1\n}}\n"
    );
    let locked_unmod_src = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n{decl}\n\
         #s1 1bar {{\n    syn [C3(cutoff: 320hz) _ _ _  D3 _ _ _  E3 _ _ _  F3 _ _ _]\n}}\n\
         song {{\n    #s1\n}}\n"
    );

    let (lm_l, lm_r, _) = compile_clean_and_render(&locked_mod_src, TWO_SECS);
    let (um_l, _, _) = compile_clean_and_render(&unlocked_mod_src, TWO_SECS);
    let (lu_l, lu_r, _) = compile_clean_and_render(&locked_unmod_src, TWO_SECS);

    let s1_hf_locked = hf_diff_rms(window_slice(&lm_l, S1_LOCK_START_S, S1_LOCK_END_S));
    let s1_hf_unlocked = hf_diff_rms(window_slice(&um_l, S1_LOCK_START_S, S1_LOCK_END_S));
    let s2_hf_locked = hf_diff_rms(window_slice(&lm_l, S2_RESTORE_START_S, S2_RESTORE_END_S));
    let s2_hf_unlocked = hf_diff_rms(window_slice(&um_l, S2_RESTORE_START_S, S2_RESTORE_END_S));
    let s2_rms = rms_slice(window_slice(&lm_l, S2_RESTORE_START_S, S2_RESTORE_END_S));
    let s2_mod_diff = stereo_max_diff(
        window_slice(&lm_l, S2_RESTORE_START_S, S2_RESTORE_END_S),
        window_slice(&lm_r, S2_RESTORE_START_S, S2_RESTORE_END_S),
        window_slice(&lu_l, S2_RESTORE_START_S, S2_RESTORE_END_S),
        window_slice(&lu_r, S2_RESTORE_START_S, S2_RESTORE_END_S),
    );
    let s2_restore_ratio = s2_hf_locked / s2_hf_unlocked.max(MAX_SILENT_FX_LEAK_RMS);

    assert!(
        s1_hf_locked < s1_hf_unlocked * MAX_LOCKED_HF_RATIO
            && (MIN_HF_RESTORE_RATIO..=MAX_HF_RESTORE_RATIO).contains(&s2_restore_ratio)
            && s2_rms > MIN_AUDIBLE_RMS
            && s2_mod_diff > MIN_LFO_MOD_DIFF,
        "R16-F01 `{label}` cutoff step-lock + cable failed: s1_hf={s1_hf_locked:.5}/{s1_hf_unlocked:.5}, s2_restore={s2_restore_ratio:.4}, s2_rms={s2_rms:.5}, s2_mod_diff={s2_mod_diff:.5}"
    );
}

fn assert_cutoff_macro_sweep_with_cable(label: &str, mod_src: &str, unmod_src: &str) {
    let (ml, mr, _) = compile_clean_and_render(mod_src, FOUR_SECS);
    let (ul, ur, _) = compile_clean_and_render(unmod_src, FOUR_SECS);

    let s1_hf = hf_diff_rms(window_slice(&ml, MACRO_S1_START_S, MACRO_S1_END_S));
    let s2_hf = hf_diff_rms(window_slice(&ml, MACRO_S2_START_S, MACRO_S2_END_S));
    let s2_rms = rms_slice(window_slice(&ml, MACRO_S2_START_S, MACRO_S2_END_S));
    let mod_diff = stereo_max_diff(
        window_slice(&ml, MACRO_S2_START_S, MACRO_S2_END_S),
        window_slice(&mr, MACRO_S2_START_S, MACRO_S2_END_S),
        window_slice(&ul, MACRO_S2_START_S, MACRO_S2_END_S),
        window_slice(&ur, MACRO_S2_START_S, MACRO_S2_END_S),
    );

    assert!(
        s2_hf > s1_hf * MIN_MACRO_HF_BOOST
            && s2_rms > MIN_AUDIBLE_RMS
            && mod_diff > MIN_LFO_MOD_DIFF,
        "R16-F01 `{label}` macro cutoff sweep + cable failed: s1_hf={s1_hf:.5}, s2_hf={s2_hf:.5}, s2_rms={s2_rms:.5}, mod_diff={mod_diff:.5}"
    );
}

#[test]
fn r16_f01_relative_attenuverter_mod_map_preserves_cutoff_step_lock_restore_and_macro_sweeps() {
    assert_cutoff_step_lock_restore(
        "Synth",
        "syn = Synth(wave: #saw, cutoff: 2400hz, env_mod: 0, attack: 2ms, decay: 80ms, sustain: 0.85, release: 12ms)",
    );
    assert_cutoff_step_lock_restore(
        "PolySynth",
        "syn = TinePiano(cutoff: 2400hz, filter_env_amount: 0, attack: 2ms, decay: 120ms, sustain: 0.85, release: 12ms)",
    );

    assert_cutoff_macro_sweep_with_cable(
        "Synth",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Saw(cutoff: 1000hz, env_mod: 0)\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\nwob * 0.4 -> syn.cutoff\n\
         macro sweep_f = 0.5 {\n    syn.cutoff: 200hz..4000hz\n}\n\
         #s1 1bar {\n    sweep_f = 0.0\n    syn [C3:1bar]\n}\n\
         #s2 1bar {\n    sweep_f -> 1.0 over 1bar\n    syn [C3:1bar]\n}\n\
         song {\n    #s1\n    #s2\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Saw(cutoff: 1000hz, env_mod: 0)\n\
         macro sweep_f = 0.5 {\n    syn.cutoff: 200hz..4000hz\n}\n\
         #s1 1bar {\n    sweep_f = 0.0\n    syn [C3:1bar]\n}\n\
         #s2 1bar {\n    sweep_f -> 1.0 over 1bar\n    syn [C3:1bar]\n}\n\
         song {\n    #s1\n    #s2\n}\n",
    );

    assert_cutoff_macro_sweep_with_cable(
        "LadderFilter",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Saw(cutoff: 18khz, env_mod: 0)\n\
         lad = LadderFilter(cutoff: 1000hz, res: 0.3)\nsyn -> lad -> out\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\nwob * 0.4 -> lad.cutoff\n\
         macro sweep_f = 0.5 {\n    lad.cutoff: 200hz..4000hz\n}\n\
         #s1 1bar {\n    sweep_f = 0.0\n    syn [C3:1bar]\n}\n\
         #s2 1bar {\n    sweep_f -> 1.0 over 1bar\n    syn [C3:1bar]\n}\n\
         song {\n    #s1\n    #s2\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Saw(cutoff: 18khz, env_mod: 0)\n\
         lad = LadderFilter(cutoff: 1000hz, res: 0.3)\nsyn -> lad -> out\n\
         macro sweep_f = 0.5 {\n    lad.cutoff: 200hz..4000hz\n}\n\
         #s1 1bar {\n    sweep_f = 0.0\n    syn [C3:1bar]\n}\n\
         #s2 1bar {\n    sweep_f -> 1.0 over 1bar\n    syn [C3:1bar]\n}\n\
         song {\n    #s1\n    #s2\n}\n",
    );

    let offset_graph = compile_clean_graph(
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         src = Sine(gain: 0.5)\namp = Amplifier(gain: 0.30)\nsrc -> amp -> out\n\
         wob = Lfo(rate: 4hz, depth: 0.5)\nwob * 0.2 + 0.15 -> amp.gain\n\
         #s1 1bar {\n    src [C4:1bar]\n}\nsong {\n    #s1\n}\n",
    );
    let mut rt_off = AudioRuntime::new(SR_48K);
    rt_off.load_graph(offset_graph, false);
    rt_off.update_parameter_live("amp", PORT_GAIN, TEST_LIVE_GAIN_050);
    let mm_center = rt_off
        .mod_map_targets
        .values()
        .flatten()
        .find_map(|id| {
            let dense = rt_off.context.state.node_id_to_dense.get(id)?;
            rt_off
                .context
                .state
                .nodes
                .get(*dense)?
                .as_ref()?
                .get_parameter(PORT_CENTER)?
                .as_control()
        })
        .expect("ModMap center after offset cable live update");
    assert!(
        (mm_center - EXPECTED_OFFSET_CENTER_065).abs() < TOL_PARAM_EXACT,
        "R16-F01 cable offset was wiped by parameter update: expected {EXPECTED_OFFSET_CENTER_065}, got {mm_center}"
    );
}

fn check_non_port_modulation_isolation() -> (f32, bool, bool) {
    let silent_fx_mod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth(gain: 0.0)\nverb = Reverb(mix: 1.0)\nsyn -> verb -> out\n\
        wob = Lfo(rate: 45hz, depth: 1.0, shape: #sine)\n\
        wob * 0.5 -> verb.predelay\nwob * 0.5 -> syn.nonexistent_port\n\
        #s1 1bar {\n    syn [C4:1bar]\n}\nsong {\n    #s1\n}\n";
    let fx_res = compile(silent_fx_mod_src);
    let Some(fx_g) = fx_res.graph else {
        return (ZERO_F32, false, false);
    };
    let (ser_fx, fx_names) = compile_to_serialized_graph(&fx_g);
    let syn_id = fx_names.get("syn").copied();
    let wob_id = fx_names.get("wob").copied();
    let verb_id = fx_names.get("verb").copied();
    let bad_midi = ser_fx
        .wires
        .iter()
        .any(|w| Some(w.target_node) == syn_id && w.target_port == PORT_MIDI);
    let bad_in = ser_fx.wires.iter().any(|w| {
        Some(w.source_node) == wob_id && Some(w.target_node) == verb_id && w.target_port == PORT_IN
    });
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(fx_g, false);
    let (fl, fr) = rt.render_offline(ONE_SEC);
    (rms_slice(&fl).max(rms_slice(&fr)), bad_midi, bad_in)
}

#[test]
fn r16_f02_drum_machine_gain_port_modulates_kit_gain_and_unknown_mod_port_is_not_miswired_to_midi()
{
    let drum_node = DrumMachineNode::new();
    assert!(
        drum_node
            .definition()
            .inputs
            .iter()
            .any(|p| p.name == PORT_GAIN),
        "R16-F02 `DrumMachineNode::definition().inputs` must expose `gain`"
    );

    let drum_mod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: -6db)\n\
        wob = Lfo(rate: 7hz, depth: 0.8, shape: #sine)\nwob * 0.5 -> drums.gain\n\
        #s1 1bar {\n    drums [x(gain: -18db) _ _ _  x _ _ _  x _ _ _  x _ _ _]\n}\n\
        song {\n    #s1\n}\n";
    let drum_unmod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: -6db)\n\
        #s1 1bar {\n    drums [x(gain: -18db) _ _ _  x _ _ _  x _ _ _  x _ _ _]\n}\n\
        song {\n    #s1\n}\n";
    let drum_unlocked_mod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: -6db)\n\
        wob = Lfo(rate: 7hz, depth: 0.8, shape: #sine)\nwob * 0.5 -> drums.gain\n\
        #s1 1bar {\n    drums [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n}\n\
        song {\n    #s1\n}\n";

    let (dm_l, dm_r, dm_g) = compile_clean_and_render(drum_mod_src, TWO_SECS);
    let (du_l, du_r, _) = compile_clean_and_render(drum_unmod_src, TWO_SECS);
    let (dum_l, _, _) = compile_clean_and_render(drum_unlocked_mod_src, TWO_SECS);

    let (ser_drum, name_map_drum) = compile_to_serialized_graph(&dm_g);
    let drum_nid = name_map_drum.get("drums").copied();
    let miswired_to_midi = ser_drum
        .wires
        .iter()
        .any(|w| Some(w.target_node) == drum_nid && w.target_port == PORT_MIDI);
    let wired_to_gain = ser_drum
        .wires
        .iter()
        .any(|w| Some(w.target_node) == drum_nid && w.target_port == PORT_GAIN);

    let drum_mod_diff = stereo_max_diff(&dm_l, &dm_r, &du_l, &du_r);
    let drum_s1_ratio = rms_slice(window_slice(&dm_l, DRUM_S1_START_S, S1_LOCK_END_S))
        / rms_slice(window_slice(&dum_l, DRUM_S1_START_S, S1_LOCK_END_S))
            .max(MAX_SILENT_FX_LEAK_RMS);
    let drum_s2_restore = rms_slice(window_slice(&dm_l, DRUM_S2_START_S, S2_RESTORE_END_S))
        / rms_slice(window_slice(&dum_l, DRUM_S2_START_S, S2_RESTORE_END_S))
            .max(MAX_SILENT_FX_LEAK_RMS);
    let (fx_leak_rms, syn_miswired_midi, verb_lfo_miswired_in) =
        check_non_port_modulation_isolation();

    assert!(
        wired_to_gain
            && !miswired_to_midi
            && drum_mod_diff > MIN_DRUM_MOD_DIFF
            && (MIN_STEP1_GAIN_RATIO..=MAX_STEP1_GAIN_RATIO).contains(&drum_s1_ratio)
            && (MIN_STEP2_GAIN_RESTORE..=MAX_STEP2_GAIN_RESTORE).contains(&drum_s2_restore)
            && !syn_miswired_midi
            && !verb_lfo_miswired_in
            && fx_leak_rms < MAX_SILENT_FX_LEAK_RMS,
        "R16-F02 failed: wired_to_gain={wired_to_gain}, miswired_to_midi={miswired_to_midi}, drum_mod_diff={drum_mod_diff:.6}, s1_ratio={drum_s1_ratio:.4}, s2_restore={drum_s2_restore:.4}, syn_miswired_midi={syn_miswired_midi}, verb_lfo_miswired_in={verb_lfo_miswired_in}, fx_leak_rms={fx_leak_rms:.6}"
    );
}

#[test]
fn r16_f03_update_parameter_live_syncs_step_lock_baseline_and_canonical_aliases() {
    let rhodes_graph = compile_clean_graph(
        "bpm: 120\nmastering: #raw\nautomix: off\nr = PolySynth(waveform: #tine_piano, gain: -6db)\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\nwob * 0.5 -> r.gain\n\
         #s1 2bars {\n    r [C4:2bars]\n}\nsong {\n    #s1\n}\n",
    );
    let mut rt_rhodes = AudioRuntime::new(SR_48K);
    rt_rhodes.load_graph(rhodes_graph, false);
    rt_rhodes.play();
    let (rw_l, _) = rt_rhodes.process_block(FRAMES_100MS);
    assert!(rms_slice(&rw_l) > MIN_RECOVERY_RMS);
    rt_rhodes.update_parameter_live("r", "vol", ZERO_F32);
    let (rs_l, _) = rt_rhodes.process_block(FRAMES_ONE_BEAT_120BPM);
    assert!(rs_l.iter().all(|s| s.is_finite()));
    let (rl_mute, rr_mute) = rt_rhodes.process_block(FRAMES_100MS);
    let rhodes_vol_mute_rms = rms_slice(&rl_mute).max(rms_slice(&rr_mute));

    let step_graph = compile_clean_graph(
        "bpm: 120\nmastering: #raw\nautomix: off\nsyn = Synth(gain: -6db, release: 5ms)\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\nwob * 0.5 -> syn.gain\n\
         #s1 1bar {\n    syn [C4 _ C4(gain: -18db) D4]\n}\nsong {\n    #s1\n}\n",
    );
    let mut rt_step = AudioRuntime::new(SR_48K);
    rt_step.load_graph(step_graph, false);
    rt_step.play();
    let (sw_l, _) = rt_step.process_block(FRAMES_ONE_BEAT_120BPM);
    assert!(rms_slice(&sw_l) > MIN_RECOVERY_RMS);
    rt_step.update_parameter_live("syn", PORT_GAIN, ZERO_F32);
    let (ss_l, _) = rt_step.process_block(FRAMES_ONE_BEAT_120BPM);
    assert!(ss_l.iter().all(|s| s.is_finite()));
    let (s_lock_l, s_lock_r) = rt_step.process_block(FRAMES_ONE_BEAT_120BPM);
    let (s_rel_l, s_rel_r) = rt_step.process_block(FRAMES_ONE_BEAT_120BPM);
    let post_live_mute_lock_rms = rms_slice(&s_lock_l).max(rms_slice(&s_lock_r));
    let post_live_mute_restore_rms = rms_slice(&s_rel_l).max(rms_slice(&s_rel_r));

    assert!(
        rhodes_vol_mute_rms < MAX_LIVE_MUTE_RMS
            && post_live_mute_lock_rms < MAX_STEP_LOCK_MUTE_RMS
            && post_live_mute_restore_rms < MAX_STEP_LOCK_MUTE_RMS,
        "R16-F03 `update_parameter_live` failed: rhodes_vol_mute_rms={rhodes_vol_mute_rms:.7}, post_live_mute_lock_rms={post_live_mute_lock_rms:.7}, post_live_mute_restore_rms={post_live_mute_restore_rms:.7}"
    );
}

fn configure_multivoice_chord_synth(node: &mut SynthNode, sample_rate: f32) {
    node.activate_impl(f64::from(sample_rate), BLOCK_FRAMES_64);
    for &(k, v) in CHORD_SYNTH_PRESET_PARAMS {
        node.set_parameter(k, DataValue::Control(v));
    }
}

#[must_use]
fn chord_phrase_midi_events(block_idx: usize) -> Vec<TimedMidiEvent> {
    match block_idx {
        0 => vec![
            note_on(TIMING_0, NOTE_C4, VEL_C4),
            note_on(TIMING_4, NOTE_E4, VEL_E4),
            note_on(TIMING_8, NOTE_G4, VEL_F4),
            note_on(TIMING_12, NOTE_B4, VEL_B4),
        ],
        NOTE_SHIFT_BLOCK => vec![
            note_on(TIMING_0, NOTE_D4, VEL_D4),
            note_on(TIMING_8, NOTE_F4, VEL_F4),
        ],
        NOTE_OFF_BLOCK => vec![
            note_off(TIMING_0, NOTE_C4),
            note_off(TIMING_0, NOTE_E4),
            note_off(TIMING_0, NOTE_G4),
            note_off(TIMING_0, NOTE_B4),
            note_off(TIMING_16, NOTE_D4),
            note_off(TIMING_16, NOTE_F4),
        ],
        _ => Vec::new(),
    }
}

#[must_use]
fn render_chord_phrase(
    node: &mut SynthNode,
    sample_rate: f32,
    pool: &mut AudioBufferPool,
) -> Vec<f32> {
    let midi_idx = find_input_port_idx(node, PORT_MIDI);
    let ctx = ProcessContext::new(sample_rate, STEREO_CHANNELS, u64::MAX);
    let mut pcm = Vec::with_capacity(CHORD_PHRASE_BLOCKS * BLOCK_FRAMES_64 * STEREO_CHANNELS);
    for blk in 0..CHORD_PHRASE_BLOCKS {
        let mut batch = node.create_input_batch(pool);
        let midi_evs = chord_phrase_midi_events(blk);
        if !midi_evs.is_empty() {
            batch.set(midi_idx, DataValue::Midi(PooledBuffer::new(midi_evs)), pool);
        }
        let out = node.process_buffer(batch, BLOCK_FRAMES_64, pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            pcm.extend_from_slice(buf.as_raw());
        }
        out.return_to_pool(pool);
    }
    pcm
}

#[test]
fn r16_f04_synth_reset_impl_restores_cutoff_and_resonance_after_midi_cc74_cc71() {
    let mut pool = AudioBufferPool::new();
    for sample_rate in [SR_44K1, SR_48K, SR_96K] {
        let mut fresh = SynthNode::new(SYNTH_VOICES_12);
        configure_multivoice_chord_synth(&mut fresh, sample_rate);
        let pcm_fresh = render_chord_phrase(&mut fresh, sample_rate, &mut pool);
        assert!(
            rms_slice(&pcm_fresh) > MIN_AUDIBLE_RMS,
            "Expected audible reference chord phrase at {sample_rate} Hz"
        );

        let mut used = SynthNode::new(SYNTH_VOICES_12);
        configure_multivoice_chord_synth(&mut used, sample_rate);
        let warmup_pcm = render_chord_phrase(&mut used, sample_rate, &mut pool);
        assert!(warmup_pcm.iter().all(|s| s.is_finite()));
        for (controller, value) in [
            (CC_CUTOFF_74, CC74_LOW_VAL),
            (CC_RESONANCE_71, CC71_HIGH_VAL),
        ] {
            used.handle_midi_event_impl(TimedMidiEvent {
                timing: TIMING_0,
                event: MidiEvent::ControlChange {
                    channel: MIDI_CH_0,
                    controller,
                    value,
                },
            });
        }
        let cc_pcm = render_chord_phrase(&mut used, sample_rate, &mut pool);
        assert!(cc_pcm.iter().all(|s| s.is_finite()));
        used.reset();

        let post_cutoff = used
            .get_parameter("cutoff")
            .and_then(|v| v.as_control())
            .expect("cutoff Control value after reset");
        let post_res = used
            .get_parameter("resonance")
            .and_then(|v| v.as_control())
            .expect("resonance Control value after reset");
        let pcm_reset = render_chord_phrase(&mut used, sample_rate, &mut pool);
        let diff = max_abs_diff(&pcm_reset, &pcm_fresh);

        assert!(
            (post_cutoff - TEST_CUTOFF_2200).abs() < TOL_PARAM_EXACT
                && (post_res - TEST_RESONANCE_035).abs() < TOL_PARAM_EXACT
                && diff == ZERO_F32,
            "R16-F04 `SynthNode::reset()` at {sample_rate} Hz failed to restore CC74/CC71 overrides: cutoff={post_cutoff}, resonance={post_res}, max_abs_diff={diff:.8}"
        );
    }
}

#[must_use]
const fn corrupted_synth_state(bad: f32) -> SynthState {
    SynthState {
        cutoff: bad,
        resonance: bad,
        detune: bad,
        env_mod: bad,
        attack: bad,
        decay: bad,
        sustain: bad,
        release: bad,
        spread: bad,
        drive: bad,
        noise: bad,
        timbre: bad,
        lfo_rate: bad,
        lfo_depth: bad,
        lfo_shape: bad,
        lfo_dest: bad,
        lfo_sync: bad,
        pwm: bad,
        pitch: bad,
        osc1_waveform: bad,
        osc2_waveform: bad,
        osc3_waveform: bad,
        pitch_env_amount: bad,
        pitch_attack: bad,
        pitch_decay: bad,
        pitch_sustain: bad,
        pitch_release: bad,
        pan: bad,
        gain: bad,
    }
}

#[test]
fn r16_f05_synth_apply_state_and_sync_inputs_reject_nan_and_inf_across_all_fields() {
    let mut syn = SynthNode::new(SYNTH_VOICES_8);
    syn.activate_impl(f64::from(SR_48K), BLOCK_FRAMES_64);
    let param_ports: Vec<(usize, String)> = syn
        .definition()
        .inputs
        .into_iter()
        .enumerate()
        .filter(|(_, p)| p.name != PORT_MIDI)
        .map(|(i, p)| (i, p.name))
        .collect();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        syn.apply_synth_state(&corrupted_synth_state(bad));
        for (_, key) in &param_ports {
            let val = syn
                .get_parameter(key)
                .and_then(|v| v.as_control())
                .unwrap_or_else(|| panic!("Expected Control value for `{key}`"));
            assert!(
                val.is_finite(),
                "R16-F05 `apply_synth_state({bad})` left `{key}` non-finite: {val}"
            );
        }
    }

    let mut syn2 = SynthNode::new(SYNTH_VOICES_8);
    syn2.activate_impl(f64::from(SR_48K), BLOCK_FRAMES_64);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, u64::MAX);
    let midi_idx = find_input_port_idx(&syn2, PORT_MIDI);
    let mut b_bad = syn2.create_input_batch(&mut pool);
    b_bad.set(
        midi_idx,
        DataValue::Midi(PooledBuffer::new(vec![note_on(TIMING_0, NOTE_C4, VEL_C4)])),
        &mut pool,
    );
    for (idx, (port_idx, _)) in param_ports.iter().enumerate() {
        let bad = match idx % BAD_VAL_MODULO {
            0 => f32::NAN,
            1 => f32::INFINITY,
            _ => f32::NEG_INFINITY,
        };
        b_bad.set(*port_idx, DataValue::Control(bad), &mut pool);
    }
    let out_bad = syn2.process_buffer(b_bad, BLOCK_FRAMES_64, &mut pool, &ctx);
    if let Some(DataValue::Audio(buf)) = out_bad.get(0) {
        assert!(
            buf.as_raw().iter().all(|s| s.is_finite()),
            "R16-F05 non-finite DataBatch control inputs produced non-finite audio samples"
        );
    }
    out_bad.return_to_pool(&mut pool);

    for (_, key) in &param_ports {
        let got = syn2
            .get_parameter(key)
            .and_then(|v| v.as_control())
            .unwrap_or_else(|| panic!("Expected Control value for `{key}`"));
        assert!(
            got.is_finite(),
            "R16-F05 `sync_parameters_from_inputs` poisoned `{key}` with {got}"
        );
    }

    syn2.set_parameter("cutoff", DataValue::Control(TEST_CUTOFF_2400));
    syn2.set_parameter("resonance", DataValue::Control(TEST_RESONANCE_025));
    syn2.set_parameter("drive", DataValue::Control(TEST_DRIVE_010));
    let mut rec_pcm = Vec::new();
    for _ in 0..RECOVERY_BLOCKS {
        let b_ok = syn2.create_input_batch(&mut pool);
        let out_ok = syn2.process_buffer(b_ok, BLOCK_FRAMES_64, &mut pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out_ok.get(0) {
            rec_pcm.extend_from_slice(buf.as_raw());
        }
        out_ok.return_to_pool(&mut pool);
    }
    assert!(
        rec_pcm.iter().all(|s| s.is_finite()) && rms_slice(&rec_pcm) > MIN_RECOVERY_RMS,
        "R16-F05 post-NaN SynthNode recovery failed: rms={:.6}",
        rms_slice(&rec_pcm)
    );
}

#[test]
fn r16_f06_parser_accepts_identifier_like_macro_names_such_as_filter_and_fx() {
    for macro_name in ["filter", "filt", "fx", "mod", "synth", "sample"] {
        let script = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             syn = Saw(cutoff: 1000hz, env_mod: 0)\n\
             macro {macro_name} = 0.5 {{\n    syn.cutoff: 200hz..4000hz\n}}\n\
             #s1 1bar {{\n    {macro_name} = 0.0\n    syn [C3:1bar]\n}}\n\
             #s2 1bar {{\n    {macro_name} = 1.0\n    syn [C3:1bar]\n}}\n\
             song {{\n    #s1\n    #s2\n}}\n"
        );
        let (left, _, _) = compile_clean_and_render(&script, FOUR_SECS);
        let s1_hf = hf_diff_rms(window_slice(&left, MACRO_S1_START_S, MACRO_S1_END_S));
        let s2_hf = hf_diff_rms(window_slice(&left, MACRO_S2_START_S, MACRO_S2_END_S));
        assert!(
            s2_hf > s1_hf * MIN_MACRO_HF_BOOST,
            "R16-F06 `macro {macro_name}` failed to open cutoff: s1_hf={s1_hf:.5}, s2_hf={s2_hf:.5}"
        );
    }
}
