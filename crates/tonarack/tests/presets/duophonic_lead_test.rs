use bevy::prelude::*;
use tonarack::{
    core::module::ModuleRegistry,
    ui::library::{LoadPresetEvent, Preset, validate_preset_state},
};

#[test]
fn test_duophonic_lead_structural_and_audio_validity() {
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let preset = Preset::DuophonicLead;
    let state = preset.build_state(&registry);

    if state.nodes.is_empty() {
        println!("Skipping state-only preset: DuophonicLead");
        return;
    }

    // 1. Basic validation (Required ports, connectivity)
    match validate_preset_state(&state, &registry) {
        Ok(()) => println!("DuophonicLead basic validation OK"),
        Err(e) => panic!("DuophonicLead failed basic validation: {e}"),
    }

    // 2. Check for Output and Visualizer nodes
    let has_visualizer = state
        .nodes
        .values()
        .any(|n| n.state.module_name() == "Visualizer");
    let has_output = state
        .nodes
        .values()
        .any(|n| n.state.module_name() == "Output");

    assert!(
        has_visualizer,
        "DuophonicLead is missing a 'Visualizer' node"
    );
    assert!(has_output, "DuophonicLead is missing an 'Output' node");

    // 3. Audio Fidelity and Generation Verification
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

    let mut app_registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut app_registry);
    app.insert_resource(app_registry);
    app.init_resource::<tonarack::ui::sync::AnimatedParameterValues>();

    app.add_message::<LoadPresetEvent>();
    app.add_message::<tonarack::audio::backend::ResetSyncStateEvent>();
    app.add_message::<vut_audio::widgets::plugin_manager::InstantiatePluginEvent>();
    app.add_systems(Update, tonarack::ui::library::handle_load_preset);

    app.add_systems(
        Startup,
        move |mut commands: Commands, mut transport: ResMut<tonarack::audio::music::Transport>| {
            commands.write_message(LoadPresetEvent(preset));
            transport.is_playing = true;
            commands.insert_resource(tonarack::core::data_model::GlobalSettings {
                bpm: 120.0,
                time_signature_num: 4,
                time_signature_den: 4,
                master_volume: 1.0,
            });
        },
    );

    app.update();
    app.update();
    app.update();

    let mut pending_engine = app
        .world_mut()
        .remove_non_send::<tonarack::audio::backend::PendingAudioEngine>()
        .unwrap();
    let mut audio_state = pending_engine.inner.take().unwrap();
    let rx = pending_engine.rx;

    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(240);
    let midi_injection_delay = std::time::Duration::from_secs(5);
    let mut midi_injected = false;
    let buffer_size = 512;
    let mut buffer = vec![0.0; buffer_size * 2];
    let mut found_audio = false;

    loop {
        assert!(
            start.elapsed() <= timeout,
            "Timeout waiting for audio output from DuophonicLead preset!"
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
                channel: 0,
                note: 36,
                velocity: 0.8,
            };
            backend
                .command_sender
                .send(tonarack::audio::backend::AudioCommand::InjectMidi(
                    target_id,
                    vec![tonarack::core::data_model::TimedMidiEvent { timing: 0, event }],
                ))
                .unwrap();
            midi_injected = true;
        }

        for _ in 0..10 {
            audio_state.process(&mut buffer, None, &rx);
            let max_amp = buffer.iter().fold(0.0f32, |max, x| max.max(x.abs()));

            if max_amp > 1e-5 {
                found_audio = true;
                break;
            }
        }

        let errors = &audio_state.last_validation_errors;
        assert!(
            errors.is_empty(),
            "DuophonicLead generated engine validation errors during graph allocation:\n{errors:#?}"
        );

        if found_audio {
            println!("Audio verification successful for DuophonicLead!");
            break;
        }

        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
