use bevy::{
    camera::Viewport,
    ecs::system::RunSystemOnce,
    input::mouse::MouseButtonInput,
    prelude::*,
    window::{CursorMoved, PrimaryWindow, WindowResolution},
};
use tonarack::ui::{editor::GraphEditorWorld, widgets::node::spawn_node_shell};
use vut::Interaction;

#[test]

fn test_ui_node_deletion() {
    let mut app = App::new();

    // Minimal headless plugins
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::log::LogPlugin::default());
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::camera::CameraPlugin);

    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::ui::UiPlugin);
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.add_systems(Update, |mut q: Query<&mut ViewVisibility>| {
        for mut v in &mut q {
            v.set(Box::new(ViewVisibility::default())).unwrap();
        }
    });

    app.init_resource::<Time>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();

    // Register events
    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();

    // Tona Resources
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_systems(Update, tonarack::ui::interaction::handle_interactions);
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    // Spawn Primary Window (800x600)
    app.world_mut().spawn((
        Window {
            title: "Test Window".into(),
            resolution: WindowResolution::new(800, 600),
            ..default()
        },
        PrimaryWindow,
    ));

    // Spawn GraphCamera
    let graph_cam = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera {
                viewport: Some(Viewport {
                    physical_position: UVec2::ZERO,
                    physical_size: UVec2::new(800, 600),
                    ..default()
                }),
                ..default()
            },
            GlobalTransform::default(),
            Transform::from_xyz(0.0, 0.0, 500.0),
            tonarack::ui::editor::GraphCamera,
        ))
        .id();

    // Setup: Spawn GraphEditorWorld with required components for InteractionWorldQuery
    app.world_mut().spawn((
        GraphEditorWorld,
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        UiTargetCamera(graph_cam),
    ));

    // Spawn OverlayCamera
    let overlay_cam = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera {
                order: 10,
                viewport: Some(Viewport {
                    physical_position: UVec2::ZERO,
                    physical_size: UVec2::new(800, 600),
                    ..default()
                }),
                ..default()
            },
            GlobalTransform::default(),
            Transform::from_xyz(0.0, 0.0, 500.0),
            Projection::default(),
            tonarack::ui::editor::OverlayCamera,
        ))
        .id();

    // Spawn TrashZone
    // ...
    app.world_mut().spawn((
        tonarack::ui::editor::TrashZone,
        Node {
            width: Val::Px(80.0),
            height: Val::Px(80.0),
            ..default()
        },
        UiTargetCamera(overlay_cam),
        // Screen (60, 540) -> World (-340, -240). Z=0.0 to be safely in view.
        GlobalTransform::from_translation(Vec3::new(-340.0, -240.0, 0.0)),
        ComputedNode {
            size: Vec2::new(80.0, 80.0),
            ..default()
        },
        Visibility::Visible,
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    app.update();

    let asset_server = app.world().resource::<AssetServer>().clone();
    let mut commands = app.world_mut().commands();

    // Spawn Node
    let node_ui = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Test Node",
        Vec2::new(300.0, 300.0), // Start far away
    );
    let node_entity = node_ui.root;
    commands
        .entity(node_entity)
        .insert(tonarack::audio::graph::NodeId::default());

    app.update();

    // Find Header Entity
    let mut header_entity = Entity::PLACEHOLDER;
    {
        let world = app.world_mut();
        let mut query = world.query::<(Entity, &Children)>();
        for (e, children) in query.iter(world) {
            if e == node_entity {
                for child in children {
                    if world
                        .get::<tonarack::ui::widgets::node::NodeHeader>(*child)
                        .is_some()
                    {
                        header_entity = *child;
                        break;
                    }
                }
            }
        }
    }
    assert!(
        header_entity != Entity::PLACEHOLDER,
        "Node Header not found"
    );

    // 1. Start Drag on Header
    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world_mut())
        .unwrap();

    // Set Header Interaction to Pressed
    *app.world_mut()
        .get_mut::<Interaction>(header_entity)
        .unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    // Set Cursor to Node Pos (Offset to be safely in header)
    let cursor_pos = Vec2::new(350.0, 310.0);
    if let Some(mut window) = app.world_mut().get_mut::<Window>(window_entity) {
        window.set_cursor_position(Some(cursor_pos));
    }
    // Send CursorMoved
    app.world_mut().write_message(CursorMoved {
        window: window_entity,
        position: cursor_pos,
        delta: None,
    });
    // Send MouseButtonInput
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: bevy::input::ButtonState::Pressed,
        window: window_entity,
    });

    // app.update(); // Process Drag Start - REPLACED WITH MANUAL SYSTEM RUN
    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::interaction::handle_interactions),
    );

    let state = app
        .world()
        .resource::<tonarack::ui::interaction::InteractionState>();

    assert!(
        matches!(
            state.mode,
            tonarack::ui::interaction::InteractionMode::DraggingNode(_)
        ),
        "Should be dragging node"
    );

    // 2. Drag to Trash (60, 540)
    if let Some(mut window) = app.world_mut().get_mut::<Window>(window_entity) {
        window.set_cursor_position(Some(Vec2::new(60.0, 540.0)));
    }
    // Update Drag Pos requires cursor motion or manual set
    app.world_mut().write_message(CursorMoved {
        window: window_entity,
        position: Vec2::new(60.0, 540.0),
        delta: None,
    });

    // Update to process drag movement
    app.update();

    // 3. Release Mouse
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: bevy::input::ButtonState::Released,
        window: window_entity,
    });

    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::interaction::handle_interactions),
    );

    // Process commands from handle_interactions
    app.update();

    // Tick time to allow the 0.3s despawn animation to complete
    std::thread::sleep(std::time::Duration::from_millis(400));

    // Process animation update (issues despawn)
    app.update();

    // Process despawn command
    app.update();

    // 4. Verify Node Despawned
    let is_animating_despawn = app
        .world()
        .get::<vut::animations::DespawnOnAnimationComplete>(node_entity)
        .is_some();

    assert!(
        app.world().get_entity(node_entity).is_err() || is_animating_despawn,
        "Node should have been deleted (or animating despawn)"
    );
}
