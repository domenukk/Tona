//! Integration tests for `Tona` First-Class External Plugin Hosting (Track L.4).
//!
//! Covers:
//! - Canonical track declarations with `Vst3(...)` and `Clap(...)`
//! - Auto-detection of `.clap` vs `.vst3` extension in `resolve_external_plugin_constructor`
//! - Inline constructor configuration (`serum = Vst3("Serum.vst3", param_mod_id: 12)`)
//! - Parameter assignment (`serum.param(12) = 0.85`, `serum.p7 = 0.42`) and pipe modulation (`wobble * 0.4 -> serum.param(12)`)
//! - `W011` compiler diagnostic warning and graceful headless synthesis/pass-through fallback when a plugin binary is absent
//! - End-to-end MIDI note routing (`track [...]`) and audio rendering through `AudioRuntime`

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    capabilities::MissingPolicy,
    compile, compile_with_missing_policy,
    evaluator::routing_graph::resolve_external_plugin_constructor,
    runtime::AudioRuntime,
    types::constants::{MODULE_CLAP, MODULE_VST3, PARAM_PARAM_MOD_ID, PARAM_PLUGIN_PATH},
};

#[test]
fn test_tona_external_plugin_declaration_and_compilation() {
    let script = r#"
bpm: 120
test_clap = Clap("dummy_clap.clap")
diva = Clap("Diva.clap")
serum = Vst3("Serum.vst3", param_mod_id: 12)
auto_eq = Vst3("Pro-Q3.vst3")
auto_clap = Clap("Hive2.clap")

test_clap -> out
diva -> out
serum -> out
auto_eq -> out
auto_clap -> out
"#;

    assert!(
        compile(script).graph.is_none(),
        "Missing plugins must reject under default MissingPolicy::Error"
    );
    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let compiled = res.graph.unwrap_or_else(|| {
        panic!(
            "Tona external plugin declarations must compile under MissingPolicy::Replace: {:?}",
            res.diagnostics
        )
    });

    let test_clap = compiled
        .nodes
        .get("test_clap")
        .expect("test_clap node must exist in compiled graph");
    assert_eq!(test_clap.module_type, MODULE_CLAP);
    assert_eq!(
        test_clap
            .params
            .get(PARAM_PLUGIN_PATH)
            .and_then(|v| v.as_str()),
        Some("dummy_clap.clap")
    );

    let diva = compiled
        .nodes
        .get("diva")
        .expect("diva node must exist in compiled graph");
    assert_eq!(diva.module_type, MODULE_CLAP);
    assert_eq!(
        diva.params.get(PARAM_PLUGIN_PATH).and_then(|v| v.as_str()),
        Some("Diva.clap")
    );

    let serum = compiled
        .nodes
        .get("serum")
        .expect("serum node must exist in compiled graph");
    assert_eq!(serum.module_type, MODULE_VST3);
    assert_eq!(
        serum.params.get(PARAM_PLUGIN_PATH).and_then(|v| v.as_str()),
        Some("Serum.vst3")
    );
    assert_eq!(
        serum
            .params
            .get(PARAM_PARAM_MOD_ID)
            .and_then(|v| v.as_f64()),
        Some(12.0)
    );

    let auto_eq = compiled
        .nodes
        .get("auto_eq")
        .expect("auto_eq node must exist in compiled graph");
    assert_eq!(auto_eq.module_type, MODULE_VST3);
    assert_eq!(
        auto_eq
            .params
            .get(PARAM_PLUGIN_PATH)
            .and_then(|v| v.as_str()),
        Some("Pro-Q3.vst3")
    );

    let auto_clap = compiled
        .nodes
        .get("auto_clap")
        .expect("auto_clap node must exist in compiled graph");
    assert_eq!(auto_clap.module_type, MODULE_CLAP);
    assert_eq!(
        auto_clap
            .params
            .get(PARAM_PLUGIN_PATH)
            .and_then(|v| v.as_str()),
        Some("Hive2.clap")
    );

    assert_eq!(
        resolve_external_plugin_constructor("", "Plugin", Some("Pro-Q3.vst3")),
        Some((MODULE_VST3, "Pro-Q3.vst3".to_string()))
    );
    assert_eq!(
        resolve_external_plugin_constructor("", "Plugin", Some("Hive2.clap")),
        Some((MODULE_CLAP, "Hive2.clap".to_string()))
    );

    // Non-existent binaries like "Serum.vst3" must emit W011 warning rather than aborting compilation.
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.message.contains("W011") && d.message.contains("Serum.vst3")),
        "Expected W011 warning for missing Serum.vst3 binary, got diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_tona_plugin_midi_and_audio_routing() {
    let vst3_script = r#"
bpm: 120
vst = Vst3("dummy_vst3.vst3")

#main 1bar {
    vst [C4:1beat _:3beats]
}
"#;

    let vst3_res = compile_with_missing_policy(vst3_script, MissingPolicy::Replace);
    let compiled_vst3 = vst3_res.graph.unwrap_or_else(|| {
        panic!(
            "VST3 MIDI script should compile: {:?}",
            vst3_res.diagnostics
        )
    });
    let mut rt_vst3 = AudioRuntime::new(48_000.0);
    rt_vst3.load_graph(compiled_vst3, false);
    rt_vst3.play();

    let total_frames = 24_000; // 0.5s at 48kHz (1 beat at 120 BPM)
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];
    rt_vst3.process(&mut left, &mut right);

    assert!(
        left.iter().all(|s| s.is_finite()) && right.iter().all(|s| s.is_finite()),
        "Rendered VST3 audio must be strictly finite"
    );
    let peak_vst3 = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak_vst3 > 1.0e-3,
        "Expected non-silent audio from VST3 instrument playing C4, got peak={peak_vst3}"
    );

    let clap_script = r#"
