//! Integration tests for ML.18: Direct track audio features in WGSL shaders (`SPEC.md` §15.2).

use audio_engine::modules::video_out::VideoOutNode;
use tonalang::{compile, runtime::AudioRuntime};

fn assert_valid_wgsl(wgsl: &str) {
    let module = naga::front::wgsl::parse_str(wgsl).unwrap_or_else(|err| {
        panic!(
            "generated WGSL does not parse: {}\n{wgsl}",
            err.emit_to_string(wgsl)
        )
    });
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap_or_else(|err| panic!("generated WGSL does not validate: {err:?}\n{wgsl}"));
}

#[test]
fn test_ml18_example3_rings_shader_compilation_and_wgsl() {
    let script = r"
fn rings(p, t) {
    let d = sd_ring(p.kaleido(6), 0.3 + kick.env * 0.25, 0.01 + hats.flux * 0.02)
    glow(d, 0.02, 1.5) * palette(length(p) - t * 0.1) + starfield(p, t) * acid.rms
}

kick = Drum(#kick, punch: 0.9, decay: 300ms).saturate(0.2)
hats = Drum(#hat_closed, decay: 40ms)
acid = Saw(decay: 200ms).lpf(800hz, res: 0.8, type: #diode).distortion(#tube, 0.3)
visuals = VideoOut(theme: #ultraviolet, bloom: 0.5, width: 1920, height: 1080, shader: rings)
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics for SPEC Example 3 shader, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    let viz_node = graph
        .nodes
        .get("visuals")
        .expect("Expected 'visuals' node in compiled graph");

    let custom_wgsl = viz_node
        .params
        .get("custom_wgsl")
        .and_then(|v| v.as_str())
        .expect("Expected custom_wgsl on visuals node");

    // Verify WGSL contains stem references for kick.env, hats.flux, acid.rms
    assert!(
        custom_wgsl.contains(".envelope"),
        "WGSL must read kick.env via .envelope uniform, found:\n{custom_wgsl}"
    );
    assert!(
        custom_wgsl.contains(".spectral_flux"),
        "WGSL must read hats.flux via .spectral_flux uniform, found:\n{custom_wgsl}"
    );
    assert!(
        custom_wgsl.contains(".rms"),
        "WGSL must read acid.rms via .rms uniform, found:\n{custom_wgsl}"
    );

    // Validate that the generated WGSL compiles with naga
    assert_valid_wgsl(custom_wgsl);
}

#[test]
fn test_ml18_auto_wire_audio_graph_stem_edges() {
    let script = r"
fn rings(p, t) {
    let d = sd_ring(p.kaleido(6), 0.3 + kick.env * 0.25, 0.01 + hats.flux * 0.02)
    glow(d, 0.02, 1.5) * palette(length(p) - t * 0.1) + starfield(p, t) * acid.rms
}

kick = Drum(#kick, punch: 0.9, decay: 300ms).saturate(0.2)
hats = Drum(#hat_closed, decay: 40ms)
acid = Saw(decay: 200ms).lpf(800hz, res: 0.8, type: #diode).distortion(#tube, 0.3)
visuals = VideoOut(theme: #ultraviolet, bloom: 0.5, width: 1920, height: 1080, shader: rings)
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("compiled graph");

    // Verify AudioGraph edges connect kick -> visuals, hats -> visuals, acid -> visuals
    let kick_conn = graph.connections.iter().find(|c| {
        c.source_id == "kick"
            && c.target_id == "visuals"
            && c.target_param.as_deref() == Some("stem_kick")
    });
    assert!(
        kick_conn.is_some(),
        "Expected auto-wired edge from kick -> visuals.stem_kick. All connections: {:?}",
        graph.connections
    );

    let hats_conn = graph.connections.iter().find(|c| {
        c.source_id == "hats"
            && c.target_id == "visuals"
            && c.target_param.as_deref() == Some("stem_hat")
    });
    assert!(
        hats_conn.is_some(),
        "Expected auto-wired edge from hats -> visuals.stem_hat. All connections: {:?}",
        graph.connections
    );

    let acid_conn = graph.connections.iter().find(|c| {
        c.source_id == "acid"
            && c.target_id == "visuals"
            && c.target_param
                .as_deref()
                .is_some_and(|p| p.starts_with("stem_"))
    });
    let all_conns = &graph.connections;
    assert!(
        acid_conn.is_some(),
        "Expected auto-wired edge from acid -> visuals stem port. All connections: {all_conns:?}"
    );
}

#[test]
fn test_ml18_respects_explicit_pipe_routing() {
    let script = r"
fn rings(p, t) {
    glow(0.02, 1.5, 1.0) * lead_stem.rms
}

acid = Saw(decay: 200ms)
visuals = VideoOut(shader: rings)
acid > visuals.stem_lead
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("compiled graph");

    // VideoStemSlot::Lead is port stem_lead (slot index 4)
    let acid_conns: Vec<_> = graph
        .connections
        .iter()
        .filter(|c| c.source_id == "acid" && c.target_id == "visuals")
        .collect();

    assert_eq!(
        acid_conns.len(),
        1,
        "Should only have 1 edge respecting explicit pipe: {acid_conns:?}"
    );
    assert_eq!(
        acid_conns[0].target_param.as_deref(),
        Some("stem_lead"),
        "Explicit visuals.stem_lead pipe must map to stem_lead"
    );

    // Also verify legacy `>> visuals.stem(5)` / `stem5` is rejected as RemovedSpelling
    let legacy = "fn rings(p, t) { glow(0.02, 1.5, 1.0) * stem5.rms }\nacid = Saw(decay: 200ms)\nvisuals = VideoOut(shader: rings)\nacid >> visuals.stem(5)\n";
    let legacy_res = compile(legacy);
    assert!(
        legacy_res
            .diagnostics
            .iter()
            .any(|d| d.code == Some(tonalang::types::DiagnosticCode::RemovedSpelling)),
        "Legacy >> visuals.stem(5) / stem5 must emit RemovedSpelling: {:?}",
        legacy_res.diagnostics
    );
}

#[test]
fn test_ml18_additional_audio_properties() {
    let script = r"
fn viz(p, t) {
    vec3(kick.peak + bass.low + lead.mid + hats.high + acid.centroid)
}

kick = Drum(#kick)
bass = Synth(decay: 200ms)
lead = Saw()
hats = Drum(#hat_closed)
acid = Saw()
visuals = VideoOut(shader: viz)
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("compiled graph");
    let viz_node = graph.nodes.get("visuals").expect("visuals node");
    let custom_wgsl = viz_node
        .params
        .get("custom_wgsl")
        .and_then(|v| v.as_str())
        .expect("custom_wgsl");

    assert!(custom_wgsl.contains(".peak"), "WGSL must contain .peak");
    assert!(
        custom_wgsl.contains(".sub_energy"),
        "WGSL must contain .sub_energy (from .low)"
    );
    assert!(
        custom_wgsl.contains(".mid_energy"),
        "WGSL must contain .mid_energy (from .mid)"
    );
    assert!(
        custom_wgsl.contains(".high_energy"),
        "WGSL must contain .high_energy (from .high)"
    );
    assert!(
        custom_wgsl.contains(".spectral_centroid_norm"),
        "WGSL must contain .spectral_centroid_norm (from .centroid)"
    );

    assert_valid_wgsl(custom_wgsl);
}

#[test]
fn test_ml18_offline_rendering_updates_visual_stem_uniforms() {
    let script = r"
fn rings(p, t) {
    glow(0.02, 1.5, 1.0) * kick.env
}

kick = Drum(#kick, punch: 0.9, decay: 200ms, gain: 1.0)
visuals = VideoOut(theme: #ultraviolet, shader: rings)

#main 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("compiled graph");

    let sample_rate = 44100.0;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);
    runtime.set_subsystem_mask(audio_engine::graph::RenderSubsystemMask::LIVE_ALL);

    // Render 0.10 seconds (in the middle of the kick transient and body)
    let (left, right) = runtime.render_offline(0.10);
    assert!(
        left.iter().any(|&s| s.abs() > 0.01),
        "Rendered audio must be non-silent"
    );
    assert!(
        right.iter().any(|&s| s.abs() > 0.01),
        "Rendered audio must be non-silent"
    );

    // Inspect the VideoOutNode directly in runtime state to verify stem uniforms were updated
    let mut inspected_stems = false;
    for &did in runtime.context.state.node_id_to_dense.values() {
        if let Some(Some(node)) = runtime.context.state.nodes.get(did)
            && let Some(video_node) = node.as_any().downcast_ref::<VideoOutNode>()
        {
            let kick_stem = video_node.last_frame().stems[0];
            assert!(
                kick_stem.envelope > 0.0 || kick_stem.rms > 0.0 || kick_stem.peak > 0.0,
                "Kick stem features must be non-zero after non-silent audio: {kick_stem:?}"
            );
            inspected_stems = true;
            break;
        }
    }
    assert!(
        inspected_stems,
        "Must find VideoOutNode in runtime state and verify its stem features"
    );
}
