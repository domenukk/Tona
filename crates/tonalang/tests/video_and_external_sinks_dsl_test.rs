//! Track R.6 integration test: `Tona` DSL bindings for `VideoOut` and external signal sinks
//! (`OscOut`, `DmxOut`, `MidiOut`, `CvOut`, `ShmOut`, `NetDsp`), `>>` stem routing, `~>` shader
//! uniform modulation, `.bypass()` node controls, and live `RenderSubsystemMask` toggling.

use audio_engine::RenderSubsystemMask;
use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_tonalang_video_and_external_sinks_compile_and_toggle() {
    let script = r#"
        bpm: 128
        root: F2
        scale: #minor

        fn sink_viz(p, t) {
            let d = sd_ring(p, 0.3 + kick.env * 0.2, 0.02 + bass.rms * 0.02)
            glow(d, 0.02, 1.5) * palette(length(p) - t * 0.1)
        }

        kick = Drum(#kick, punch: 0.9)
        bass = Saw(cutoff: 420hz, res: 0.5)
        env  = EnvelopeFollower(attack: 5ms, release: 80ms)

        scene = VideoOut(
            fps: 60,
            width: 1280,
            height: 720,
            theme: #cyberpunk,
            shader: sink_viz,
            bloom: 0.55
        )
        osc       = OscOut(target: "127.0.0.1:9000", path: "/vibe/kick", rate_hz: 60.0)
        dmx       = DmxOut(target: "127.0.0.1:6454", universe: 1, start_channel: 1)
        midi_sink = MidiOut(port: "virtual:0", channel: 1, cc: 74)
        cv        = CvOut(channel: 3, mode: "v_oct")
        shm       = ShmOut(name: "/tona_test_r6", channels: 2)
        net       = NetDsp(target: "127.0.0.1:9100")

        kick -> env
        env  -> scene.bloom_intensity

        env  -> osc
        env  -> dmx
        env  -> midi_sink
        bass -> cv
        bass -> shm
        bass -> net

        kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
        bass [F1 _ F1 C2  Eb2 _ C2 _]
    "#;

    let result = compile(script);
    assert!(
        result.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        result.diagnostics
    );
    let graph = result
        .graph
        .expect("Tona with VideoOut and external sinks must produce an AudioGraph");

    let find_node = |id: &str| {
        graph
            .nodes
            .get(id)
            .unwrap_or_else(|| panic!("Missing compiled node '{id}'"))
    };
    assert_eq!(find_node("scene").module_type, "VideoOut");
    assert_eq!(find_node("osc").module_type, "OscOut");
    assert_eq!(find_node("dmx").module_type, "DmxOut");
    assert_eq!(find_node("midi_sink").module_type, "MidiOutput");
    assert_eq!(find_node("cv").module_type, "CvOut");
    assert_eq!(find_node("shm").module_type, "ShmOut");
    assert_eq!(find_node("net").module_type, "NetDsp");

    // Verify shader track-feature bindings connect `kick` -> `scene.stem_kick` and `bass` -> `scene.stem_bass`
    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == "kick"
                && c.target_id == "scene"
                && c.target_param.as_deref() == Some("stem_kick")
        }),
        "Expected kick.env in shader to wire target_param = Some(\"stem_kick\"), connections: {:?}",
        graph.connections
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == "bass"
                && c.target_id == "scene"
                && c.target_param.as_deref() == Some("stem_bass")
        }),
        "Expected bass.rms in shader to wire target_param = Some(\"stem_bass\"), connections: {:?}",
        graph.connections
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == "env"
                && c.target_id == "scene"
                && c.is_modulation
                && c.target_param.as_deref() == Some("bloom")
        }),
        "Expected env -> scene.bloom_intensity to wire canonical target_param = Some(\"bloom\"), connections: {:?}",
        graph.connections
    );

    // Load into AudioRuntime and verify default HEADLESS_AUDIO_ONLY pruning
    let mut runtime = AudioRuntime::new(48000.0);
    runtime.load_graph(graph, false);
    runtime.set_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);

    assert!(
        runtime.is_node_active("kick"),
        "kick must remain active in HEADLESS_AUDIO_ONLY because it routes to master/out"
    );
    assert!(
        runtime.is_node_active("bass"),
        "bass must remain active in HEADLESS_AUDIO_ONLY because it routes to master/out"
    );
    assert!(
        !runtime.is_node_active("scene"),
        "VideoOut scene must be pruned under HEADLESS_AUDIO_ONLY"
    );
    assert!(
        !runtime.is_node_active("osc"),
        "OscOut must be pruned under HEADLESS_AUDIO_ONLY"
    );
    assert!(
        !runtime.is_node_active("dmx"),
        "DmxOut must be pruned under HEADLESS_AUDIO_ONLY"
    );
    assert!(
        !runtime.is_node_active("midi_sink"),
        "MidiOut must be pruned under HEADLESS_AUDIO_ONLY"
    );
    assert!(
        !runtime.is_node_active("shm"),
        "ShmOut must be pruned under HEADLESS_AUDIO_ONLY"
    );
    assert!(
        !runtime.is_node_active("net"),
        "NetDsp must be pruned under HEADLESS_AUDIO_ONLY"
    );
    assert!(
        !runtime.is_node_active("env"),
        "EnvelopeFollower 'env' only feeds VideoOut/OscOut/DmxOut/MidiOut and must be pruned under HEADLESS_AUDIO_ONLY"
    );

    // Enable VIDEO_OUT live via set_subsystem_enabled("video", true)
    assert!(runtime.set_subsystem_enabled("video", true));
    assert!(
        runtime.is_node_active("scene"),
        "scene must immediately become active when VIDEO_OUT is enabled"
    );
    assert!(
        runtime.is_node_active("env"),
        "env feeds scene.bloom_intensity and must immediately become active when VIDEO_OUT is enabled"
    );
    assert!(
        !runtime.is_node_active("osc"),
        "osc must remain inactive while EXTERNAL_SIGNAL_OUT is disabled"
    );

    // Bypass `scene` live via set_node_bypass and verify both `scene` and `env` are pruned
    assert!(runtime.set_node_bypass("scene", true));
    assert!(
        !runtime.is_node_active("scene"),
        "Bypassed VideoOut scene must be pruned from active_nodes"
    );
    assert!(
        !runtime.is_node_active("env"),
        "When scene is bypassed and external sinks are disabled, env has no active downstream sink and must be pruned"
    );

    // Un-bypass `scene` and verify reactivation
    assert!(runtime.set_node_bypass("scene", false));
    assert!(runtime.is_node_active("scene"));
    assert!(runtime.is_node_active("env"));

    // Enable EXTERNAL_SIGNAL_OUT live via set_subsystem_enabled("external", true)
    assert!(runtime.set_subsystem_enabled("external", true));
    assert!(runtime.is_node_active("osc"));
    assert!(runtime.is_node_active("dmx"));
    assert!(runtime.is_node_active("midi_sink"));
    assert!(runtime.is_node_active("cv"));
    assert!(runtime.is_node_active("shm"));
    assert!(runtime.is_node_active("net"));

    // Verify DSL `.bypass()` method on external sink node
    let bypassed_script = format!("{script}\ndmx.bypass()\n");
    let bypassed_compiled = compile(&bypassed_script);
    assert!(
        bypassed_compiled.diagnostics.is_empty(),
        "expected empty, got: {:?}",
        bypassed_compiled.diagnostics
    );
    runtime.load_graph(
        bypassed_compiled
            .graph
            .expect("Tona with dmx.bypass() must produce an AudioGraph"),
        false,
    );
    runtime.set_subsystem_mask(RenderSubsystemMask::LIVE_ALL);
    assert!(
        !runtime.is_node_active("dmx"),
        "dmx with `.bypass()` in DSL must start bypassed and inactive even under LIVE_ALL"
    );
    assert!(
        runtime.is_node_active("osc"),
        "non-bypassed osc must remain active under LIVE_ALL"
    );
}

