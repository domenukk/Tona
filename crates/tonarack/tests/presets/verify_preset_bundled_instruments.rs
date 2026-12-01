use std::collections::{HashMap, HashSet, VecDeque};

use bevy::prelude::*;
use tonarack::{
    core::module::ModuleRegistry,
    ui::library::{LoadPresetEvent, Preset, handle_load_preset, validate_preset_state},
};

const AUDIO_TIMEOUT_SECS: u64 = 120;
const MIDI_INJECTION_DELAY_SECS: u64 = 5;
const MIN_AUDIO_AMPLITUDE: f32 = 1e-5;
const BUFFER_SIZE: usize = 512;
const NUM_PROCESS_ITERATIONS: usize = 10;
const SLEEP_DURATION_MS: u64 = 1;
const DEFAULT_BPM: f32 = 120.0;
const DEFAULT_TIME_SIG_NUM: u8 = 4;
const DEFAULT_TIME_SIG_DEN: u8 = 4;
const DEFAULT_MASTER_VOLUME: f32 = 1.0;
const MIDI_NOTE_C2: u8 = 36;
const MIDI_VELOCITY: f32 = 0.8;
const MIDI_CHANNEL: u8 = 0;

/// Verifies the structural validity, node connectivity, required port fulfillment,
/// and audio generation capabilities of the `BundledInstruments` preset.
#[test]
fn test_bundled_instruments_preset_validity_and_audio() {
    // SAFETY: We strictly control the test environment and set this before spawning threads.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
    }

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let preset = Preset::BundledInstruments;
    println!("Verifying preset: {preset:?}");

    verify_preset_structure(preset, &registry);
    verify_preset_audio(preset);
}

/// Verifies the node graph structure, connections, required ports, and reachability.
fn verify_preset_structure(preset: Preset, registry: &ModuleRegistry) {
    let state = preset.build_state(registry);
    assert!(!state.nodes.is_empty(), "Preset state should not be empty");

    // 1. Basic validation (Required ports, connectivity)
    validate_preset_state(&state, registry).expect("Preset failed basic validation");

    // 2. Check for Output and Visualizer nodes
    let has_visualizer = state
        .nodes
        .values()
        .any(|n| n.state.module_name() == "Visualizer");
    let has_output = state
        .nodes
        .values()
        .any(|n| n.state.module_name() == "Output");

    assert!(has_visualizer, "Preset is missing a 'Visualizer' node");
    assert!(has_output, "Preset is missing an 'Output' node");

    // 3. Check connectivity (All nodes should reach Output)
    let mut rev_adj = HashMap::new();
    for wire in &state.wires {
        rev_adj
            .entry(wire.dest_node)
            .or_insert_with(Vec::new)
            .push(wire.source_node);
    }

    let output_node_ids: Vec<_> = state
        .nodes
        .iter()
        .filter(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id)
        .collect();

    let mut reachable_to_output = HashSet::new();
    let mut queue = VecDeque::new();
    for out_id in &output_node_ids {
        reachable_to_output.insert(*out_id);
        queue.push_back(*out_id);
    }

    while let Some(curr) = queue.pop_front() {
        if let Some(preds) = rev_adj.get(&curr) {
            for &pred in preds {
                if reachable_to_output.insert(pred) {
                    queue.push_back(pred);
                }
            }
        }
    }

    for (id, node) in &state.nodes {
        assert!(
            reachable_to_output.contains(id),
            "Preset has an isolated node: {} (ID: {:?}). All nodes must connect to Output.",
            node.state.module_name(),
            id
        );

        let mut wire_count = 0;
        for wire in &state.wires {
            if wire.source_node == *id || wire.dest_node == *id {
                wire_count += 1;
            }
        }
        assert!(
            wire_count != 0,
            "Preset has a completely un-connected node: {} (ID: {:?}). No nodes should start entirely unconnected.",
            node.state.module_name(),
            id
        );
    }

    // 4. Check for Visualizer before Output
    for out_id in &output_node_ids {
        let mut found_viz = false;
        let mut visited = HashSet::new();
        let mut q = VecDeque::new();
        q.push_back(*out_id);
        visited.insert(*out_id);

        while let Some(curr) = q.pop_front() {
            let node_name = state
                .nodes
                .get(&curr)
                .expect("Node should exist")
                .state
                .module_name();
            if node_name == "Visualizer" {
                found_viz = true;
                break;
            }
            if let Some(preds) = rev_adj.get(&curr) {
                for &pred in preds {
                    if visited.insert(pred) {
                        q.push_back(pred);
                    }
                }
            }
        }

        assert!(
            found_viz,
            "Preset has an Output node that is not preceded by a Visualizer"
        );
    }

    println!("Preset structure verification passed successfully.");
}

