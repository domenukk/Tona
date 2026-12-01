use bevy::prelude::*;
use tonarack::{
    audio::backend::AudioBackend,
    core::module::ModuleRegistry,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        interaction::InteractionState,
        library::{LoadPresetEvent, Preset},
    },
};

#[derive(Resource)]
struct TestSequence {
    presets_to_test: Vec<Preset>,
    frames_waited: u32,
    finished: bool,
}

fn main() {
    // Skip on software renderers (llvmpipe/swrast) — this test requires a real GPU
    let renderer = match std::process::Command::new("glxinfo")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
        Err(e) => {
            eprintln!("glxinfo unavailable, assuming software renderer: {e}");
            String::new()
        }
    };
    if renderer.contains("llvmpipe") || renderer.contains("swrast") || renderer.is_empty() {
        println!("Skipping preset framing test: no hardware GPU (software renderer detected)");
        return;
    }

    // SAFETY: Modifying the environment is safe here because it executes at the very beginning of `main` before any other threads are spawned.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
    }

    let mut app = App::new();

    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Preset Framing Test".into(),
            resolution: bevy::window::WindowResolution::new(1920, 1080),
            ..default()
        }),
        ..default()
    }));

    app.init_resource::<UiScale>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::audio::graph::AudioGraph>();
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);
    app.init_resource::<tonarack::audio::backend::SyncState>();

    // Mock AudioBackend
    let tx = audio_engine::queues::CommandQueue::new();
    app.insert_resource(AudioBackend {
        command_sender: tx,
        ..Default::default()
    });

    app.add_plugins(tonarack::ui::theme::ThemePlugin);
    app.add_plugins(GraphEditorPlugin);

    // Provide all presets
    app.insert_resource(TestSequence {
        presets_to_test: vec![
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
        ],
        frames_waited: 0,
        finished: false,
    });

    // Add the library system that does the framing
    app.add_message::<LoadPresetEvent>();
    app.add_systems(Update, tonarack::ui::library::handle_load_preset);
    app.add_systems(Update, run_test_sequence);

    app.run();
}

fn run_test_sequence(
    mut commands: Commands,
    mut seq: ResMut<TestSequence>,
    interaction_state: Option<Res<InteractionState>>,
    world_query: Query<&Node, With<GraphEditorWorld>>,
    mut exit: bevy::prelude::MessageWriter<bevy::app::AppExit>,
) {
    if seq.finished {
        return;
    }

    if seq.frames_waited == 0 {
        if let Some(preset) = seq.presets_to_test.pop() {
            println!("Testing preset: {preset:?}");
            commands.write_message(LoadPresetEvent(preset));
        } else {
            println!("All presets tested successfully!");
            exit.write(bevy::app::AppExit::Success);
            seq.finished = true;
        }
    } else if seq.frames_waited == 1 {
    } else if seq.frames_waited == 2 {
        if let Some(interaction_state) = interaction_state {
            // Verify state
            let zoom = interaction_state.zoom_level;
            let target_zoom = interaction_state.target_zoom_level;

            let world_node = world_query.iter().next().unwrap();
            let left = match world_node.left {
                Val::Px(v) => v,
                _ => 0.0,
            };
            let top = match world_node.top {
                Val::Px(v) => v,
                _ => 0.0,
            };

            println!(
                "Result -> Zoom: {zoom:.2}, target: {target_zoom:.2}, Pan: ({left:.1}, {top:.1})"
            );

            assert!(
                (0.1..=2.0).contains(&zoom),
                "Zoom level is weirdly calculated (was {zoom:.2})"
            );
        }

        // Setup for next preset
        seq.frames_waited = 0;
        return;
    }

    seq.frames_waited += 1;
}
