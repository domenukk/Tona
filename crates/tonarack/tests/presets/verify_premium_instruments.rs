use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::{AudioCorePlugin, PendingAudioEngine, sync_audio_graph},
        graph::{AudioGraph, NodeDefinitionComponent, NodeId},
    },
    core::{
        data_model::{MidiEvent, TimedMidiEvent},
        module::{ModuleRegistry, ModuleTypeComponent},
        state::TonaRackState,
    },
    ui::library::Preset,
};

const MAX_FRAMES: usize = 256;
const MAX_ITERATIONS: usize = 5000;
const SILENCE_THRESHOLD: f32 = 0.001;
const TARGET_BPM: f32 = 120.0;
const MIDI_NOTE: u8 = 60;
const MIDI_VELOCITY: f32 = 0.8;
const REINJECT_INTERVAL: usize = 1000;
const REQUIRED_NON_SILENT_COUNT: usize = 5;

#[test]
fn test_premium_instruments_routing_and_audio() {
    let preset = Preset::PremiumInstruments;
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
        let state_for_wires = {
            let registry = app.world().resource::<ModuleRegistry>();
            preset.build_state(registry)
        };
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        for wire in &state_for_wires.wires {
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

    // Verify expected modules are present in the preset
    {
        let state_nodes = &app.world().resource::<TonaRackState>().nodes;
        let expected_modules = [
            "Universal Sequencer",
            "Poly Synth",
            "Drum Machine",
            "Mixer",
            "MasterBus",
            "Output",
            "Visualizer",
        ];
        for expected in expected_modules {
            assert!(
                state_nodes
                    .iter()
                    .any(|(_, n)| n.state.module_name() == expected),
                "PremiumInstruments preset is missing expected module: {expected}"
            );
        }
    }

    app.update();
    app.update();

    let mut pending_engine = app
        .world_mut()
        .remove_non_send::<PendingAudioEngine>()
        .expect("PendingAudioEngine should exist");

    let mut engine_state = pending_engine
        .inner
        .take()
        .expect("AudioThreadState should exist");
    let cmd_receiver = pending_engine.rx;

    engine_state.transport.playing = true;
    engine_state.transport.bpm = TARGET_BPM;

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
            .expect("Failed to send SetMasterOutput command");
    }

    // Find the Universal Sequencer node
    let midi_node_id = {
        app.world()
            .resource::<TonaRackState>()
            .nodes
            .iter()
            .find(|(_, n)| {
                let name = n.state.module_name();
                name == "Universal Sequencer" || name == "Sequencer" || name == "Midi"
            })
            .map(|(uuid, _)| tonarack::audio::graph::NodeId(*uuid))
    };

    assert!(
        midi_node_id.is_some(),
        "Universal Sequencer node not found in PremiumInstruments preset"
    );

    if let Some(id) = midi_node_id {
        app.world_mut()
            .resource_mut::<tonarack::audio::backend::AudioBackend>()
            .command_sender
            .send(tonarack::audio::backend::AudioCommand::InjectMidi(
                id.into(),
                vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: MIDI_NOTE,
                        velocity: MIDI_VELOCITY,
                    },
                }],
            ))
            .expect("Failed to send InjectMidi command");
    }

    let mut output_buffer = vec![0.0; MAX_FRAMES * 2];
    let mut signal_detected = false;
    let mut non_silent_count = 0;

    for i in 0..MAX_ITERATIONS {
        engine_state.transport.playing = true;
        engine_state.transport.bpm = TARGET_BPM;

        if i % REINJECT_INTERVAL == 0
            && let Some(id) = midi_node_id
        {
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
                                note: MIDI_NOTE,
                                velocity: 0.0,
                            },
                        },
                        TimedMidiEvent {
                            timing: 10,
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note: MIDI_NOTE,
                                velocity: MIDI_VELOCITY,
                            },
                        },
                    ],
                ))
                .expect("Failed to send InjectMidi reinjection command");
        }

        engine_state.process(&mut output_buffer, None, &cmd_receiver);

        let max_amp = output_buffer.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        if max_amp > SILENCE_THRESHOLD {
            non_silent_count += 1;
            if non_silent_count > REQUIRED_NON_SILENT_COUNT {
                signal_detected = true;
                break;
            }
        }
    }

    if !signal_detected {
        println!("DEBUG: test_premium_instruments_routing_and_audio failed");
        println!("DEBUG: Nodes State:");
        for i in 0..engine_state.nodes.len() {
            if engine_state.nodes[i].is_some() {
                let id = &engine_state.dense_to_id[i];
                println!("- Node dense_id={i}, id={id:?}");
            }
        }
        println!(
            "DEBUG: AudioGraph Wires: {}",
            engine_state.topology_wires.len()
        );
        println!(
            "DEBUG: Execution Order: {:?}",
            engine_state.topology_execution_order
        );
    }

    // Explicitly drop the engine state to ensure worker threads are cleaned up
    // while TLS (tracing subscriber) is still alive.
    drop(engine_state);

    assert!(
        signal_detected,
        "PremiumInstruments preset should produce audio"
    );
}
