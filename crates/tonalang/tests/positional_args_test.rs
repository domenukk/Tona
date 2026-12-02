//! SPEC §8.2: positional arguments bind, in order, to the module's declared parameter order
//! from the module registry. A call spelled like a parameter binds it first; a `#tag` is an
//! ordinary positional value; extra positionals and positional+named duplicates are errors.
//!
//! Each binding test compiles the positional form and the equivalent named form and requires
//! identical device parameters, so engine-side value shaping applies to both alike.

use std::collections::BTreeMap;

use audio_engine::modules::{
    ModuleRegistry,
    names::{
        MODULE_AMPLIFIER, MODULE_DISTORTION, MODULE_LOW_PASS, MODULE_NOISE, MODULE_POLY_SYNTH,
        MODULE_REVERB, MODULE_TAPE_EFFECT, PARAM_CUTOFF, PARAM_GAIN, PARAM_PAN,
    },
};
use tonalang::{
    compile,
    types::{
        CompiledGraph,
        constants::{PARAM_WAVEFORM, SEVERITY_ERROR, WAVE_PULSE, WAVE_SINE},
    },
};

const PAN_POSITION: f64 = -0.3;
const PAN_TOLERANCE: f64 = 1e-6;
const TOO_MANY_POSITIONAL: &str = "Too many positional arguments";
const GIVEN_TWICE: &str = "given both positionally and by name";
/// A standalone constructor binding (`fx = pan(0.5)`).
const BINDING: &str = "fx";

/// The parameters of one device node, with keys sorted and values rendered, for comparison.
type DeviceParams = BTreeMap<String, String>;

fn script(declaration: &str) -> String {
    format!(
        r#"bpm: 120
automix: off
{declaration}
#a 1bar {{
    lead [C4 _ _ _]
}}
"#
    )
}

fn compile_errors(declaration: &str) -> Vec<String> {
    compile(&script(declaration))
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(ToString::to_string)
        .collect()
}

fn graph_of(declaration: &str) -> CompiledGraph {
    let errors = compile_errors(declaration);
    assert!(
        errors.is_empty(),
        "unexpected errors in `{declaration}`: {errors:?}"
    );
    compile(&script(declaration))
        .graph
        .expect("script should compile to a graph")
}

/// The parameters of every `module` node in the compiled graph, sorted.
fn device_params(declaration: &str, module: &str) -> Vec<DeviceParams> {
    let graph = graph_of(declaration);
    let mut devices: Vec<DeviceParams> = graph
        .nodes
        .values()
        .filter(|node| node.module_type == module)
        .map(|node| {
            node.params
                .iter()
                .map(|(key, value)| (key.clone(), value.to_string()))
                .collect()
        })
        .collect();
    devices.sort();
    assert!(
        !devices.is_empty(),
        "`{declaration}` has no `{module}` node"
    );
    devices
}

fn assert_same_binding(positional: &str, named: &str, module: &str) {
    assert_eq!(
        device_params(positional, module),
        device_params(named, module),
        "`{positional}` must bind like `{named}`"
    );
}

#[test]
fn reverb_positional_binds_mix() {
    assert_same_binding(
        "lead = Saw().reverb(0.4)",
        "lead = Saw().reverb(mix: 0.4)",
        MODULE_REVERB,
    );
}

#[test]
fn tape_positional_binds_drive() {
    assert_same_binding(
        "lead = Saw().tape(0.3)",
        "lead = Saw().tape(drive: 0.3)",
        MODULE_TAPE_EFFECT,
    );
}

#[test]
fn tag_is_an_ordinary_positional_value() {
    assert_same_binding(
        "lead = Saw().distortion(#tube, 0.3)",
        "lead = Saw().distortion(mode: #tube, drive: 0.3)",
        MODULE_DISTORTION,
    );
}

