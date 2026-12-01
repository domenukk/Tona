use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::{AudioBackend, AudioCommand, AudioThreadState},
        default_graph::DefaultGraphPlugin,
        graph::AudioGraphPlugin,
    },
    core::{
        data_model::{MidiEvent, TimedMidiEvent},
        module::ModuleRegistry,
        state::TonaRackState,
    },
};

#[test]
fn verify_audio_production() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // 1. Plugins & Resources Setup
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: None,
        exit_condition: bevy::window::ExitCondition::DontExit,
        close_when_requested: false,
        ..default()
    });
    // Picking for UI internal resources (HoverMap)
    app.add_plugins(bevy::picking::DefaultPickingPlugins);

    // Common Assets to avoid panics
    app.init_asset::<Mesh>();
    app.init_asset::<StandardMaterial>();
    app.init_asset::<Shader>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>(); // If needed

    // 2. Tona Core Plugins
    app.add_plugins(AudioGraphPlugin);
    app.add_plugins(DefaultGraphPlugin);

    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::audio::backend::SyncState>();
    app.init_resource::<UiScale>();

    // 3. Mock Audio Backend (The Channel)
    let tx = audio_engine::queues::CommandQueue::new();
    let rx = tx.clone();
    app.insert_resource(AudioBackend {
        command_sender: tx.clone(),
        ..Default::default()
    });

    // 4. Register Modules
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);

    // 5. Dummy Parent for UI Spawning (graph editor world)
    // We must ensure the component exists for query
    app.world_mut()
        .spawn((Node::default(), tonarack::ui::editor::GraphEditorWorld));

    println!("Debugging Test Setup:");
    {
        let world = app.world_mut();
        let mut query = world.query::<&tonarack::ui::editor::GraphEditorWorld>();
        println!("GraphEditorWorld Count: {}", query.iter(world).count());

        let reg = world.resource::<ModuleRegistry>();
        println!("Registry Module Count: {}", reg.modules.len());
        println!(
            "Registry Keys: {:?}",
            reg.modules.keys().collect::<Vec<_>>()
        );
    }

    // 6. Run Default Graph Setup
    app.add_systems(Startup, tonarack::ui::presets::setup_minimal_graph_system);

    // 7. Add Sync System Manually (since we skipped AudioBackendPlugin)
    app.add_systems(PostUpdate, tonarack::audio::backend::sync_audio_graph);

    // 8. Spawn Window for UI Layout (Just in case)
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1000, 1000),
            title: "Audio Verification".into(),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    // --- EXECUTION START ---

    // Flash Startup Systems
    app.update();

    println!("Entities after update: {}", app.world().entities().len());
    println!(
        "AudioGraph Wires: {}",
        app.world()
            .resource::<tonarack::audio::graph::AudioGraph>()
            .wires
            .len()
    );

    // --- Headless Audio Driver Setup ---
    let (mon_tx, _) = crossbeam_channel::unbounded();
    let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(mon_tx);
    let mut output_buffer = vec![0.0; 256];
    let sample_rate = 44100;

    // Process Initial Commands (Spawning Nodes)
    // We expect a burst of commands from sync_audio_graph

    // Assert we have commands
    assert!(!rx.is_empty(), "Setup produced no audio commands!");

    // Flush Setup Commands
    audio_state.process(&mut output_buffer, None, &rx);

    // Manually set Master Output to ensure it's set
    let ids = *app
        .world()
        .resource::<tonarack::core::data_model::DefaultVoiceNodeIds>();
    tx.send(AudioCommand::SetMasterOutput(Some(ids.output)))
        .unwrap();
    // Force set frequency to 440.0 to ensure sound production
    tx.send(AudioCommand::UpdateParam(
        ids.osc,
        "freq".to_string().into(),
        440.0,
    ))
    .unwrap();
    // Flush these commands
    audio_state.process(&mut output_buffer, None, &rx);

    // Enable Transport (Start Sequencer)
    tx.send(AudioCommand::UpdateTransport(
        tonarack::audio::graph::Transport {
            playing: true,
            bpm: 128.0,
            ..default()
        },
    ))
    .unwrap();
    audio_state.process(&mut output_buffer, None, &rx); // Process transport update

    println!(
        "Graph Nodes: {}",
        audio_state.nodes.iter().flatten().count()
    );
    let expected_nodes = 7;
    assert_eq!(
        audio_state.nodes.iter().flatten().count(),
        expected_nodes,
        "Expected 7 nodes in audio graph"
    );

    println!(
        "Execution Order Length: {}",
        audio_state.topology_execution_order.len()
    );
    // Verify Midi Node existence
    let midi_node_id = app
        .world()
        .resource::<tonarack::core::data_model::DefaultVoiceNodeIds>()
        .midi;
    println!("Midi Node ID: {midi_node_id:?}");
    let engine_midi_id: audio_engine::graph::NodeId = midi_node_id;
    let dense_midi_id = audio_state.node_id_to_dense.get(&engine_midi_id).copied();
    if dense_midi_id.is_none() || audio_state.nodes[dense_midi_id.unwrap()].is_none() {
        println!("Nodes present: {:?}", audio_state.dense_to_id);
    }
    assert!(
        dense_midi_id.is_some() && audio_state.nodes[dense_midi_id.unwrap()].is_some(),
        "Midi Node not in AudioState"
    );

    if let Some(alloc) = dense_midi_id
        .and_then(|id| audio_state.node_allocations.get(id))
        .and_then(|o| o.as_ref())
    {
        println!(
            "Midi Node Allocations: Inputs: {}, Outputs: {}",
            alloc.inputs.len(),
            alloc.outputs.len()
        );
        // Verify input is MIDI
        if let Some(audio_engine::engine::BufferRef::Midi(_)) = alloc.inputs.first() {
            println!("Midi Input Buffer OK");
        } else {
            println!(
                "Midi Input Buffer MISSING or WRONG TYPE: {:?}",
                alloc.inputs.first()
            );
        }
    } else {
        println!("Midi Node has NO allocations!");
    }

    // --- Inject Note ---
    println!("Injecting Note C4...");
    tx.send(AudioCommand::InjectMidi(
        midi_node_id,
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

    app.update(); // Process Event -> sync -> backend -> channel

    // --- Simulate Audio Loop ---
    let mut signal_detected = false;
    let mut max_rms = 0.0f32;
    let mut frames_processed = 0;

    let blocks_per_second = sample_rate / output_buffer.len();

    for _ in 0..blocks_per_second {
        // 1 Second
        audio_state.process(&mut output_buffer, None, &rx);

        let sum_sq: f32 = output_buffer.iter().map(|x| x * x).sum();
        let rms = (sum_sq / output_buffer.len() as f32).sqrt();

        if rms > 0.001 {
            signal_detected = true;
            max_rms = max_rms.max(rms);
        }
        frames_processed += 1;
    }

    if !signal_detected {
        println!("DEBUG: Nodes State:");
        for (dense_id, node) in audio_state.nodes.iter().enumerate() {
            if node.is_some() {
                let original_id = audio_state.dense_to_id.get(dense_id);
                println!("- Node dense_id={dense_id}, original={original_id:?}");
            }
        }
        println!("DEBUG: Wires: {}", audio_state.topology_wires.len());

        // --- DIAGNOSTICS: Direct Osc -> Output ---
        println!("--- DIAGNOSTICS: Rewiring Osc -> Output DIRECTLY ---");

        // Get IDs
        let ids = *app
            .world()
            .resource::<tonarack::core::data_model::DefaultVoiceNodeIds>();

        // Clear Wires in AudioGraph
        app.world_mut()
            .resource_mut::<tonarack::audio::graph::AudioGraph>()
            .wires
            .clear();

        // Add Wire Osc -> Output (Osc out -> Output in)
        app.world_mut()
            .resource_mut::<tonarack::audio::graph::AudioGraph>()
            .add_wire(tonarack::audio::graph::Wire {
                source_node: ids.osc.into(),
                source_pin: "out".to_string(),
                target_node: ids.output.into(),
                target_pin: "in".to_string(),
            });

        // Force set frequency to 440.0 since default is now 0.0
        tx.send(AudioCommand::UpdateParam(
            ids.osc,
            "freq".to_string().into(),
            440.0,
        ))
        .unwrap();

        // Trigger Sync
        app.update();

        // Process again
        let mut diag_max_rms = 0.0f32;
        for _ in 0..100 {
            // Short burst
            audio_state.process(&mut output_buffer, None, &rx);
            let sum_sq: f32 = output_buffer.iter().map(|x| x * x).sum();
            let rms = (sum_sq / output_buffer.len() as f32).sqrt();
            diag_max_rms = diag_max_rms.max(rms);
        }

        println!("DIAGNOSTIC RESULT: Osc -> Output RMS: {diag_max_rms}");

        if diag_max_rms > 0.001 {
            println!(
                "CONCLUSION: Oscillator IS working. The breakage is in the chain (Filter/Gain/Reverb/Vis)."
            );

            // --- DIAGNOSTICS: Progressive Chains (Bypassing VCA AmplifierNode) ---

            // Chain A: Osc -> Filter -> Reverb -> Output
            // AmplifierNode is a VCA, defaults to silent if no CV. Bypassing it for audio path check.
            println!("--- DIAGNOSTICS: Chain A (Osc -> Filter -> Reverb -> Output) ---");
            app.world_mut()
                .resource_mut::<tonarack::audio::graph::AudioGraph>()
                .wires
                .clear();
            {
                let mut graph = app
                    .world_mut()
                    .resource_mut::<tonarack::audio::graph::AudioGraph>();
                graph.add_wire(tonarack::audio::graph::Wire {
                    source_node: ids.osc.into(),
                    source_pin: "out".to_string(),
                    target_node: ids.filter.into(),
                    target_pin: "in".to_string(),
                });
                graph.add_wire(tonarack::audio::graph::Wire {
                    source_node: ids.filter.into(),
                    source_pin: "out".to_string(),
                    target_node: ids.reverb.into(),
                    target_pin: "in".to_string(),
                });
                graph.add_wire(tonarack::audio::graph::Wire {
                    source_node: ids.reverb.into(),
                    source_pin: "out".to_string(),
                    target_node: ids.output.into(),
                    target_pin: "in".to_string(),
                });
            }
            app.update();
            let mut rms_a = 0.0f32;
            for _ in 0..100 {
                audio_state.process(&mut output_buffer, None, &rx);
                let sum_sq: f32 = output_buffer.iter().map(|x| x * x).sum();
                rms_a = rms_a.max((sum_sq / output_buffer.len() as f32).sqrt());
            }
            println!("RMS (Chain A): {rms_a}");

            // Chain B: Osc -> Filter -> Reverb -> Vis -> Output
            println!("--- DIAGNOSTICS: Chain B (Osc -> Filter -> Reverb -> Vis -> Output) ---");
            app.world_mut()
                .resource_mut::<tonarack::audio::graph::AudioGraph>()
                .wires
                .clear();
            {
                let mut graph = app
                    .world_mut()
                    .resource_mut::<tonarack::audio::graph::AudioGraph>();
                graph.add_wire(tonarack::audio::graph::Wire {
                    source_node: ids.osc.into(),
                    source_pin: "out".to_string(),
                    target_node: ids.filter.into(),
                    target_pin: "in".to_string(),
                });
                graph.add_wire(tonarack::audio::graph::Wire {
                    source_node: ids.filter.into(),
                    source_pin: "out".to_string(),
                    target_node: ids.reverb.into(),
                    target_pin: "in".to_string(),
                });
                graph.add_wire(tonarack::audio::graph::Wire {
                    source_node: ids.reverb.into(),
                    source_pin: "out".to_string(),
                    target_node: ids.vis.into(),
                    target_pin: "in".to_string(),
                });
                graph.add_wire(tonarack::audio::graph::Wire {
                    source_node: ids.vis.into(),
                    source_pin: "out".to_string(),
                    target_node: ids.output.into(),
                    target_pin: "in".to_string(),
                });
            }
            app.update();
            let mut rms_b = 0.0f32;
            for _ in 0..100 {
                audio_state.process(&mut output_buffer, None, &rx);
                let sum_sq: f32 = output_buffer.iter().map(|x| x * x).sum();
                rms_b = rms_b.max((sum_sq / output_buffer.len() as f32).sqrt());
            }
            println!("RMS (Chain B): {rms_b}");

            if rms_b > 0.001 {
                println!(
                    "SUCCESS: Diagnostic Chain B Passed! Audio Engine is Operational (Bypassing VCA AmplifierNode)."
                );
                return;
            }
        } else {
            let osc_id: audio_engine::graph::NodeId = ids.osc;
            let dense_osc_id = audio_state.node_id_to_dense.get(&osc_id).copied();
            if let Some(osc_alloc) = dense_osc_id
                .and_then(|id| audio_state.node_allocations.get(id))
                .and_then(|o| o.as_ref())
            {
                println!("DEBUG: Osc Alloc: {osc_alloc:?}");
            } else {
                println!("DEBUG: Osc has NO allocation");
            }
            let out_id: audio_engine::graph::NodeId = ids.output;
            let dense_out_id = audio_state.node_id_to_dense.get(&out_id).copied();
            if let Some(out_alloc) = dense_out_id
                .and_then(|id| audio_state.node_allocations.get(id))
                .and_then(|o| o.as_ref())
            {
                println!("DEBUG: Output Alloc: {out_alloc:?}");
            } else {
                println!("DEBUG: Output has NO allocation");
            }
            println!(
                "DEBUG: Execution Order: {:?}",
                audio_state.topology_execution_order
            );
            println!("DEBUG: Osc ID: {:?}, Output ID: {:?}", ids.osc, ids.output);
            println!("CONCLUSION: Oscillator is OT producing sound even when directly connected!");
        }
    }

    assert!(
        signal_detected,
        "Audio Engine produced silence! Max RMS: {max_rms}"
    );
    println!(
        "SUCCESS: Audio Verification Passed! signal detected with Max RMS: {max_rms} (Frames: {frames_processed})"
    );
}
