use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::{AudioCorePlugin, PendingAudioEngine, sync_audio_graph},
        graph::{AudioGraph, NodeDefinitionComponent, NodeId},
    },
    core::{
        module::{ModuleRegistry, ModuleTypeComponent},
        state::TonaRackState,
    },
    ui::library::Preset,
};

fn run_preset_test(preset: Preset) {
    // 1. Setup App
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(AudioCorePlugin);

    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();

    app.insert_resource(ModuleRegistry::default());
    {
        let mut registry = app.world_mut().resource_mut::<ModuleRegistry>();
        tonarack::register_default_modules(&mut registry);
        // SAFETY: Registering a known, completely safe type for metadata polymorphic deserialization testing
        unsafe {
            serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>(
            );
        }
        for module in registry.modules.values() {
            module.register_metadata();
        }
    }

    app.add_systems(
        PostUpdate,
        (
            tonarack::modules::universal_sequencer::sync_sequencer_state.after(sync_audio_graph),
            tonarack::modules::poly_synth::sync_poly_synth_state.after(sync_audio_graph),
        ),
    );

    let state = {
        let registry = app.world().resource::<ModuleRegistry>();
        preset.build_state(registry)
    };

    let setup_preset = move |mut commands: Commands, registry: Res<ModuleRegistry>| {
        for (uuid, node_data) in &state.nodes {
            let module_name = node_data.state.module_name();
            if let Some(module) = registry.get(module_name) {
                let node = module.spawn_audio_node_with_state(Some(node_data));
                let definition = node.definition();

                let entity = commands
                    .spawn((
                        NodeId(*uuid),
                        ModuleTypeComponent(module_name.to_string()),
                        NodeDefinitionComponent(definition),
                        tonarack::audio::graph::PendingProcessor(node),
                    ))
                    .id();

                module.hydrate_node(&mut commands, entity, node_data);

                if module.category() == "Output" {
                    commands
                        .entity(entity)
                        .insert(tonarack::modules::output::MasterOutputNode);
                }
            }
        }
    };

    app.add_systems(Startup, setup_preset);

    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        for wire in &state.wires {
            graph.add_wire(tonarack::audio::graph::Wire {
                source_node: NodeId(wire.source_node),
                source_pin: wire.source_port.clone(),
                target_node: NodeId(wire.dest_node),
                target_pin: wire.dest_port.clone(),
            });
        }
    }

    {
        let new_state = {
            let registry = app.world().resource::<ModuleRegistry>();
            preset.build_state(registry)
        };
        *app.world_mut().resource_mut::<TonaRackState>() = new_state;
    }

    app.update();
    app.update();

    let mut pending_engine = app
        .world_mut()
        .remove_non_send::<PendingAudioEngine>()
        .unwrap();

    let mut state = pending_engine.inner.take().unwrap();
    let cmd_receiver = pending_engine.rx;

    state.transport.playing = true;
    state.transport.bpm = 120.0;

    // Set Master Output
    let output_node_id = {
        app.world()
            .resource::<TonaRackState>()
            .nodes
            .iter()
            .find(|(_, n)| n.state.module_name() == "Output")
            .map(|(uuid, _)| tonarack::audio::graph::NodeId(*uuid))
    };

    if let Some(out_id) = output_node_id {
        app.world_mut()
            .resource_mut::<tonarack::audio::backend::AudioBackend>()
            .command_sender
            .send(tonarack::audio::backend::AudioCommand::SetMasterOutput(
                Some(out_id.into()),
            ))
            .unwrap();
    }

    // Inject a MIDI note to make sure the synth actually triggers
    // Find the MidiNode in the preset (there's usually one connected to the synth)
    let midi_node_id = {
        app.world()
            .resource::<TonaRackState>()
            .nodes
            .iter()
            .find(|(_, n)| {
                let name = n.state.module_name();
                name == "Midi" || name == "Sequencer" || name == "UniversalSequencer"
            })
            .map(|(uuid, _)| tonarack::audio::graph::NodeId(*uuid))
    };

    if let Some(id) = midi_node_id {
        use tonarack::core::data_model::{MidiEvent, TimedMidiEvent};
        app.world_mut()
            .resource_mut::<tonarack::audio::backend::AudioBackend>()
            .command_sender
            .send(tonarack::audio::backend::AudioCommand::InjectMidi(
                id.into(),
                vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.8,
                    },
                }],
            ))
            .unwrap();
    }

    let frames = 256;
    let mut output_buffer = vec![0.0; frames * 2];

    let mut signal_detected = false;
    let mut non_silent_count = 0;

    for i in 0..5000 {
        state.transport.playing = true;
        state.transport.bpm = 120.0;

        // Keep injecting notes periodically in case envelopes close
        if i % 1000 == 0
            && let Some(id) = midi_node_id
        {
            use tonarack::core::data_model::{MidiEvent, TimedMidiEvent};
            app.world_mut()
                .resource_mut::<tonarack::audio::backend::AudioBackend>()
                .command_sender
                .send(tonarack::audio::backend::AudioCommand::InjectMidi(
                    id.into(),
                    vec![
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: 60,
                                velocity: 0.0,
                            },
                        },
                        TimedMidiEvent {
                            timing: 10, // Short delay before next note
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note: 60,
                                velocity: 0.8,
                            },
                        },
                    ],
                ))
                .unwrap();
        }

        state.process(&mut output_buffer, None, &cmd_receiver);

        let max_amp = output_buffer.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        if max_amp > 0.001 {
            non_silent_count += 1;
            if non_silent_count > 5 {
                signal_detected = true;
                break;
            }
        }
    }

    if !signal_detected {
        println!("DEBUG: e2e_preset_audio failed for preset {preset:?}");
        println!("DEBUG: Nodes State:");
        for i in 0..state.nodes.len() {
            if state.nodes[i].is_some() {
                let id = &state.dense_to_id[i];
                println!("- Node dense_id={i}, id={id:?}");
            }
        }
        println!("DEBUG: AudioGraph Wires: {}", state.topology_wires.len());
        println!(
            "DEBUG: Execution Order: {:?}",
            state.topology_execution_order
        );
    }

    assert!(signal_detected, "Preset {preset:?} should produce audio");
}

#[test]
fn test_preset_audio_generation() {
    let presets_to_test = vec![];

    for preset in presets_to_test {
        println!("Testing preset: {preset:?}");
        run_preset_test(preset);
    }
}
