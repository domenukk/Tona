//! Integration tests for `Tona` external plugin hosting (Track L.4).
//!
//! Covers:
//! - Declaration syntax: `diva = Clap("Diva.clap")`, `serum = Vst3("Serum.vst3")`
//! - Inline configuration: `serum_configured = Vst3("Serum.vst3", param_mod_id: 12)`
//! - Extension auto-detection in `resolve_external_plugin_constructor` (`.clap` -> `Clap`, `.vst3` -> `SandboxedVst3`)
//! - Headless fallback compiler warning `W011` when binary is missing
//! - Parameter automation by ID (`serum.param(12) = 0.85`, `serum.p12 = 0.85`)
//! - Pipe modulation (`lfo * 0.4 -> serum.param(12)`)
//! - Note and MIDI event scheduling and rendering through `AudioRuntime`

use tonalang::{
    capabilities::MissingPolicy,
    compile, compile_with_missing_policy,
    evaluator::routing_graph::resolve_external_plugin_constructor,
    runtime::AudioRuntime,
    types::{
        DiagnosticCode,
        constants::{
            MODULE_CLAP, MODULE_VST3, SEVERITY_ERROR, diagnostics::DIAG_PLUGIN_BINARY_NOT_FOUND,
        },
    },
};

#[test]
fn test_tona_external_plugin_declaration_and_compilation() {
    let script = r#"
diva = Clap("Diva.clap")
serum = Vst3("Serum.vst3")
auto_eq = Vst3("Pro-Q3.vst3")
auto_clap = Clap("FabFilter.clap")
serum_configured = Vst3("Serum.vst3", param_mod_id: 12)

diva -> out
serum -> out
auto_eq -> out
auto_clap -> out
serum_configured -> out
"#;

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("Compilation should produce graph: {:?}", res.diagnostics));

    let diva_node = graph.nodes.get("diva").expect("diva node must exist");
    assert_eq!(diva_node.module_type, MODULE_CLAP);
    assert_eq!(
        diva_node
            .params
            .get("plugin_path")
            .and_then(serde_json::Value::as_str),
        Some("Diva.clap")
    );

    let serum_node = graph.nodes.get("serum").expect("serum node must exist");
    assert_eq!(serum_node.module_type, MODULE_VST3);
    assert_eq!(
        serum_node
            .params
            .get("plugin_path")
            .and_then(serde_json::Value::as_str),
        Some("Serum.vst3")
    );

    let auto_eq_node = graph.nodes.get("auto_eq").expect("auto_eq node must exist");
    assert_eq!(auto_eq_node.module_type, MODULE_VST3);
    assert_eq!(
        auto_eq_node
            .params
            .get("plugin_path")
            .and_then(serde_json::Value::as_str),
        Some("Pro-Q3.vst3")
    );

    let auto_clap_node = graph
        .nodes
        .get("auto_clap")
        .expect("auto_clap node must exist");
    assert_eq!(auto_clap_node.module_type, MODULE_CLAP);
    assert_eq!(
        auto_clap_node
            .params
            .get("plugin_path")
            .and_then(serde_json::Value::as_str),
        Some("FabFilter.clap")
    );

    let serum_cfg_node = graph
        .nodes
        .get("serum_configured")
        .expect("serum_configured node must exist");
    assert_eq!(serum_cfg_node.module_type, MODULE_VST3);
    assert_eq!(
        serum_cfg_node
            .params
            .get("param_mod_id")
            .and_then(serde_json::Value::as_f64),
        Some(12.0)
    );

    assert_eq!(
        resolve_external_plugin_constructor("", "Plugin", Some("Pro-Q3.vst3")),
        Some((MODULE_VST3, "Pro-Q3.vst3".to_string()))
    );
    assert_eq!(
        resolve_external_plugin_constructor("", "Plugin", Some("FabFilter.clap")),
        Some((MODULE_CLAP, "FabFilter.clap".to_string()))
    );
}

