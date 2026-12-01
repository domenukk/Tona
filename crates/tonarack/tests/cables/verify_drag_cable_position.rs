use bevy::{prelude::*, ui::UiScale};
use tonarack::{
    audio::graph::NodeId,
    ui::{
        editor::GraphEditorWorld,
        interaction::{InteractionMode, InteractionState},
        view_map::NodeViewMap,
        widgets::{
            cables_3d::{Cable3d, sync_drag_cable_3d},
            // NodePortLocations, // Removed as per instruction
        },
    },
};

#[test]
fn test_drag_cable_position() {
    // 1. Resources & Plugins
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);

    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<Assets<Mesh>>();
    app.init_resource::<Assets<ColorMaterial>>();
    app.init_resource::<NodeViewMap>();
    app.insert_resource(tonarack::core::state::TonaRackState::new_default());
    app.insert_resource(UiScale(1.0)); // Test with Scale 1.0 first
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::ui::widgets::cables_3d::PortVisualMap>();

    // 2. Setup World & Cameras
    let _editor_world = app
        .world_mut()
        .spawn((
            GraphEditorWorld,
            bevy::ui::UiTransform::default(),
            GlobalTransform::IDENTITY,
            Transform::IDENTITY,
        ))
        .id();

    // Spawn GraphCamera (Standard UI Camera)
    // Manually set GlobalTransform to simulate valid state without running propagation
    let cam_pos = Vec3::new(100.0, -100.0, 500.0);
    let _camera = app
        .world_mut()
        .spawn((
            Camera2d,
            tonarack::ui::editor::GraphCamera,
            tonarack::ui::editor::CableCamera,
            Camera {
                order: 0,
                ..default()
            },
            Projection::Orthographic(OrthographicProjection {
                viewport_origin: Vec2::new(0.0, 1.0), // Top-Left
                scale: 1.0,
                ..OrthographicProjection::default_2d()
            }),
            GlobalTransform::from(Transform::from_translation(cam_pos)),
            Transform::from_translation(cam_pos), // Simulate Pan
        ))
        .id();

    // 3. Setup Interaction State
    let source_node = NodeId(uuid::Uuid::new_v4());

    // Spawn Source Port (Required for Logic now)
    let source_entity = app
        .world_mut()
        .spawn((
            tonarack::ui::widgets::ports::Port {
                node_id: source_node,
                pin_id: "out".to_string(),
                data_type: tonarack::audio::graph::DataType::Audio,
                is_input: false,
            },
            GlobalTransform::from_xyz(100.0, 200.0, 0.0), // Some known location
            bevy::ui::UiTransform::default(),
            ComputedNode::default(), // Required for size query
        ))
        .id();

    // Simulate Dragging Mode
    {
        let mut interaction = app.world_mut().resource_mut::<InteractionState>();
        interaction.mode = InteractionMode::DraggingWire {
            source_node,
            source_pin: "out".to_string(),
            source_entity,
        };
        // Set Cursor to (500, 500) Screen Space
        interaction.cursor_pos = Vec2::new(500.0, 500.0);
        interaction.cursor_world_pos = Vec2::new(600.0, -600.0);
    }

    // 4. Run System
    app.add_systems(Update, sync_drag_cable_3d);

    // Run once to spawn
    app.update();

    // 5. Inspect Cable
    let mut query = app.world_mut().query::<&Cable3d>();
    let cable = query.iter(app.world()).next().unwrap();

    assert!(cable.is_drag, "Should be drag cable");

    let target = cable.mouse_target.unwrap();

    println!("Cursor Pos: (500, 500)");
    println!("Calculated Target: {target:?}");

    assert!(
        (target.x - 500.0).abs() < 1.0,
        "Target X should be exactly the screen space cursor X (500.0). Got: {}",
        target.x
    );
    assert!(
        (target.y - 500.0).abs() < 1.0,
        "Target Y should be exactly the screen space cursor Y (500.0). Got: {}",
        target.y
    );
}