bpm: 120
clap_inst = Clap("dummy_clap.clap")

#main 1bar {
    clap_inst [A4:1beat _:3beats]
}
"#;

    let clap_res = compile_with_missing_policy(clap_script, MissingPolicy::Replace);
    let compiled_clap = clap_res.graph.unwrap_or_else(|| {
        panic!(
            "CLAP MIDI script should compile: {:?}",
            clap_res.diagnostics
        )
    });
    let mut rt_clap = AudioRuntime::new(48_000.0);
    rt_clap.load_graph(compiled_clap, false);
    rt_clap.play();

    let mut clap_l = vec![0.0_f32; total_frames];
    let mut clap_r = vec![0.0_f32; total_frames];
    rt_clap.process(&mut clap_l, &mut clap_r);

    assert!(
        clap_l.iter().all(|s| s.is_finite()) && clap_r.iter().all(|s| s.is_finite()),
        "Rendered CLAP audio must be strictly finite"
    );
    let peak_clap = clap_l
        .iter()
        .chain(clap_r.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak_clap > 1.0e-3,
        "Expected non-silent audio from CLAP instrument playing A4, got peak={peak_clap}"
    );
}

#[test]
fn test_tona_plugin_parameter_automation_and_modulation() {
    let script = r#"
bpm: 120
serum = Vst3("Serum.vst3")
wobble = Lfo(rate: 2hz, depth: 0.5)

wobble * 0.4 -> serum.param(12)

#main 1bar {
    serum.param(12) = 0.85
    serum.p7 = 0.42
    serum [C3:1beat _:3beats]
}
"#;

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let compiled = res.graph.unwrap_or_else(|| {
        panic!(
            "Plugin parameter automation & modulation must compile: {:?}",
            res.diagnostics
        )
    });
    let serum = compiled
        .nodes
        .get("serum")
        .expect("serum node must exist in compiled graph");
    assert_eq!(
        serum.params.get("p12").and_then(|v| v.as_f64()),
        Some(0.85),
        "serum.param(12) = 0.85 should set p12"
    );
    assert_eq!(
        serum.params.get("p7").and_then(|v| v.as_f64()),
        Some(0.42),
        "serum.p7 = 0.42 should set p7"
    );

    let mod_conn = compiled
        .connections
        .iter()
        .find(|c| c.is_modulation && c.target_id == "serum")
        .expect("Expected modulation connection targeting serum");
    assert_eq!(mod_conn.target_param.as_deref(), Some("p12"));
    assert_eq!(mod_conn.mod_amount, Some(0.4));

    let (serialized, name_to_id) = compile_to_serialized_graph(&compiled);
    let serum_id = *name_to_id
        .get("serum")
        .expect("serum NodeId must be present in serialized graph");
    let serum_snode = serialized
        .nodes
        .get(&serum_id)
        .expect("SerializedNode for serum must exist");
    assert_eq!(
        serum_snode.parameters.get(PARAM_PARAM_MOD_ID).copied(),
        Some(12.0),
        "Modulation targeting serum.param(12) must set param_mod_id = 12.0 on SandboxedVst3Node"
    );
    assert!(
        serialized
            .wires
            .iter()
            .any(|w| w.target_node == serum_id && w.target_port == "param_mod_in"),
        "Modulation wire must connect to SandboxedVst3Node's param_mod_in port, wires: {:?}",
        serialized.wires
    );
}

#[test]
fn test_tona_plugin_multi_out_aux_bus_routing() {
    let script = r#"
bpm: 120
vst = Vst3("dummy_vst3.vst3")
fx1 = Reverb(room: 0.8)
fx2 = Delay(time: 250ms, feedback: 0.5)

vst -> out
vst.aux(1) -> fx1 -> out
vst.aux(2) -> fx2 -> out
"#;

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let compiled = res.graph.unwrap_or_else(|| {
        panic!(
            "Multi-output aux bus routing should compile cleanly: {:?}",
            res.diagnostics
        )
    });

    let (serialized, name_to_id) = compile_to_serialized_graph(&compiled);
    let vst_id = *name_to_id
        .get("vst")
        .expect("vst node must exist in serialized graph");
    let fx1_id = *name_to_id
        .get("fx1")
        .expect("fx1 node must exist in serialized graph");
    let fx2_id = *name_to_id
        .get("fx2")
        .expect("fx2 node must exist in serialized graph");

    let aux1_wire = serialized
        .wires
        .iter()
        .find(|w| w.source_node == vst_id && w.target_node == fx1_id)
        .expect("Expected wire from vst to fx1");
    assert_eq!(
        aux1_wire.source_port, "aux_out_1",
        "Wire from vst to fx1 must tap aux_out_1, got: {}",
        aux1_wire.source_port
    );

    let aux2_wire = serialized
        .wires
        .iter()
        .find(|w| w.source_node == vst_id && w.target_node == fx2_id)
        .expect("Expected wire from vst to fx2");
    assert_eq!(
        aux2_wire.source_port, "aux_out_2",
        "Wire from vst to fx2 must tap aux_out_2, got: {}",
        aux2_wire.source_port
    );
}