#[test]
fn test_tona_plugin_missing_binary_fallback_warning() {
    let script = r#"
missing_vst = Vst3("/non/existent/path/plugin.vst3")
missing_vst -> out
"#;

    let err_res = compile(script);
    assert!(
        err_res.graph.is_none()
            && err_res.diagnostics.iter().any(|d| {
                d.severity == SEVERITY_ERROR
                    && d.code == Some(DiagnosticCode::HostCapabilityUnavailable)
            }),
        "Missing plugin must reject by default (SPEC §21.2): {:?}",
        err_res.diagnostics
    );

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    assert!(
        res.graph.is_some(),
        "Graph must be generated under --missing=replace: {:?}",
        res.diagnostics
    );

    let has_w011 = res
        .diagnostics
        .iter()
        .any(|d| d.message.contains(DIAG_PLUGIN_BINARY_NOT_FOUND) || d.message.contains("W011"));
    assert!(
        has_w011,
        "Compiler must emit W011 warning for missing plugin binary under --missing=replace: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_tona_plugin_parameter_automation_and_modulation() {
    let script = r#"
serum = Vst3("Serum.vst3")
lfo = Lfo(rate: 2hz)

lfo * 0.4 -> serum.param(12)

#main 1bar {
    serum.param(12) = 0.85
    serum.p15 = 0.60
    serum [C4:1beat _:3beats]
}
"#;

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("Compilation must succeed: {:?}", res.diagnostics));

    let serum_node = graph.nodes.get("serum").expect("serum node must exist");
    assert_eq!(
        serum_node
            .params
            .get("p12")
            .and_then(serde_json::Value::as_f64),
        Some(0.85)
    );
    assert_eq!(
        serum_node
            .params
            .get("p15")
            .and_then(serde_json::Value::as_f64),
        Some(0.60)
    );

    let mod_wire = graph
        .connections
        .iter()
        .find(|c| c.target_id == "serum" && c.is_modulation);
    assert!(mod_wire.is_some(), "Modulation wire must connect to serum");
    let wire = mod_wire.unwrap();
    assert_eq!(wire.source_id, "lfo");
    assert_eq!(wire.target_param.as_deref(), Some("p12"));
    assert!((wire.mod_amount.unwrap_or(0.0) - 0.4).abs() < 1e-6);
}

#[test]
fn test_tona_plugin_midi_and_audio_routing() {
    let script = r#"
bpm: 120
serum = Vst3("dummy_vst3.vst3")
diva = Clap("dummy_clap.clap")

#main 1bar {
    serum [C4:1beat@0.9 _:3beats]
    diva [A3:2beats@0.8 _:2beats]
}
"#;

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("Graph must be compiled: {:?}", res.diagnostics));
    assert_eq!(graph.events.len(), 2);
    assert_eq!(graph.events[0].event_type, "note_on");
    assert_eq!(graph.events[0].target_id, "serum");
    assert_eq!(graph.events[1].event_type, "note_on");
    assert_eq!(graph.events[1].target_id, "diva");

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    let mut out_l = vec![0.0f32; 512];
    let mut out_r = vec![0.0f32; 512];

    for _ in 0..10 {
        runtime.process(&mut out_l, &mut out_r);
    }

    // Audio should process cleanly and be finite
    for (l, r) in out_l.iter().zip(out_r.iter()) {
        assert!(l.is_finite());
        assert!(r.is_finite());
    }
}

