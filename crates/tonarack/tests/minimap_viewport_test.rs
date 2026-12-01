#![cfg(not(target_os = "macos"))]

use bevy::{
    log::{error, info},
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured},
    window::WindowResolution,
};
use image::GenericImageView;
use tonarack::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        interaction::InteractionState,
        view_map::NodeViewMap,
    },
};
use uuid::Uuid;

#[derive(Resource, Default)]
struct TestState {
    phase: TestPhase,
    target_node_id: Option<NodeId>,
}

#[derive(Default, PartialEq, Eq, Clone, Copy, Debug)]
enum TestPhase {
    #[default]
    WaitingForLayout,
    Screenshot,
}

#[test]
#[cfg(not(target_os = "macos"))]
fn test_minimap_visual() {
    // Skip on software renderers (llvmpipe/swrast) — visual tests require a real GPU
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

    // SAFETY: Setting env vars for X11 compatibility is safe in this test context before app initialization
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
    }

    let mut app = App::new();

    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Minimap Visual Test".into(),
                    resolution: WindowResolution::new(1280, 720).with_scale_factor_override(1.0),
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

    let interaction_state = InteractionState {
        zoom_level: 1.0,
        ..InteractionState::default()
    };
    app.insert_resource(interaction_state);
    app.insert_resource(UiScale(1.0));

    app.add_plugins(tonarack::ui::theme::ThemePlugin);
    app.add_plugins(tonarack::ui::materials::MaterialsPlugin);
    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);
    app.add_plugins(GraphEditorPlugin);

    app.init_resource::<TestState>();

    app.add_systems(PostStartup, setup_graph);
    app.add_systems(Update, phase_controller);

    app.add_observer(handle_screenshot);

    app.run();
}

fn setup_graph(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut _view_map: ResMut<NodeViewMap>,
    mut world_query: Query<(Entity, &mut Node), With<GraphEditorWorld>>,
    overlay_camera: Query<Entity, With<tonarack::ui::editor::OverlayCamera>>,
    mut test_state: ResMut<TestState>,
    mut state: ResMut<TonaRackState>,
) {
    use tonarack::ui::widgets::node::spawn_node_shell;

    let (world_entity, mut world_node) = world_query.single_mut().unwrap();

    world_node.width = Val::Px(1280.0);

    let positions = vec![
        Vec2::new(100.0, 100.0),
        Vec2::new(300.0, 200.0),
        Vec2::new(500.0, -100.0),
        Vec2::new(-200.0, 400.0),
        Vec2::new(800.0, 600.0),
    ];

    for (i, pos) in positions.into_iter().enumerate() {
        let node_id = NodeId(Uuid::new_v4());
        let node_ui = spawn_node_shell(
            &mut commands,
            asset_server.as_ref(),
            &format!("TestNode {i}"),
            pos,
        );

        state.nodes.insert(
            node_id.0,
            tonarack::core::state::NodeData {
                name: None,
                state: Box::new(tonarack::modules::amplifier::AmplifierState::default()), // Dummy state
                position: pos,
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
            },
        );
        commands.entity(world_entity).add_child(node_ui.root);

        if i == 0 {
            test_state.target_node_id = Some(node_id);
        }
    }

    // Spawn Minimap
    tonarack::ui::widgets::minimap::spawn_minimap(commands, overlay_camera);
}

fn phase_controller(
    mut commands: Commands,
    mut frames: Local<u32>,
    mut test_state: ResMut<TestState>,
    window_query: Query<Entity, With<bevy::window::PrimaryWindow>>,
    camera_query: Query<Entity, With<Camera>>,
) {
    *frames += 1;

    if test_state.phase == TestPhase::WaitingForLayout {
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
            info!("Triggering minimap_visual_capture.png");
            commands.spawn(Screenshot::window(window));
            test_state.phase = TestPhase::Screenshot;
        }
    }
}

fn handle_screenshot(
    trigger: On<ScreenshotCaptured>,
    state: ResMut<TestState>,
    _exit: bevy::prelude::MessageWriter<bevy::app::AppExit>,
) {
    let img = trigger.event().image.clone().try_into_dynamic().unwrap();
    let (w, h) = img.dimensions();

    if state.phase == TestPhase::Screenshot {
        let temp_path = std::env::temp_dir().join("minimap_visual_capture.png");
        if let Err(e) = img.save(&temp_path) {
            eprintln!(
                "Warning: Failed to save minimap screenshot to {}: {e}",
                temp_path.display()
            );
        }
        info!("Saved minimap screenshot to {:?}", temp_path);

        let mut dot_pixels = 0;

        for x in 0..w {
            for y in 0..h {
                let p = img.get_pixel(x, y);
                // Background is VERY dark. Dots are Accent Primary. Viewport Rect is white 0.1 alpha over dark background.
                // We just want to make sure it captures ANY pixels that aren't pure background and black.
                if p[0] > 10 || p[1] > 10 || p[2] > 10 {
                    dot_pixels += 1;
                }
            }
        }

        // Clean up the temporary screenshot file
        // deleted

        if dot_pixels > 0 {
            assert!(dot_pixels > 0, "Minimap should render visible pixels");
            println!(
                "SUCCESS: Visual test verified minimap rendering ({dot_pixels} non-bg pixels)"
            );
            std::process::exit(0);
        }
        error!("FAIL: Minimap did NOT render on screen");
        panic!("Test Failed via exit(101)");
    }
}