#[test]
fn call_spelled_like_a_parameter_binds_it_first() {
    let graph = graph_of(&format!(
        r#"lead = Saw()
{BINDING} = pan({PAN_POSITION})"#
    ));
    let amplifier = &graph.nodes[BINDING];
    assert_eq!(amplifier.module_type, MODULE_AMPLIFIER);
    let pan = amplifier
        .params
        .get(PARAM_PAN)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("`pan(x)` must set pan: {:?}", amplifier.params));
    assert!((pan - PAN_POSITION).abs() < PAN_TOLERANCE, "pan = {pan}");
    assert!(
        !amplifier.params.contains_key(PARAM_GAIN),
        "`pan(x)` must not set gain: {:?}",
        amplifier.params
    );
}

#[test]
fn extra_positional_argument_is_an_error() {
    let declared = ModuleRegistry::default()
        .get_positional_parameters(MODULE_REVERB)
        .len();
    let args = vec!["0.4"; declared + 1].join(", ");
    let errors = compile_errors(&format!("lead = Saw().reverb({args})"));
    assert!(
        errors.iter().any(|e| e.contains(TOO_MANY_POSITIONAL)),
        "expected a too-many-positional error, got {errors:?}"
    );
}

#[test]
fn parameter_given_positionally_and_by_name_is_an_error() {
    let errors = compile_errors("lead = Saw().reverb(0.4, mix: 0.5)");
    assert!(
        errors.iter().any(|e| e.contains(GIVEN_TWICE)),
        "expected a duplicate-parameter error, got {errors:?}"
    );
}

#[test]
fn let_declaration_constructors_bind_positionals_and_waveforms() {
    assert_same_binding(
        "lead = Noise(#pink)",
        "lead = Noise(color: #pink)",
        MODULE_NOISE,
    );
    let sine = graph_of("lead = Sine()");
    assert_eq!(
        sine.nodes["lead"]
            .params
            .get(PARAM_WAVEFORM)
            .and_then(serde_json::Value::as_str),
        Some(WAVE_SINE),
    );
    let square = graph_of("lead = Square()");
    assert_eq!(
        square.nodes["lead"]
            .params
            .get(PARAM_WAVEFORM)
            .and_then(serde_json::Value::as_str),
        Some(WAVE_PULSE),
    );
    let pan_decl = graph_of(&format!(
        r#"lead = Saw()
{BINDING} = pan({PAN_POSITION})"#
    ));
    let pan = pan_decl.nodes[BINDING]
        .params
        .get(PARAM_PAN)
        .and_then(serde_json::Value::as_f64)
        .expect("fx = pan(x) must set pan");
    assert!((pan - PAN_POSITION).abs() < PAN_TOLERANCE, "pan = {pan}");

    let dup_errors = compile_errors(
        r#"lead = Saw()
fx = Reverb(0.4, mix: 0.5)"#,
    );
    assert!(
        dup_errors.iter().any(|e| e.contains(GIVEN_TWICE)),
        "let declaration must reject positional+named duplicates, got {dup_errors:?}"
    );
}

#[test]
fn explicit_stage_path_addresses_stage_even_when_source_declares_parameter() {
    const SOURCE_CUTOFF_HZ: f64 = 600.0;
    const STAGE_CUTOFF_HZ: f64 = 800.0;
    let src = format!(
        r#"bpm: 120
automix: off
lead = Saw(cutoff: 2khz).lpf(1.2khz)
#a 1bar {{
    lead.cutoff = {SOURCE_CUTOFF_HZ}hz
    lead.lpf.cutoff = {STAGE_CUTOFF_HZ}hz
    lead [C4 _ _ _]
}}
"#
    );
    let res = compile(&src);
    let errors: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(ToString::to_string)
        .collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let graph = res.graph.expect("script should compile to a graph");
    let synth_cutoff = graph.nodes["lead"]
        .params
        .get(PARAM_CUTOFF)
        .and_then(serde_json::Value::as_f64);
    assert_eq!(synth_cutoff, Some(SOURCE_CUTOFF_HZ));
    let lpf = graph
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_LOW_PASS)
        .expect("LowPass stage node");
    assert_eq!(
        lpf.params
            .get(PARAM_CUTOFF)
            .and_then(serde_json::Value::as_f64),
        Some(STAGE_CUTOFF_HZ),
    );
    assert_eq!(graph.nodes["lead"].module_type, MODULE_POLY_SYNTH);
}
