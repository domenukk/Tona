use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::{AudioCorePlugin, PendingAudioEngine},
        graph::{AudioGraph, NodeId, Wire},
    },
    core::{
        module::{ModuleRegistry, ModuleTypeComponent},
        state::NodeMetadata,
    },
    modules::{
        oscillator::OscillatorModule,
        output::{MasterOutputNode, OutputModule},
    },
};

#[test]
fn test_ui_to_audio_output() {
    // 1. Setup App
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Minimal plugins for event handling and storage
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AudioCorePlugin); // Our plugin under test

    // Register Modules
    // We emulate what `tonarack::main.rs` or `crate::modules::register_all` does
    app.insert_resource(ModuleRegistry::default());
    {
        let mut registry = app.world_mut().resource_mut::<ModuleRegistry>();
        registry.register::<OscillatorModule>();
        registry.register::<OutputModule>();
    }
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<tonarack::core::state::TonaRackState>();

    // 2. Simulate UI Actions (Spawning Nodes)
    // Oscillator
    let osc_id = NodeId::new();
    app.world_mut()
        .spawn((osc_id, ModuleTypeComponent("Oscillator".to_string())));

    // Output
    let out_id = NodeId::new();
    app.world_mut().spawn((
        out_id,
        ModuleTypeComponent("Output".to_string()),
        MasterOutputNode, // Tag it as master manually (UI does this via some logic usually)
    ));

    // Add to TonaRackState so they are not skipped by sync_audio_graph
    {
        let mut state = app
            .world_mut()
            .resource_mut::<tonarack::core::state::TonaRackState>();
        state.nodes.insert(
            osc_id.0,
            tonarack::core::state::NodeData {
                name: None,
                state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                position: Vec2::ZERO,
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
        state.nodes.insert(
            out_id.0,
            tonarack::core::state::NodeData {
                name: None,
                state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                position: Vec2::ZERO,
                metadata: NodeMetadata::default(),
                group_id: None,
            },
        );
    }

    // 3. Simulate UI Actions (Connecting)
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.wires.push(Wire {
            source_node: osc_id,
            source_pin: "out".to_string(), // Oscillator output
            target_node: out_id,
            target_pin: "in".to_string(), // Output input
        });
    }

    // 4. Run App Update to trigger `sync_audio_graph`
    app.update();
    app.update(); // Run twice to ensure commands are processed/propagated

    let mut pending_engine = app
        .world_mut()
        .remove_non_send::<PendingAudioEngine>()
        .unwrap();

    let mut state = pending_engine.inner.take().unwrap();
    let cmd_receiver = pending_engine.rx;

    let frames = 256;
    let mut output_buffer = vec![0.0; frames * 2]; // Stereo

    // Run a few blocks to ensure commands are handled and sound starts
    let mut signal_detected = false;
    for _ in 0..10 {
        state.process(&mut output_buffer, None, &cmd_receiver);

        let max_amp = output_buffer.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        if max_amp > 0.001 {
            signal_detected = true;
            break;
        }
    }

    assert!(
        signal_detected,
        "Audio output should be non-silent after wiring Oscillator to Output"
    );
}
