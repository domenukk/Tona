use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    ui::{
        editor::{GraphCamera, GraphEditorWorld},
        view_map::NodeViewMap,
    },
};

#[test]
fn test_cable_moves_with_world_pan() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // 1. Add AssetPlugin FIRST
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::render::camera::CameraPlugin);

    // 2. Init Assets (Critical for UiPlugin to find them)
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();

    // 3. Add DefaultPlugins
    app.add_plugins(
        DefaultPlugins
            .build()
            .disable::<bevy::asset::AssetPlugin>() // Added manually above
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::pbr::PbrPlugin>()
            .disable::<bevy::render::RenderPlugin>()
            .disable::<bevy::ui::UiPlugin>() // Disable UiPlugin here, add manually later
            .disable::<bevy::text::TextPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>()
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Headless Test".into(),
                    resolution: bevy::window::WindowResolution::new(800, 600),
                    ..default()
                }),
                exit_condition: bevy::window::ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            }),
    );

    // 4. Init Resources
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<bevy::picking::hover::HoverMap>();
    app.init_resource::<bevy::picking::pointer::PointerMap>();
    app.init_resource::<bevy::prelude::PointerState>();

    // ManualTextureViews is required because CameraPlugin is added but RenderPlugin is disabled
    app.init_resource::<bevy::render::texture::ManualTextureViews>();

    // 5. Add UI/Text Plugins
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::ui::UiPlugin);

    // Register events
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();

    // Setup Resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    // Manual Window Spawn Removed

    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);
    app.add_systems(
        PostUpdate,
        tonarack::ui::editor::sync_world_transform_from_style,
    );

    // Spawn GraphCamera

    // Spawn GraphCamera
    let camera_entity = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera {
                order: 0,
                ..default()
            },
            GraphCamera,
            Projection::Orthographic(OrthographicProjection::default_2d()),
            Transform::default(),
            GlobalTransform::default(),
            bevy::ui::IsDefaultUiCamera,
        ))
        .id();

    // Spawn World and Node
    let world_entity = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Vw(100.0),
                height: Val::Vh(100.0),
                left: Val::Px(0.0), // Initial Pan
                top: Val::Px(0.0),
                position_type: PositionType::Absolute,
                ..default()
            },
            bevy::ui::UiTargetCamera(camera_entity),
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    let node_id = NodeId(uuid::Uuid::new_v4());
    let node_entity = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                left: Val::Px(100.0),
                top: Val::Px(100.0),
                position_type: PositionType::Absolute,
                ..default()
            },
            node_id,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(world_entity)
        .id();

    // Spawn Port
    app.world_mut()
        .spawn((
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                ..default()
            },
            tonarack::ui::widgets::ports::Port {
                node_id,
                pin_id: "out".to_string(),
                data_type: tonarack::audio::graph::DataType::Audio,
                is_input: false, // Output
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(node_entity);

    // Run Frames to settle layout
    app.update();
    app.update();
    app.update();

    // Check Initial Position
    let initial_map = app.world().resource::<NodeViewMap>();
    let initial_pos = initial_map
        .port_positions
        .get(&(node_id, "out".to_string()))
        .copied();
    eprintln!("Initial Port Pos: {initial_pos:?}");
    assert!(initial_pos.is_some(), "Port should be in NodeViewMap");
    let p1 = initial_pos.unwrap();

    // PAN THE WORLD (Move World Node)
    if let Some(mut style) = app.world_mut().get_mut::<Node>(world_entity) {
        style.left = Val::Px(50.0); // Shift Right by 50
    }

    // Run Frames
    app.update();
    app.update();

    // Check New Position
    let new_map = app.world().resource::<NodeViewMap>();
    let new_pos = new_map
        .port_positions
        .get(&(node_id, "out".to_string()))
        .copied();
    assert!(new_pos.is_some());
    let p2 = new_pos.unwrap();

    let diff = p2.x - p1.x;

    assert!(
        (diff - 50.0).abs() < 1.0,
        "Port should move with World Pan. Expected diff ~50.0, got {diff}"
    );

    // 1. Update Camera Scale
    if let Some(mut proj) = app
        .world_mut()
        .query::<&mut Projection>()
        .iter_mut(app.world_mut())
        .next()
        && let Projection::Orthographic(ref mut ortho) = *proj
    {
        ortho.scale = 0.5;
    }

    // 2. Simulate Pan Compensation (Content Move)
    if let Some(mut style) = app.world_mut().get_mut::<Node>(world_entity) {
        let current = match style.left {
            Val::Px(v) => v,
            _ => 0.0,
        };
        style.left = Val::Px(current + 200.0);
    }

    // Run Frames
    app.update();
    app.update();

    let scaled_map = app.world().resource::<NodeViewMap>();
    let scaled_pos = scaled_map
        .port_positions
        .get(&(node_id, "out".to_string()))
        .copied()
        .unwrap();

    let zoom_pan_diff = scaled_pos.x - p2.x;
    eprintln!("Zoom Pan Diff X: {zoom_pan_diff}");

    // Expect movement due to Pan Compensation
    assert!(
        (zoom_pan_diff - 200.0).abs() < 1.0,
        "Port should move due to Zoom Pan Compensation. Expected ~200.0, got {zoom_pan_diff}"
    );
}
