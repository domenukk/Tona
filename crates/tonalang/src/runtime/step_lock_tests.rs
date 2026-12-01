//! Step-lock routing: a per-step lock reaches only a port its module really has, resolved once
//! from the spawned node, and is never redirected onto the module's default input.

#![cfg(test)]

use alloc::string::ToString;

use audio_engine::graph::NodeId;
use hashbrown::HashMap;

use super::AudioRuntime;
use crate::types::constants::{
    MODULE_OSCILLATOR, MODULE_POLY_SYNTH, MODULE_SAMPLER, MODULE_WAVETABLE, PARAM_CUTOFF,
    PARAM_DECAY, PARAM_RESONANCE,
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
/// Note the lock rides on; only `DrumMachine` pads look at it.
const LOCK_NOTE: u8 = 60;
const LOCKED_CUTOFF_HZ: f64 = 300.0;
const LOCKED_DECAY_SECS: f64 = 0.2;
const LOCKED_RESONANCE: f64 = 0.6;
const LOCK_TARGET: &str = "lead";

/// A Wavetable has no cutoff port, and its first input is the Control port `freq`,
/// which the old fallback port resolver handed every lock key the module lacks.
const WAVETABLE_SCRIPT: &str = r"
bpm: 120
automix: off
lead = Wavetable(gain: 0.3)
lead > out
lead [C3 E3]/4
";

/// An Oscillator has no envelope (`decay`) port, and its first input is the Control port `freq`.
const OSCILLATOR_SCRIPT: &str = r"
bpm: 120
automix: off
lead = Osc(freq: 440.0)
lead > out
lead [C3 E3]/4
";

/// A `PolySynth` really has a `cutoff` port, so its cutoff locks must keep reaching it.
const POLY_SYNTH_SCRIPT: &str = r"
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, gain: 0.3)
lead > out
lead [C3 E3]/4
";

/// A Sampler's envelope and `resonance` settings are non-input `#[parameter]` fields; its `cutoff`
/// is an input port that, like a constructor's `cutoff: 300hz`, reads values above its normalized
/// range as Hz.
const SAMPLER_SCRIPT: &str = r#"
bpm: 120
automix: off
lead = Sample("assets/samples/vocal_chop_1.wav", gain: 0.3)
lead > out
lead [C3 E3]/4
"#;

fn loaded_runtime(script: &str) -> (AudioRuntime, NodeId) {
    let ws_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .unwrap_or_else(|| std::path::Path::new("."));
    let res = crate::compile_with_base_dir(script, ws_root);
    let Some(graph) = res.graph else {
        panic!("test script must compile: {:?}", res.diagnostics);
    };
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    let Some(&node_id) = runtime.name_to_node_id.get(LOCK_TARGET) else {
        panic!("lock target node must be spawned");
    };
    (runtime, node_id)
}

/// Applies a single step lock `key: value` on [`LOCK_TARGET`] and returns the ports it holds.
fn ports_locked_by(
    script: &str,
    module: &str,
    key: &str,
    value: f64,
) -> Vec<alloc::string::String> {
    let (mut runtime, node_id) = loaded_runtime(script);
    let params = HashMap::from([(key.to_string(), serde_json::Value::from(value))]);
    runtime.apply_step_parameter_locks(LOCK_TARGET, node_id, module, LOCK_NOTE, &params);
    runtime
        .active_step_locks
        .iter()
        .filter(|(locked_node, _)| *locked_node == node_id)
        .map(|(_, port)| port.clone())
        .collect()
}

#[test]
fn cutoff_lock_on_a_module_without_a_cutoff_port_never_reaches_its_default_input() {
    let locked = ports_locked_by(
        WAVETABLE_SCRIPT,
        MODULE_WAVETABLE,
        PARAM_CUTOFF,
        LOCKED_CUTOFF_HZ,
    );
    assert!(
        locked.is_empty(),
        "a cutoff lock on a Wavetable (no cutoff port, no auto-filter) must not touch the node, \
         but it locked {locked:?}"
    );
}

#[test]
fn envelope_lock_on_a_module_without_that_port_never_reaches_its_default_input() {
    let locked = ports_locked_by(
        OSCILLATOR_SCRIPT,
        MODULE_OSCILLATOR,
        PARAM_DECAY,
        LOCKED_DECAY_SECS,
    );
    assert!(
        locked.is_empty(),
        "a decay lock on an Oscillator (no decay port) must not touch the node, but it locked \
         {locked:?}"
    );
}

#[test]
fn cutoff_lock_on_a_module_with_a_cutoff_port_reaches_that_port() {
    let locked = ports_locked_by(
        POLY_SYNTH_SCRIPT,
        MODULE_POLY_SYNTH,
        PARAM_CUTOFF,
        LOCKED_CUTOFF_HZ,
    );
    assert_eq!(
        locked,
        [PARAM_CUTOFF],
        "a PolySynth cutoff lock must land on its own cutoff port"
    );
}

#[test]
fn cutoff_lock_on_a_sampler_reaches_its_cutoff() {
    let locked = ports_locked_by(
        SAMPLER_SCRIPT,
        MODULE_SAMPLER,
        PARAM_CUTOFF,
        LOCKED_CUTOFF_HZ,
    );
    assert_eq!(
        locked,
        [PARAM_CUTOFF],
        "a Sampler cutoff lock in Hz must land on its own cutoff, which reads Hz"
    );
}

#[test]
fn resonance_lock_reaches_a_non_input_parameter_of_that_name() {
    let locked = ports_locked_by(
        SAMPLER_SCRIPT,
        MODULE_SAMPLER,
        PARAM_RESONANCE,
        LOCKED_RESONANCE,
    );
    assert_eq!(
        locked,
        [PARAM_RESONANCE],
        "a Sampler resonance lock must land on its own resonance parameter"
    );
}

#[test]
fn envelope_lock_reaches_a_non_input_parameter_of_that_name() {
    let locked = ports_locked_by(
        SAMPLER_SCRIPT,
        MODULE_SAMPLER,
        PARAM_DECAY,
        LOCKED_DECAY_SECS,
    );
    assert_eq!(
        locked,
        [PARAM_DECAY],
        "a Sampler decay lock must land on its own decay parameter"
    );
}