/// Verifies that the preset successfully generates audio without engine validation errors.
fn verify_preset_audio(preset: Preset) {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    app.add_plugins(MinimalPlugins)
        .add_plugins(bevy::state::app::StatesPlugin)
        .add_plugins(bevy::log::LogPlugin {
            level: bevy::log::Level::INFO,
            filter: "info,wgpu=error,audio_engine=debug,tona=debug".to_string(),
            ..default()
        })
        .add_plugins(tonarack::GamePlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::audio::AudioPlugin::default());
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::diagnostic::DiagnosticsPlugin);

    app.init_asset::<bevy::image::Image>();
    app.init_asset::<bevy::text::Font>();
    app.init_asset::<bevy::prelude::Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<tonarack::ui::materials::WaveformMaterial>();

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);
    app.init_resource::<tonarack::ui::sync::AnimatedParameterValues>();

    app.add_message::<LoadPresetEvent>();
    app.add_message::<tonarack::audio::backend::ResetSyncStateEvent>();
    app.add_message::<vut_audio::widgets::plugin_manager::InstantiatePluginEvent>();
    app.add_systems(Update, handle_load_preset);

    app.add_systems(
        Startup,
        move |mut commands: Commands, mut transport: ResMut<tonarack::audio::music::Transport>| {
            commands.write_message(LoadPresetEvent(preset));
            transport.is_playing = true;
            commands.insert_resource(tonarack::core::data_model::GlobalSettings {
                bpm: DEFAULT_BPM,
                time_signature_num: DEFAULT_TIME_SIG_NUM,
                time_signature_den: DEFAULT_TIME_SIG_DEN,
                master_volume: DEFAULT_MASTER_VOLUME,
            });
        },
    );

    app.update();
    app.update();
    app.update();

    let mut pending_engine = app
        .world_mut()
        .remove_non_send::<tonarack::audio::backend::PendingAudioEngine>()
        .expect("PendingAudioEngine should exist");
    let mut audio_state = pending_engine
        .inner
        .take()
        .expect("AudioThreadState should exist");
    let rx = pending_engine.rx;

    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(AUDIO_TIMEOUT_SECS);
    let midi_injection_delay = std::time::Duration::from_secs(MIDI_INJECTION_DELAY_SECS);
    let mut midi_injected = false;

    let mut buffer = vec![0.0; BUFFER_SIZE * 2];
    let mut found_audio = false;
    let mut max_observed_amp = 0.0f32;

    loop {
        assert!(
            start.elapsed() <= timeout,
            "Timeout waiting for audio output from preset: {}!",
            preset.name()
        );

        app.update();

        if !midi_injected
            && start.elapsed() > midi_injection_delay
            && let Some(node_ids) = app
                .world()
                .get_resource::<tonarack::core::data_model::DefaultVoiceNodeIds>()
            && let Some(backend) = app
                .world()
                .get_resource::<tonarack::audio::backend::AudioBackend>()
        {
            let target_id = if !node_ids.midi.0.is_nil() {
                node_ids.midi
            } else if !node_ids.keyboard.0.is_nil() {
                node_ids.keyboard
            } else if !node_ids.sequencer.0.is_nil() {
                node_ids.sequencer
            } else {
                continue;
            };

            println!("Injecting MIDI NoteOn to node {target_id:?}");
            let event = tonarack::core::data_model::MidiEvent::NoteOn {
                channel: MIDI_CHANNEL,
                note: MIDI_NOTE_C2,
                velocity: MIDI_VELOCITY,
            };
            backend
                .command_sender
                .send(tonarack::audio::backend::AudioCommand::InjectMidi(
                    target_id,
                    vec![tonarack::core::data_model::TimedMidiEvent { timing: 0, event }],
                ))
                .expect("Failed to send InjectMidi command");
            midi_injected = true;
        }

        for _ in 0..NUM_PROCESS_ITERATIONS {
            audio_state.process(&mut buffer, None, &rx);
            let max_amp = buffer.iter().fold(0.0f32, |max, x| max.max(x.abs()));

            if max_amp > MIN_AUDIO_AMPLITUDE {
                found_audio = true;
                max_observed_amp = max_observed_amp.max(max_amp);
                break;
            }
        }

        let errors = &audio_state.last_validation_errors;
        assert!(
            errors.is_empty(),
            "Preset {} generated engine validation errors during graph allocation:\n{:#?}",
            preset.name(),
            errors
        );

        if found_audio {
            println!(
                "Audio verification successful for preset: {}. Max amplitude: {}",
                preset.name(),
                max_observed_amp
            );
            break;
        }

        std::thread::sleep(std::time::Duration::from_millis(SLEEP_DURATION_MS));
    }

    // Explicitly drop the audio state to ensure worker threads are cleaned up
    // while TLS (tracing subscriber) is still alive.
    drop(audio_state);
}