#[test]
fn test_plugin_named_parameter_reflection() {
    // 1. Direct descriptor reflection inspection on SandboxedVst3Node and ClapNode
    let vst_node =
        audio_engine::modules::vst3::SandboxedVst3Node::new("dummy_vst3.vst3".to_string());
    assert!(
        !vst_node.param_descriptors.is_empty(),
        "SandboxedVst3Node must contain parameter descriptors"
    );
    assert_eq!(vst_node.param_name_to_id.get("gain"), Some(&0));
    assert_eq!(vst_node.param_name_to_id.get("cutoff"), Some(&1));
    assert_eq!(vst_node.param_name_to_id.get("resonance"), Some(&2));

    let clap_node = audio_engine::modules::clap_host::ClapNode::new("dummy_clap.clap");
    assert!(
        !clap_node.param_descriptors.is_empty(),
        "ClapNode must contain parameter descriptors"
    );
    assert_eq!(clap_node.param_name_to_id.get("gain"), Some(&0));
    assert_eq!(clap_node.param_name_to_id.get("cutoff"), Some(&1));
    assert_eq!(clap_node.param_name_to_id.get("resonance"), Some(&2));

    // 2. Compilation and AST binding of named parameters and modulation pipes
    let script = r#"
serum = Vst3("dummy_vst3.vst3")
diva = Clap("dummy_clap.clap")
lfo = Lfo(rate: 2hz)

lfo * 0.5 -> serum.gain
lfo * 0.3 -> diva.param("cutoff")

#main 1bar {
    serum.param("gain") = 0.85
    serum.cutoff = 1500hz
    diva.res = 0.75
    serum [C4:1beat _:3beats]
    diva [A3:1beat _:3beats]
}
"#;

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let graph = res.graph.unwrap_or_else(|| {
        panic!(
            "Script with named plugin parameter access must compile: {:?}",
            res.diagnostics
        )
    });

    let serum_node = graph.nodes.get("serum").expect("serum node must exist");
    assert_eq!(
        serum_node
            .params
            .get("p0")
            .and_then(serde_json::Value::as_f64),
        Some(0.85),
        "serum.param(\"gain\") = 0.85 must resolve to p0"
    );
    assert_eq!(
        serum_node
            .params
            .get("p1")
            .and_then(serde_json::Value::as_f64),
        Some(1500.0),
        "serum.cutoff = 1500hz must resolve to p1"
    );

    let diva_node = graph.nodes.get("diva").expect("diva node must exist");
    assert_eq!(
        diva_node
            .params
            .get("p2")
            .and_then(serde_json::Value::as_f64),
        Some(0.75),
        "diva.res = 0.75 must resolve to p2"
    );

    // Verify modulation wires and parameter targets in serialized graph
    let (serialized, name_to_id) =
        tonalang::audio_engine_bridge::compile_to_serialized_graph(&graph);
    let serum_id = *name_to_id
        .get("serum")
        .expect("serum NodeId must be in serialized graph");
    let diva_id = *name_to_id
        .get("diva")
        .expect("diva NodeId must be in serialized graph");

    let serum_snode = serialized
        .nodes
        .get(&serum_id)
        .expect("SerializedNode for serum must exist");
    assert_eq!(
        serum_snode.parameters.get("param_mod_id").copied(),
        Some(0.0),
        "lfo -> serum.gain must set param_mod_id = 0 on SandboxedVst3Node"
    );

    let diva_snode = serialized
        .nodes
        .get(&diva_id)
        .expect("SerializedNode for diva must exist");
    assert_eq!(
        diva_snode.parameters.get("param_mod_id").copied(),
        Some(1.0),
        "lfo -> diva.param(\"cutoff\") must set param_mod_id = 1 on ClapNode"
    );

    assert!(
        serialized
            .wires
            .iter()
            .any(|w| w.target_node == serum_id && w.target_port == "param_mod_in"),
        "Modulation wire must connect to SandboxedVst3Node param_mod_in port"
    );
    assert!(
        serialized
            .wires
            .iter()
            .any(|w| w.target_node == diva_id && w.target_port == "param_mod_in"),
        "Modulation wire must connect to ClapNode param_mod_in port"
    );
}

#[test]
fn test_plugin_sample_accurate_param_modulation_points() {
    use audio_engine::modules::plugin_host_common::{
        PluginParamDescriptor, build_param_name_map, default_mock_plugin_descriptors,
        resolve_plugin_param_name, to_snake_case,
    };

    // 1. Verify snake_case normalization and name resolution
    assert_eq!(to_snake_case("Master Gain"), "master_gain");
    assert_eq!(to_snake_case("Filter Cutoff Freq"), "filter_cutoff_freq");
    assert_eq!(to_snake_case("Osc1-Pitch"), "osc1_pitch");

    let default_descs = default_mock_plugin_descriptors();
    assert_eq!(default_descs.len(), 8);
    let default_map = build_param_name_map(&default_descs);
    assert_eq!(resolve_plugin_param_name(&default_map, "gain"), Some(0));
    assert_eq!(resolve_plugin_param_name(&default_map, "cutoff"), Some(1));
    assert_eq!(
        resolve_plugin_param_name(&default_map, "resonance"),
        Some(2)
    );

    let descriptors = vec![
        PluginParamDescriptor::new(0, "Master Gain", 0.0, 1.0, 0.8),
        PluginParamDescriptor::new(1, "Filter Cutoff Freq", 20.0, 20000.0, 1200.0),
        PluginParamDescriptor::new(2, "Osc1-Pitch", -24.0, 24.0, 0.0),
    ];
    let name_map = build_param_name_map(&descriptors);
    assert_eq!(resolve_plugin_param_name(&name_map, "master_gain"), Some(0));
    assert_eq!(
        resolve_plugin_param_name(&name_map, "filter_cutoff_freq"),
        Some(1)
    );
    assert_eq!(resolve_plugin_param_name(&name_map, "osc1_pitch"), Some(2));
    assert_eq!(resolve_plugin_param_name(&name_map, "p0"), Some(0));
    assert_eq!(resolve_plugin_param_name(&name_map, "p1"), Some(1));
    assert_eq!(resolve_plugin_param_name(&name_map, "param_2"), Some(2));

    // 2. Sub-block sample-accurate modulation point calculations
    // Sub-block stride = 16 frames. Over a 64-frame block:
    let frames = 64usize;
    let stride = 16usize;
    let point_count = frames.div_ceil(stride);
    assert_eq!(
        point_count, 4,
        "64 frames with stride 16 must yield 4 modulation points"
    );

    // Ramp from 0.0 to 1.0 over 64 frames
    let ramp: Vec<f32> = (0..frames).map(|i| i as f32 / frames as f32).collect();
    let sample_points: Vec<(usize, f64)> = (0..point_count)
        .map(|step| {
            let offset = (step * stride).min(frames.saturating_sub(1));
            let val = ramp[offset] as f64;
            (offset, val)
        })
        .collect();

    assert_eq!(sample_points.len(), 4);
    assert_eq!(sample_points[0], (0, 0.0));
    assert_eq!(sample_points[1], (16, 0.25));
    assert_eq!(sample_points[2], (32, 0.50));
    assert_eq!(sample_points[3], (48, 0.75));

    // 3. End-to-end AudioRuntime rendering with audio-rate LFO modulating plugin parameter
    let script = r#"
bpm: 120
vst = Vst3("dummy_vst3.vst3")
lfo = Lfo(rate: 8hz, depth: 0.8)

lfo * 0.5 -> vst.gain

#main 1bar {
    vst [C4:2beats@0.9 _:2beats]
}
"#;

    let res = compile_with_missing_policy(script, MissingPolicy::Replace);
    let graph = res.graph.unwrap_or_else(|| {
        panic!(
            "LFO-modulated VST3 script must compile: {:?}",
            res.diagnostics
        )
    });

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);

    let mut out_l = vec![0.0f32; 512];
    let mut out_r = vec![0.0f32; 512];

    for _ in 0..10 {
        runtime.process(&mut out_l, &mut out_r);
    }

    for (l, r) in out_l.iter().zip(out_r.iter()) {
        assert!(l.is_finite(), "Output L must be finite");
        assert!(r.is_finite(), "Output R must be finite");
    }
}

