use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo, Viewport},
    input::mouse::MouseButtonInput,
    prelude::*,
    window::{PrimaryWindow, WindowResolution},
};
use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::{
        context_menu::{
            ContextMenuAction, ContextMenuItem, ContextMenuState, handle_context_menu_interactions,
        },
        editor::{GraphCamera, GraphEditorWorld},
        interaction::handle_interactions,
    },
};
use vut::{Button, Interaction};

#[test]
fn test_right_click_spawns_node_at_correct_position() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(bevy::text::TextPlugin);
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.init_asset::<Shader>();
    app.init_asset::<Image>();
    app.init_asset::<Font>();

    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::gestures::PinchGesture>();
    app.add_message::<bevy::window::CursorMoved>();

    // Add Tona Resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    let mut registry = ModuleRegistry::default();
    registry.register::<tonarack::modules::oscillator::OscillatorModule>();
    app.insert_resource(registry);

    app.insert_resource(ContextMenuState::default());

    app.add_systems(Update, (debug_input, handle_interactions).chain());

    // Spawn Window
    let window_entity = app
        .world_mut()
        .spawn((
            Window {
                resolution: WindowResolution::new(800, 600),
                ..default()
            },
            PrimaryWindow,
        ))
        .id();

    // Spawn Camera
    let projection = bevy::math::proj::orthographic(0.0, 800.0, 0.0, 600.0, 0.0, 1000.0);
    app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(800, 600),
                ..default()
            }),
            computed: ComputedCameraValues {
                clip_from_view: projection,
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(800, 600),
                    ..default()
                }),
                ..default()
            },
            ..default()
        },
        GraphCamera,
        GlobalTransform::default(),
        Transform::from_xyz(0.0, 0.0, 500.0), // Match camera location
    ));

    // Spawn GraphScaler (Simulating Scale/Zoom)
    let scaler = app
        .world_mut()
        .spawn((
            Node::default(),
            Transform::from_scale(Vec3::splat(1.0)), // Neutral for test 1
            GlobalTransform::default(),
        ))
        .id();

    // Spawn GraphEditorWorld (Simulating Panning)
    let world = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            GraphEditorWorld,
            Transform::from_translation(Vec3::new(0.0, 0.0, 0.0)), // Neutral
            GlobalTransform::default(),
        ))
        .id();

    println!("SCALER ENTITY: {scaler:?}, WORLD ENTITY: {world:?}");
    app.world_mut().entity_mut(scaler).add_child(world);

    app.update(); // Flush transforms

    // --- Test Case 1: Neutral (No Pan, No Zoom) ---
    simulate_right_click_and_spawn(
        &mut app,
        window_entity,
        world,
        Vec2::new(400.0, 300.0),
        Vec2::new(400.0, 300.0),
    );

    // --- Test Case 2: Panned Graph ---
    // Panned by (100, 50). Translation says world moves item.
    if let Some(mut transform) = app.world_mut().get_mut::<Transform>(world) {
        transform.translation = Vec3::new(100.0, 50.0, 0.0);
    }
    if let Some(mut style) = app.world_mut().get_mut::<Node>(world) {
        style.left = Val::Px(100.0);
        style.top = Val::Px(50.0);
    }
    app.update();
    simulate_right_click_and_spawn(
        &mut app,
        window_entity,
        world,
        Vec2::new(400.0, 300.0),
        Vec2::new(300.0, 250.0),
    );

    // --- Test Case 3: Zoomed Graph ---
    // Reset Pan
    if let Some(mut transform) = app.world_mut().get_mut::<Transform>(world) {
        transform.translation = Vec3::ZERO;
    }
    if let Some(mut style) = app.world_mut().get_mut::<Node>(world) {
        style.left = Val::Px(0.0);
        style.top = Val::Px(0.0);
    }

    // Apply Zoom to Scaler
    if let Some(mut transform) = app.world_mut().get_mut::<Transform>(scaler) {
        transform.scale = Vec3::splat(2.0);
    }
    app.update();

    // Click at 400,300. Scale 2.0.
    simulate_right_click_and_spawn(
        &mut app,
        window_entity,
        world,
        Vec2::new(400.0, 300.0),
        Vec2::new(200.0, 150.0),
    );
}

