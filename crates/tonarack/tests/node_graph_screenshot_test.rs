#![cfg(not(target_os = "macos"))]

use bevy::{
    log::info,
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured},
    window::WindowResolution,
};
use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::{
        editor::GraphEditorPlugin,
        interaction::InteractionState,
        ui_actions::{SpawnNodeOptions, spawn_node_dynamic},
        view_map::NodeViewMap,
    },
};

#[derive(Resource, Default)]
struct TestState {
    phase: TestPhase,
    node_index: usize,
    nodes_to_test: Vec<String>,
}

#[derive(Default, PartialEq, Eq, Clone, Copy, Debug)]
enum TestPhase {
    #[default]
    Init,
    WaitingForLayout,
    Screenshot,
    Done,
}

#[test]
#[cfg(not(target_os = "macos"))]
fn test_node_graph_screenshots() {
    // Skip on software renderers (llvmpipe/swrast) — screenshot tests require a real GPU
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
        println!("Skipping visual test: no hardware GPU (software renderer detected)");
        return;
    }

    // SAFETY: Setting env vars before any threads are spawned.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1"); // disable audio out to avoid failure if no audio device
    }

    let mut app = App::new();

    app.add_plugins(
        DefaultPlugins
            .build()
            .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Node Graph Screenshot Test".into(),
                    resolution: WindowResolution::new(1280, 720),
                    ..default()
                }),
                ..default()
            })
            .set(ImagePlugin::default_nearest())
            .set(bevy::winit::WinitPlugin {
                run_on_any_thread: true,
            }),
    );

    app.init_resource::<UiScale>();
    app.init_resource::<NodeViewMap>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();

    let mut module_registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut module_registry);
    app.insert_resource(module_registry);

    let interaction_state = InteractionState {
        zoom_level: 1.0,
        ..Default::default()
    };
    app.insert_resource(interaction_state);
    app.insert_resource(UiScale(1.0));

    app.add_plugins(tonarack::ui::theme::ThemePlugin);
    app.add_plugins(tonarack::ui::materials::MaterialsPlugin);
    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);
    app.add_plugins(GraphEditorPlugin);

    app.insert_resource(TestState {
        phase: TestPhase::Init,
        node_index: 0,
        nodes_to_test: vec![
            "Oscillator".into(),
            "Ladder Filter".into(),
            "Amplifier".into(),
            "Envelope".into(),
            "Output".into(),
            "Midi Input".into(),
            "Note to Freq".into(),
            "Drum Machine".into(),
            "Delay".into(),
            "Reverb".into(),
            "Sampler".into(),
            "Universal Sequencer".into(),
        ],
    });

    app.add_systems(Update, phase_controller);
    app.add_observer(handle_screenshot);

    app.run();
}

#[derive(bevy::ecs::system::SystemParam)]
struct PhaseControllerParams<'w, 's> {
    commands: Commands<'w, 's>,
    test_state: ResMut<'w, TestState>,
    window_query: Query<'w, 's, Entity, With<bevy::window::PrimaryWindow>>,
    camera_query: Query<'w, 's, Entity, With<Camera>>,
    asset_server: Res<'w, AssetServer>,
    registry: Res<'w, ModuleRegistry>,
    state: ResMut<'w, TonaRackState>,
}

fn phase_controller(mut frames: Local<u32>, params: PhaseControllerParams) {
    let mut commands = params.commands;
    let mut test_state = params.test_state;
    let window_query = params.window_query;
    let camera_query = params.camera_query;
    let asset_server = params.asset_server;
    let registry = params.registry;
    let mut state = params.state;
    *frames += 1;

    match test_state.phase {
        TestPhase::Init => {
            if test_state.node_index >= test_state.nodes_to_test.len() {
                test_state.phase = TestPhase::Done;
                return;
            }

            // Spawn node
            let node_name = &test_state.nodes_to_test[test_state.node_index];
            info!("Spawning node: {}", node_name);

            spawn_node_dynamic(
                &mut commands,
                &asset_server,
                &registry,
                &mut state,
                tonarack::ui::ui_actions::DynamicNodeParams {
                    name: node_name,
                    pos: Vec2::new(0.0, 0.0),
                    options: SpawnNodeOptions::default(),
                },
            );

            test_state.phase = TestPhase::WaitingForLayout;
            *frames = 0;
        }
        TestPhase::WaitingForLayout => {
            if *frames < 100 {
                return;
            }
            for cam in camera_query.iter() {
                commands.entity(cam).insert((
                    bevy::core_pipeline::tonemapping::Tonemapping::None,
                    bevy::render::view::ColorGrading::default(),
                ));
            }

            if let Some(window) = window_query.iter().next() {
                commands.spawn(Screenshot::window(window));
                test_state.phase = TestPhase::Screenshot;
            }
        }
        TestPhase::Screenshot | TestPhase::Done => {
            // Waiting for observer / done
        }
    }
}

fn handle_screenshot(
    trigger: On<ScreenshotCaptured>,
    mut state: ResMut<TestState>,
    mut exit: bevy::prelude::MessageWriter<bevy::app::AppExit>,
) {
    let img = trigger.event().image.clone().try_into_dynamic().unwrap();
    let node_name = &state.nodes_to_test[state.node_index];

    let temp_path =
        std::env::temp_dir().join(format!("screenshot_{}.png", node_name.replace(' ', "_")));
    if let Err(e) = img.save(&temp_path) {
        eprintln!(
            "Warning: Failed to save screenshot to {}: {e}",
            temp_path.display()
        );
    }
    info!("Saved screenshot to {:?}", temp_path);

    state.node_index += 1;
    assert!(
        state.node_index <= state.nodes_to_test.len(),
        "Node index should not exceed test count"
    );
    if state.node_index >= state.nodes_to_test.len() {
        exit.write(bevy::app::AppExit::Success);
    } else {
        state.phase = TestPhase::Init;
    }
}