#[test]
fn test_tona_self_hosted_clap_and_vst3_spawn_and_zero_w011_compilation() {
    use audio_engine::modules::plugin_host_common::resolve_plugin_path;
    use tonalang::lens::spawn_instrument_in_script;

    let base = "bpm: 128\n";
    let with_clap = spawn_instrument_in_script(base, "tonarack_clap", "Clap")
        .expect("spawn Clap instrument")
        .new_source;
    assert!(
        with_clap.contains("tonarack_clap = Clap(\"TonaRack.clap\")"),
        "Expected Clap(\"TonaRack.clap\") in spawned script:\n{with_clap}"
    );

    let with_both = spawn_instrument_in_script(&with_clap, "tonarack_vst3", "Vst3")
        .expect("spawn Vst3 instrument")
        .new_source;
    assert!(
        with_both.contains("tonarack_vst3 = Vst3(\"TonaRack.vst3\")"),
        "Expected Vst3(\"TonaRack.vst3\") in spawned script:\n{with_both}"
    );

    assert!(
        resolve_plugin_path("TonaRack.clap").is_some(),
        "resolve_plugin_path(\"TonaRack.clap\") must resolve installed TonaRack CLAP binary"
    );
    assert!(
        resolve_plugin_path("TonaRack.vst3").is_some(),
        "resolve_plugin_path(\"TonaRack.vst3\") must resolve installed TonaRack VST3 binary"
    );

    let res = compile(
        r#"tonarack_clap = Clap("TonaRack.clap")
tonarack_vst3 = Vst3("TonaRack.vst3")
"#,
    );
    assert!(res.graph.is_some(), "Compiled graph must be produced");
    let has_w011 = res
        .diagnostics
        .iter()
        .any(|d| d.message.contains(DIAG_PLUGIN_BINARY_NOT_FOUND) || d.message.contains("W011"));
    assert!(
        !has_w011,
        "Expected zero W011 diagnostics for installed TonaRack.clap & TonaRack.vst3, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_tona_studio_offline_render_master_and_stems_for_tonarack_vst3_and_clap() {
    use tonalang::{
        ffi_offline_render::{
            OfflineRenderDefaults, OfflineRenderRequest, decode_wav_bytes_to_sample_buffer,
            render_offline_audio_window,
        },
        lens::extract_document_lens,
    };

    let source = r#"
bpm: 120

tonarack_vst3 = Vst3("TonaRack.vst3", cutoff: 600hz, res: 0.45, detune: 0.25, drive: 0.30)
tonarack_clap = Clap("TonaRack.clap", cutoff: 800hz, res: 0.35, detune: 0.20, drive: 0.25)
lfo = Lfo(rate: 4hz, depth: 0.85)

lfo * 400hz -> tonarack_vst3.cutoff

#intro 1bar {
    tonarack_vst3 [C3:1beat E3:1beat G3:1beat C4:1beat].vel(0.9)
    tonarack_clap [C4:1beat G4:1beat E4:1beat C5:1beat].vel(0.85)
    tonarack_clap.cutoff 800hz -> 6000hz over 1bar
}
"#;

    let lens = extract_document_lens(source);
    assert!(
        lens.instruments
            .iter()
            .any(|i| i.instrument_id == "tonarack_vst3" && i.module_type == "SandboxedVst3"),
        "Expected tonarack_vst3 (SandboxedVst3) in Studio document lens, got: {:?}",
        lens.instruments
    );
    assert!(
        lens.instruments
            .iter()
            .any(|i| i.instrument_id == "tonarack_clap" && i.module_type == "Clap"),
        "Expected tonarack_clap (Clap) in Studio document lens, got: {:?}",
        lens.instruments
    );

    let empty_samples: Vec<(&String, &tonalang::runtime::SampleBuffer)> = Vec::new();
    let defaults = OfflineRenderDefaults {
        sample_rate: 44_100.0,
        bpm: 120.0,
    };

    // 1. Render Master Mix via Tona Studio's offline render pipeline
    let master_payload = render_offline_audio_window(
        source,
        &lens,
        empty_samples.iter().copied(),
        defaults,
        OfflineRenderRequest {
            duration_seconds: Some(2.0),
            track_id: None,
            bit_depth: Some(16),
            sample_rate: Some(44_100),
            start_beat: None,
            end_beat: None,
            section_name: Some("intro".to_string()),
        },
    );
    assert!(
        master_payload.wav_bytes.starts_with(b"RIFF"),
        "Master WAV export must start with RIFF header"
    );
    let master_decoded = decode_wav_bytes_to_sample_buffer(&master_payload.wav_bytes)
        .expect("Master WAV bytes must decode cleanly");
    assert_eq!(master_decoded.channels, 2);
    let master_peak = master_payload
        .left
        .iter()
        .chain(master_payload.right.iter())
        .fold(0.0_f32, |acc, &s| {
            assert!(s.is_finite(), "Master sample must be finite");
            acc.max(s.abs())
        });
    assert!(
        master_peak > 0.05,
        "Master render of TonaRack.vst3 + TonaRack.clap must be non-silent, got peak={master_peak}"
    );

    // 2. Render Isolated Stem for tonarack_vst3
    let vst3_stem = render_offline_audio_window(
        source,
        &lens,
        empty_samples.iter().copied(),
        defaults,
        OfflineRenderRequest {
            duration_seconds: Some(2.0),
            track_id: Some("tonarack_vst3".to_string()),
            bit_depth: Some(24),
            sample_rate: Some(44_100),
            start_beat: None,
            end_beat: None,
            section_name: None,
        },
    );
    let vst3_peak = vst3_stem
        .left
        .iter()
        .chain(vst3_stem.right.iter())
        .fold(0.0_f32, |acc, &s| {
            assert!(s.is_finite(), "VST3 stem sample must be finite");
            acc.max(s.abs())
        });
    assert!(
        vst3_peak > 0.05,
        "Isolated tonarack_vst3 stem render must be non-silent, got peak={vst3_peak}"
    );
    let vst3_stereo_diff = vst3_stem
        .left
        .iter()
        .zip(vst3_stem.right.iter())
        .any(|(l, r)| (l - r).abs() > 1e-4);
    assert!(
        vst3_stereo_diff,
        "TonaRack.vst3 stem must produce real stereo spread (left != right)"
    );

    // 3. Render Isolated Stem for tonarack_clap
    let clap_stem = render_offline_audio_window(
        source,
        &lens,
        empty_samples.iter().copied(),
        defaults,
        OfflineRenderRequest {
            duration_seconds: Some(2.0),
            track_id: Some("tonarack_clap".to_string()),
            bit_depth: Some(24),
            sample_rate: Some(44_100),
            start_beat: None,
            end_beat: None,
            section_name: None,
        },
    );
    let clap_peak = clap_stem
        .left
        .iter()
        .chain(clap_stem.right.iter())
        .fold(0.0_f32, |acc, &s| {
            assert!(s.is_finite(), "CLAP stem sample must be finite");
            acc.max(s.abs())
        });
    assert!(
        clap_peak > 0.05,
        "Isolated tonarack_clap stem render must be non-silent, got peak={clap_peak}"
    );
    let clap_stereo_diff = clap_stem
        .left
        .iter()
        .zip(clap_stem.right.iter())
        .any(|(l, r)| (l - r).abs() > 1e-4);
    assert!(
        clap_stereo_diff,
        "TonaRack.clap stem must produce real stereo spread (left != right)"
    );
}
