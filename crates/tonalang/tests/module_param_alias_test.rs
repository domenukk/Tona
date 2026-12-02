//! Module parameter aliases: Synth `osc1_type`..`osc3_type` and the classic 2-op FM trio
//! `Fm { carrier, mod_ratio, index }`.
//!
//! Regression: `osc1_type` warned "Unrecognized parameter"; Fm `carrier` mapped to a nonexistent
//! `carrier_freq` input and `mod_ratio` was unknown (both silently dropped); and `index` alone
//! was inaudible because the operator-2 modulator level defaults to 0.

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph, types::constants::SEVERITY_WARNING,
};
use tonalang_test_support::render_with_default_chain;

const SAMPLE_RATE: f32 = 48_000.0;
const RENDER_SECS: f32 = 1.0;
/// Skip the attack before measuring the steady-state spectrum.
const SETTLE_FRAMES: usize = 4_800;
/// FM with `index` must be clearly brighter than the bare carrier sine.
const MIN_INDEX_BRIGHTNESS_RATIO: f64 = 1.5;
const FM_PATCH: &str = "carrier: 1.0, mod_ratio: 3.0, index: 2.0";

/// Compiles a one-node patch and returns (warnings, serialized engine params of `node`).
fn compile_patch(decl: &str, node: &str) -> (Vec<String>, std::collections::HashMap<String, f32>) {
    let script = format!(
        r#"bpm: 120
{decl}
#a 1bar {{
    {node} [C3 _ _ _]
}}
"#
    );
    let result = tonalang::compile(&script);
    let warnings = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_WARNING)
        .map(|d| d.message.to_string())
        .collect();
    let graph = result
        .graph
        .unwrap_or_else(|| panic!("patch must compile: {:?}", result.diagnostics));
    let (serialized, ids) = compile_to_serialized_graph(&graph);
    let params = serialized.nodes[&ids[node]]
        .parameters
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    (warnings, params)
}

/// RMS frequency in Hz: `sr / 2π · rms(Δx) / rms(x)`.
fn rms_frequency(signal: &[f32]) -> f64 {
    let slope_sq: f64 = signal
        .windows(2)
        .map(|p| (f64::from(p[1]) - f64::from(p[0])).powi(2))
        .sum();
    let level_sq: f64 = signal.iter().map(|x| f64::from(*x).powi(2)).sum();
    (slope_sq / level_sq.max(f64::MIN_POSITIVE)).sqrt() * f64::from(SAMPLE_RATE)
        / core::f64::consts::TAU
}

fn render_fm(fields: &str) -> Vec<f32> {
    let script = format!(
        r#"automix: off
mastering: raw
bpm: 120
f = Fm({fields})
#a 1bar {{
    f [C4:1bar].gate(1.0)
}}
"#
    );
    let (left, _right) = render_with_default_chain(&script, SAMPLE_RATE, RENDER_SECS);
    left[SETTLE_FRAMES..].to_vec()
}

#[test]
fn synth_osc_type_aliases_are_recognized_and_mapped() {
    let (warnings, params) = compile_patch(
        "s = Synth(osc1_type: #square, osc2_type: #saw, osc3_type: #sine)",
        "s",
    );
    assert!(
        warnings.is_empty(),
        "no unrecognized-parameter warnings expected: {warnings:?}"
    );
    for waveform in ["osc1_waveform", "osc2_waveform", "osc3_waveform"] {
        assert!(
            params.contains_key(waveform),
            "`{waveform}` must be set: {params:?}"
        );
    }
}

#[test]
fn fm_carrier_mod_ratio_index_aliases_reach_the_engine() {
    let (warnings, params) = compile_patch(&format!("f = Fm({FM_PATCH})"), "f");
    assert!(
        warnings.is_empty(),
        "no unrecognized-parameter warnings expected: {warnings:?}"
    );
    assert_eq!(
        params.get("op1_ratio"),
        Some(&1.0),
        "carrier ratio: {params:?}"
    );
    assert_eq!(
        params.get("op2_ratio"),
        Some(&3.0),
        "modulator ratio: {params:?}"
    );
    assert_eq!(params.get("fm_depth"), Some(&2.0), "index: {params:?}");
    assert_eq!(
        params.get("op2_level"),
        Some(&1.0),
        "index must switch the modulator on: {params:?}"
    );
}

#[test]
fn fm_explicit_modulator_levels_are_kept() {
    let (_, params_2op) = compile_patch("f = Fm(index: 2.0, op2_level: 0.35)", "f");
    assert_eq!(
        params_2op.get("op2_level"),
        Some(&0.35),
        "explicit op2_level must not be overwritten: {params_2op:?}"
    );

    let (_, params_stack) = compile_patch(
        "f = Fm(algo: #stack_plus_sub, index: 2.0, op3_level: 0.5)",
        "f",
    );
    assert!(
        !params_stack.contains_key("op2_level") && params_stack.get("op3_level") == Some(&0.5),
        "explicit operator stack must be untouched: {params_stack:?}"
    );
}

#[test]
fn fm_index_is_audible() {
    let plain_hz = rms_frequency(&render_fm("carrier: 1.0, mod_ratio: 3.0"));
    let fm_hz = rms_frequency(&render_fm(FM_PATCH));
    assert!(
        fm_hz > plain_hz * MIN_INDEX_BRIGHTNESS_RATIO,
        "`index: 2.0` must add FM sidebands: plain {plain_hz:.0} Hz vs FM {fm_hz:.0} Hz"
    );
}
