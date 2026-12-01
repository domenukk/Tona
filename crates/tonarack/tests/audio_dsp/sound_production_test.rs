#[cfg(test)]
mod tests {
    use audio_engine::engine::CommandReceiver;
    use bevy::{ecs::system::RunSystemOnce, prelude::*};
    use tonarack::{
        audio::{
            backend::{AudioBackend, AudioCommand},
            graph::{AudioGraph, AudioGraphPlugin, DataBatch, DataValue, NodeId, Wire},
            node_factory,
        },
        core::state::NodeMetadata,
    };

    // Mock Backend to capture commands without spawning CPAL
    #[derive(Resource)]
    struct MockAudioBackend {
        pub rx: audio_engine::queues::CommandQueue,
    }

    fn setup_app() -> App {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        // Mock AudioBackend to avoid spawning real CPAL threads during tests
        // We only register the `AudioGraphPlugin` and `sync_audio_graph` system.
        app.add_plugins(AudioGraphPlugin);
        app.add_systems(PostUpdate, tonarack::audio::backend::sync_audio_graph);

        let tx = audio_engine::queues::CommandQueue::new();
        let rx = tx.clone();
        app.insert_resource(AudioBackend {
            command_sender: tx,
            ..Default::default()
        });
        app.insert_resource(MockAudioBackend { rx });

        // Initialize ModuleRegistry for tests
        let mut module_registry = tonarack::core::module::ModuleRegistry::default();
        module_registry.register::<tonarack::modules::oscillator::OscillatorModule>();
        module_registry.register::<tonarack::modules::output::OutputModule>();

        app.insert_resource(module_registry);
        app.init_resource::<tonarack::core::state::TonaRackState>();
        app.init_resource::<tonarack::audio::backend::SyncState>();

        app
    }

    #[test]
    fn test_spawn_basic_nodes() {
        let mut app = setup_app();

        // 1. Spawn a Oscillator Node via Factory
        app.world_mut()
            .run_system_once(
                |mut commands: Commands,
                 mut state: ResMut<tonarack::core::state::TonaRackState>,
                 registry: Res<tonarack::core::module::ModuleRegistry>| {
                    let id = tonarack::audio::graph::NodeId::new();
                    node_factory::spawn_node::<std::collections::hash_map::RandomState>(
                        &mut commands,
                        &registry,
                        id,
                        "Oscillator", // Changed from "Test Tone" to "Oscillator"
                        Vec2::ZERO,
                        None,
                        None,
                    );
                    state.nodes.insert(
                        id.0,
                        tonarack::core::state::NodeData {
                            name: None,
                            state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                            position: Vec2::ZERO,
                            metadata: NodeMetadata::default(),
                            group_id: None,
                        },
                    );
                },
            )
            .unwrap();

        // Process Commands
        app.update();

        // Check if entity exists
        let mut query = app
            .world_mut()
            .query::<&tonarack::audio::graph::AudioNode>();
        assert_eq!(
            query.iter(app.world()).count(),
            1,
            "Should have 1 AudioNode spawned"
        );

        // Check if Backend received SpawnNode
        let backend = app.world().resource::<MockAudioBackend>();
        let mut received_spawn = false;
        while let Some(cmd) = backend.rx.try_receive() {
            if let AudioCommand::SpawnNode(_id, _) = cmd {
                received_spawn = true;
            }
        }

        assert!(received_spawn, "Backend should have received SpawnNode");
    }