fn simulate_right_click_and_spawn(
    app: &mut App,
    window_entity: Entity,
    world_entity: Entity,
    screen_pos: Vec2,
    expected_local_pos: Vec2,
) {
    // Set Cursor Position
    if let Some(mut window) = app.world_mut().get_mut::<Window>(window_entity) {
        window.set_cursor_position(Some(screen_pos));
    }

    // Simulate Right Click Press
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Right,
        state: bevy::input::ButtonState::Pressed,
        window: window_entity,
    });

    // Run interactions (sets world_position)
    app.update();

    // Verify Context Menu opened
    let state = app.world().resource::<ContextMenuState>();
    assert!(state.is_open, "Context Menu should be open");

    // Now simulate the spawn button click
    simulate_spawn_click(app);

    app.update(); // Flush commands from spawn action

    // Verify Spawned Node position
    let mut found = false;
    let mut query = app
        .world_mut()
        .query_filtered::<(Entity, &Node, &ChildOf), With<tonarack::audio::graph::NodeId>>();
    for (_entity, style, parent) in query.iter(app.world()) {
        if parent.0 == world_entity {
            found = true;
            let spawned_x = if let Val::Px(x) = style.left { x } else { 0.0 };
            let spawned_y = if let Val::Px(y) = style.top { y } else { 0.0 };
            println!("Spawned Node at ({spawned_x}, {spawned_y})");

            // Assert with tolerance due to float precision
            assert!(
                (spawned_x - expected_local_pos.x).abs() < 0.1,
                "Spawned X {} mismatch expected {}",
                spawned_x,
                expected_local_pos.x
            );
            assert!(
                (spawned_y - expected_local_pos.y).abs() < 0.1,
                "Spawned Y {} mismatch expected {}",
                spawned_y,
                expected_local_pos.y
            );
        }
    }
    assert!(found, "Node should be spawned");

    // Cleanup for next test case
    // Despawn node
    let mut nodes_to_despawn = Vec::new();
    let mut query = app
        .world_mut()
        .query_filtered::<Entity, With<tonarack::audio::graph::NodeId>>();
    for entity in query.iter(app.world()) {
        nodes_to_despawn.push(entity);
    }
    for e in nodes_to_despawn {
        app.world_mut().despawn(e);
    }

    // Reset ContextMenuState
    let mut state = app.world_mut().resource_mut::<ContextMenuState>();
    state.is_open = false;

    // Release mouse button
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Right);
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Right,
        state: bevy::input::ButtonState::Released,
        window: window_entity,
    });
}

fn simulate_spawn_click(app: &mut App) {
    let mut system_state: bevy::ecs::system::SystemState<(
        Commands,
        tonarack::ui::context_menu::ContextMenuInteractionParams,
    )> = bevy::ecs::system::SystemState::new(app.world_mut());

    // Spawn dummy item
    let button = app
        .world_mut()
        .spawn((
            Node::default(),
            Button,
            Interaction::Pressed,
            ContextMenuItem(ContextMenuAction::SpawnNode("Oscillator".to_string())),
        ))
        .id();

    let (commands, params) = system_state.get_mut(app.world_mut()).unwrap();
    handle_context_menu_interactions(commands, params);
    system_state.apply(app.world_mut());

    // Despawn dummy item
    app.world_mut().despawn(button);
}

fn debug_input(mouse: Res<ButtonInput<MouseButton>>) {
    println!(
        "DEBUG INPUT: Right just_pressed: {}, pressed: {}",
        mouse.just_pressed(MouseButton::Right),
        mouse.pressed(MouseButton::Right)
    );
}
