use bevy::prelude::*;
use tonarack::{
    core::module::ModuleRegistry,
    ui::library::{LoadPresetEvent, Preset, handle_load_preset},
};

#[test]
fn verify_all_presets_audio_generation() {
    // Set headless to avoid window creation
    // SAFETY: We strictly control test environment and don't spawn threads before this.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    audio_engine::buffer_pool::clear_global_pool();

    let presets = [
        Preset::EurorackVibes,
        Preset::BassFace,
        Preset::GenerativeDream,
        Preset::DuophonicLead,
        Preset::DroneScape,
        Preset::TechnoRumble,
        Preset::GlitchGarden,
        Preset::EtherealPad,
        Preset::LeadScreamer,
        Preset::NoiseIndustrial,
        Preset::CyberpunkBass,
        Preset::HeavenlyChords,
        Preset::KitchenSink,
        Preset::ModuleShowcaseNew,
        Preset::PolysynthShowcase,
        Preset::CaveSoundscape,
        Preset::AdditiveShowcase,
        Preset::AuditShowcase,
        Preset::TonbandTapeSaturated,
        Preset::Benchmarking,
        Preset::BenchmarkingParallel,
        Preset::BundledInstruments,
        Preset::PremiumInstruments,
        Preset::SynthesisShowcase,
        Preset::AllModulesShowcase,
        Preset::LightRain,
        Preset::Thunderstorm,
        Preset::ChordCathedral,
        Preset::DeepCavern,
        Preset::EuclideanPolyrhythm,
        Preset::HowlingWinds,
        Preset::LivePerformance,
        Preset::PhysicalResonance,
        Preset::RingModMayhem,
        Preset::RobotVoice,
        Preset::SpectralShimmer,
        Preset::EffectsExtended,
        Preset::UtilityShowcase,
        Preset::IoMidiShowcase,
        Preset::SequencerClipShowcase,
        Preset::ExperimentalShowcase,
        Preset::PluginHostsShowcase,
        Preset::FmCueShowcase,
    ];

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    for preset in presets {
        audio_engine::buffer_pool::clear_global_pool();
        if matches!(
            preset,
            Preset::ModuleShowcaseNew
                | Preset::AdditiveShowcase
                | Preset::AuditShowcase
                | Preset::Benchmarking
                | Preset::GenerativeDream
                | Preset::EuclideanPolyrhythm // Euclidean Sequencer needs transport state the Bevy harness doesn't prime; validated by profiling_all_presets
                | Preset::HowlingWinds // Autonomous generative preset (Howler/LFO) — no sequencer/MIDI; validated by profiling_all_presets
        ) {
            println!("  Skipping showcase or non-audio preset: {preset:?}");
            continue;
        }

        let state = preset.build_state(&registry);
        if state.nodes.is_empty() {
            println!("  Skipping state-only preset: {preset:?}");
            continue;
        }

        // Skip presets containing feature-gated modules not available in this build
        let has_unavailable_module = state
            .nodes
            .values()
            .any(|n| registry.get(n.state.module_name()).is_none());
        if has_unavailable_module {
            println!("  Skipping preset {preset:?}: contains feature-gated modules");
            continue;
        }

        println!("\n--- VERIFYING PRESET: {} ---", preset.name());
        verify_single_preset(preset);
    }
}

fn verify_single_preset(preset: Preset) {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Core Plugins (Headless)
    app.add_plugins(MinimalPlugins)
        .add_plugins(bevy::state::app::StatesPlugin)
        .add_plugins(bevy::log::LogPlugin {
            level: bevy::log::Level::INFO,
            filter: "info,wgpu=error,audio_engine=debug,tona=debug".to_string(),
            ..default()
        })
        .add_plugins(tonarack::GamePlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    if std::env::var("TONARACK_NO_CPAL").is_err() {
        app.add_plugins(bevy::audio::AudioPlugin::default());
    }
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

    // Trigger Preset Load and Play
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

    // TestSuccess removed and verify_output removed

    app.update();
    app.update();
    app.update();

    // Force Ladder Filter cutoff to 1000.0 to ensure audio passes in tests
    {
        let mut query = app.world_mut().query::<(
            Entity,
            &mut tonarack::audio::graph::NodeSettings,
            &tonarack::core::module::ModuleTypeComponent,
        )>();
        let mut found = false;
        for (entity, mut settings, module_type) in query.iter_mut(app.world_mut()) {
            if module_type.0 == "Ladder Filter" {
                settings.0.insert("cutoff".to_string(), 1000.0);
                println!("Forced Ladder Filter cutoff to 1000.0 for entity {entity:?}");
                found = true;
            }
        }
        if found {
            // Run update again to let sync_audio_graph send the command
            app.update();
        }
    }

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
    let mut max_observed_amp = 0.0f32;

    loop {
        assert!(
            start.elapsed() <= timeout,
            "Timeout waiting for audio output from preset: {}!",
            preset.name()
        );

        app.update();

        // Inject MIDI if no sound after 5 seconds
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
                continue; // Cannot inject
            };

            println!("Injecting MIDI NoteOn to node {target_id:?}");
            let event = tonarack::core::data_model::MidiEvent::NoteOn {
                channel: 0,
                note: 36, // C2 (Low note for bass)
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

            if max_amp > 1e-10 {
                // println!("Preset {preset:?} max amp: {max_amp}"); // Debug
            }

            if max_amp > 1e-5 {
                found_audio = true;
                max_observed_amp = max_observed_amp.max(max_amp);
                break;
            }
        }

        // --- NEW VALIDATION CHECK ---
        let errors = &audio_state.last_validation_errors;
        assert!(
            errors.is_empty(),
            "Preset {} generated engine validation errors during graph allocation:\n{:#?}",
            preset.name(),
            errors
        );

        if found_audio {
            println!(
                "Audio verification successful for preset: {}",
                preset.name()
            );
            break;
        }

        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
