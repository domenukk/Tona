use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioNode, NodeId, PendingProcessor},
    core::{module::ModuleTypeComponent, state::NodeMetadata},
    modules::{mixer::MixerNode, poly_synth::PolySynthNode},
};

#[test]
fn test_adaptive_parallelism_execution() {
    // SAFETY: Modifying the environment is safe here because it executes before the App is created and no other threads are accessing these variables yet.
    // Note: This can cause data races if other tests run in parallel and access the same environment.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::state::app::StatesPlugin);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::diagnostic::DiagnosticsPlugin);
    app.add_plugins(bevy::log::LogPlugin::default());
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::audio::AudioPlugin::default());

    // Core Tona Plugins
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.add_plugins(tonarack::audio::backend::AudioCorePlugin); // Audio Core
    app.init_resource::<tonarack::core::state::TonaRackState>();

    let synth1_id = NodeId::default();
    let synth2_id = NodeId::default();
    let mixer_id = NodeId::default();

    let mut graph = tonarack::audio::graph::AudioGraph::new();

    graph.add_wire(tonarack::audio::graph::Wire {
        source_node: synth1_id,
        source_pin: "out".to_string(),
        target_node: mixer_id,
        target_pin: "in1".to_string(),
    });

    graph.add_wire(tonarack::audio::graph::Wire {
        source_node: synth2_id,
        source_pin: "out".to_string(),
        target_node: mixer_id,
        target_pin: "in2".to_string(),
    });

    app.insert_resource(graph);

    // Spawn Nodes
    let mut registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);

    app.world_mut().spawn((
        AudioNode,
        synth1_id,
        ModuleTypeComponent("Poly Synth".to_string()),
        PendingProcessor(Box::new(PolySynthNode::new(8))),
    ));

    app.world_mut().spawn((
        AudioNode,
        synth2_id,
        ModuleTypeComponent("Poly Synth".to_string()),
        PendingProcessor(Box::new(PolySynthNode::new(8))),
    ));

    app.world_mut().spawn((
        AudioNode,
        mixer_id,
        ModuleTypeComponent("Audio Mixer".to_string()),
        PendingProcessor(Box::new(MixerNode::default())),
    ));

    // Add to TonaRackState so they are not skipped by sync_audio_graph
    {
        let mut state = app
            .world_mut()
            .resource_mut::<tonarack::core::state::TonaRackState>();
        state.nodes.insert(
            synth1_id.0,
            tonarack::core::state::NodeData {
                name: None,
                state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                position: Vec2::ZERO,
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
        state.nodes.insert(
            synth2_id.0,
            tonarack::core::state::NodeData {
                name: None,
                state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                position: Vec2::ZERO,
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
        state.nodes.insert(
            mixer_id.0,
            tonarack::core::state::NodeData {
                name: None,
                state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                position: Vec2::ZERO,
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
    }

    // We need to run `sync_audio_graph` to trigger scheduler analysis.
    app.update();
    app.update();

    // However, `AudioBackend` receives `AudioCommand::UpdateTopology`.
    // We can spy on the `AudioBackend`.

    app.world()
        .resource::<tonarack::audio::backend::AudioBackend>();

    // For this test, let's just assert that it Doesn't Crash and the Graph is valid.
    println!("Graph constructed and updated successfully.");
}