    #[test]
    fn test_wiring_propagation() {
        let mut app = setup_app();

        // 1. Spawn Source and Sink
        app.world_mut()
            .run_system_once(
                |mut commands: Commands,
                 mut state: ResMut<tonarack::core::state::TonaRackState>,
                 registry: Res<tonarack::core::module::ModuleRegistry>| {
                    let src_id = tonarack::audio::graph::NodeId::new();
                    node_factory::spawn_node::<std::collections::hash_map::RandomState>(
                        &mut commands,
                        &registry,
                        src_id,
                        "Oscillator",
                        Vec2::new(0.0, 0.0),
                        None,
                        None,
                    );
                    state.nodes.insert(
                        src_id.0,
                        tonarack::core::state::NodeData {
                            name: None,
                            state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                            position: Vec2::ZERO,
                            metadata: NodeMetadata::default(),
                            group_id: None,
                        },
                    );

                    let tgt_id = tonarack::audio::graph::NodeId::new();
                    node_factory::spawn_node::<std::collections::hash_map::RandomState>(
                        &mut commands,
                        &registry,
                        tgt_id,
                        "Output",
                        Vec2::new(200.0, 0.0),
                        None,
                        None,
                    );
                    state.nodes.insert(
                        tgt_id.0,
                        tonarack::core::state::NodeData {
                            name: None,
                            state: Box::new(tonarack::core::data_model::GlobalSettings::default()),
                            position: Vec2::ZERO,
                            metadata: NodeMetadata::default(),
                            group_id: None,
                        },
                    );
                },
            )
            .unwrap();
        app.update();

        // Verify nodes exist
        let mut node_ids = Vec::new();
        let mut query = app.world_mut().query::<&NodeId>();
        for id in query.iter(app.world()) {
            node_ids.push(*id);
        }
        assert_eq!(node_ids.len(), 2);

        // 2. Connect them
        let src_id = node_ids[0];
        let tgt_id = node_ids[1];

        app.world_mut().resource_mut::<AudioGraph>().add_wire(Wire {
            source_node: src_id,
            source_pin: "out".to_string(),
            target_node: tgt_id,
            target_pin: "in".to_string(),
        });

        // Run Sync
        app.update();

        // 3. Verify Backend has Wire
        let backend = app.world().resource::<MockAudioBackend>();
        let mut found_wire = false;
        while let Some(cmd) = backend.rx.try_receive() {
            if let AudioCommand::UpdateTopology { wires, .. } = cmd
                && !wires.is_empty()
            {
                assert_eq!(wires.len(), 1);
                found_wire = true;
            }
        }

        assert!(
            found_wire,
            "Backend should have received UpdateTopology with wire"
        );
    }

    #[test]
    fn test_node_sound_production() {
        // Unit test for Factory-spawned node sound production
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        // Note: We don't add sync_audio_graph here!
        app.add_plugins(AudioGraphPlugin);

        // Initialize ModuleRegistry for tests
        let mut module_registry = tonarack::core::module::ModuleRegistry::default();
        module_registry.register::<tonarack::modules::oscillator::OscillatorModule>();
        app.insert_resource(module_registry);

        // Spawn Oscillator
        app.world_mut()
            .run_system_once(
                |mut commands: Commands, registry: Res<tonarack::core::module::ModuleRegistry>| {
                    node_factory::spawn_node::<std::collections::hash_map::RandomState>(
                        &mut commands,
                        &registry,
                        NodeId::default(),
                        "Oscillator",
                        Vec2::ZERO,
                        None,
                        None,
                    );
                },
            )
            .unwrap();
        app.update();

        // Note: spawn_node creates PendingProcessor now
        let mut query = app
            .world_mut()
            .query::<&mut tonarack::audio::graph::PendingProcessor>();
        let mut pending = query.single_mut(app.world_mut()).unwrap();

        // Lock and Process
        let processor = &mut pending.0;

        // Fix: Set Frequency to non-zero so it produces sound
        processor.set_parameter("freq", DataValue::Control(440.0));

        let mut pool = tonarack::audio::graph::AudioBufferPool::default();
        let inputs: Vec<DataValue> = Vec::new();

        // Process 128 frames
        let transport = tonarack::audio::graph::Transport {
            playing: true,
            bpm: 120.0,
            ..default()
        };
        let context = tonarack::audio::graph::ProcessContext {
            hardware_input: None,
            sample_rate: 44100.0,
            transport: &transport,
            delta_time: 1.0 / 44100.0,
            channels: 2,
            budget_start_time: None,
            budget_micros: 0,
            parameters: &[],
            ..Default::default()
        };
        let inputs = DataBatch::new(inputs);
        let outputs = processor
            .process_buffer(inputs, 128, &mut pool, &context)
            .into_inner();

        // Check Output
        let max_val = if let Some(DataValue::Audio(buf)) = outputs.first() {
            buf.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()))
        } else {
            0.0
        };

        assert!(max_val > 0.0, "Oscillator should produce sound");
    }
}