#[test]
fn test_video_out_scene_seq_automation_populates_palette_segments() {
    let script = r"
bpm: 120
scene = VideoOut(scene: #synthwave_canyon, fps: 30, width: 160, height: 90)
#odyssey 1bar {
    scene.scene [#synthwave_canyon #cyber_city_rain #crystal_cavern #solar_eclipse]
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "Expected zero diagnostics for scene.seq, got: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("Expected compiled AudioGraph");
    let palette_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| {
            e.event_type == "automate"
                && e.target_id == "scene"
                && e.params
                    .get("parameter")
                    .and_then(|v| v.as_str())
                    .is_some_and(|p| p == "palette")
        })
        .collect();
    assert_eq!(
        palette_events.len(),
        4,
        "Expected 4 stepped palette automation events from scene.seq, got: {palette_events:?}"
    );
    let expected_ids = [8.0, 12.0, 13.0, 14.0];
    for (idx, (ev, &expected_id)) in palette_events.iter().zip(&expected_ids).enumerate() {
        let from_val = ev
            .params
            .get("from")
            .and_then(serde_json::Value::as_f64)
            .expect("from param must be f64");
        let to_val = ev
            .params
            .get("to")
            .and_then(serde_json::Value::as_f64)
            .expect("to param must be f64");
        assert!(
            (from_val - expected_id).abs() < 1e-5 && (to_val - expected_id).abs() < 1e-5,
            "Segment {idx} must hold palette_id {expected_id}, got from={from_val}, to={to_val}"
        );
    }
}
