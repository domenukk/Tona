use std::collections::HashMap;

use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        interaction::{GraphInteractionPlugin, InteractionMode, InteractionState},
        widgets::{cables_3d::Cables3dPlugin, node::NodePortLocations, ports::Port},
    },
};
use vut::Interaction;

// Common setup helper
fn setup_app() -> (App, NodeId, NodeId, Entity, Entity) {
    let mut app = App::new();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::log::LogPlugin {
        level: bevy::log::Level::DEBUG,
        filter: "tona=debug,wgpu=error".to_string(),
        ..default()
    });
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());
    app.add_plugins(bevy::render::camera::CameraPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());

    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>();
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::Touches>();
    // Use add_message instead of add_event to avoid deprecation warnings
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();

    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<tonarack::ui::view_map::NodeViewMap>();

    // Explicitly set 800x600 resolution (u32 for this Bevy version)
    app.world_mut().spawn(Window {
        resolution: bevy::window::WindowResolution::new(800, 600),
        ..default()
    });

    // Tona Plugins
    app.add_plugins(tonarack::ui::theme::ThemePlugin);
    app.add_plugins(tonarack::ui::materials::MaterialsPlugin);
    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin);

    // Core Plugins
    app.add_plugins(GraphEditorPlugin);
    app.add_plugins(Cables3dPlugin);
    app.add_plugins(GraphInteractionPlugin);

    // Init Resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();

    // Mock Layout System
    app.add_systems(Update, |_q: Query<&mut Transform, With<Node>>| {});

    // Explicitly spawn GraphCamera to ensure it exists for interaction queries
    app.world_mut().spawn((
        Camera2d,
        Camera {
            order: 0,
            is_active: true,
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            scale: 1.0,
            viewport_origin: Vec2::new(0.0, 1.0), // Top-Left Origin
            near: -1000.0,
            far: 1000.0,
            ..OrthographicProjection::default_2d()
        }),
        Transform::default(),
        GlobalTransform::default(),
        bevy::camera::visibility::VisibleEntities::default(),
        bevy::camera::primitives::Frustum::default(),
        tonarack::ui::editor::GraphCamera,
    ));

    let source_node = NodeId::default();
    let target_node = NodeId::default();

    // Spawn Editor World
    app.update();
    let world_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .unwrap();

    let mut inputs = HashMap::new();
    inputs.insert("in".to_string(), Vec2::new(0.0, 0.0));
    let mut outputs = HashMap::new();
    outputs.insert("out".to_string(), Vec2::new(0.0, 0.0));

    // Spawn Source Node (N1) at (300, -300) World -> (300, 300) Screen
    let n1 = app
        .world_mut()
        .spawn((
            source_node,
            Node::default(),
            Transform::from_translation(Vec3::new(300.0, -300.0, 0.0)),
            GlobalTransform::from_translation(Vec3::new(300.0, -300.0, 0.0)),
            ComputedNode::default(),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(world_entity)
        .id();

    app.world_mut().entity_mut(n1).insert(NodePortLocations {
        inputs: inputs.clone(),
        outputs: outputs.clone(),
    });

    // Spawn Target Node (N2) at (500, -300) World -> (500, 300) Screen
    let n2 = app
        .world_mut()
        .spawn((
            target_node,
            Node::default(),
            Transform::from_translation(Vec3::new(500.0, -300.0, 0.0)),
            GlobalTransform::from_translation(Vec3::new(500.0, -300.0, 0.0)),
            ComputedNode::default(),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .set_parent_in_place(world_entity)
        .id();

    app.world_mut().entity_mut(n2).insert(NodePortLocations {
        inputs: inputs.clone(),
        outputs: outputs.clone(),
    });

    // Spawn Ports
    // Source Out Port at (300, -300)
    let port_out = app
        .world_mut()
        .spawn((
            Port {
                node_id: source_node,
                pin_id: "out".to_string(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::default(),
            Transform::from_translation(Vec3::new(300.0, -300.0, 0.0)),
            GlobalTransform::from_translation(Vec3::new(300.0, -300.0, 0.0)),
            Node::default(),
        ))
        .set_parent_in_place(n1)
        .id();

    // Target In Port at (500, -300)
    let port_in = app
        .world_mut()
        .spawn((
            Port {
                node_id: target_node,
                pin_id: "in".to_string(),
                is_input: true,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::default(),
            Transform::from_translation(Vec3::new(500.0, -300.0, 0.0)),
            GlobalTransform::from_translation(Vec3::new(500.0, -300.0, 0.0)),
            Node::default(),
        ))
        .set_parent_in_place(n2)
        .id();

    app.update();

    (app, source_node, target_node, port_out, port_in)
}

#[test]
fn test_click_click_connect() {
    let (mut app, source_node, target_node, port_out, port_in) = setup_app();

    // Helper to send click events
    let send_click = |app: &mut App, btn: MouseButton, state: bevy::input::ButtonState| {
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<Window>>()
            .iter(app.world())
            .next()
            .unwrap();
        app.world_mut()
            .write_message(bevy::input::mouse::MouseButtonInput {
                button: btn,
                state,
                window,
            });
    };

    // 1. Hover & Click Output Port (Move -> Press -> Release for Tap)
    // Move Cursor to Output Port (300, 300)
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(Vec2::new(300.0, 300.0)));
    }
    app.update();

    // Click (Press)
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Pressed;
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    app.update(); // Process Press

    // Release immediately (Tap)
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Hovered; // Simulating release

    app.update(); // Process Release

    // 2. Verify WiringPending State
    {
        let state = app.world().resource::<InteractionState>();
        match &state.mode {
            InteractionMode::WiringPending {
                source_node: n,
                source_pin: p,
                ..
            } => {
                assert_eq!(*n, source_node);
                assert_eq!(p, "out");
            }
            _ => panic!(
                "Should be in WiringPending mode after click-release, got {:?}",
                state.mode
            ),
        }
    }

    // 3. Move to Target Port (500, 300)
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(Vec2::new(500.0, 300.0)));
    }
    app.update(); // Update interactions (hover detection)

    // Simulate Hover on Input Port
    *app.world_mut().get_mut::<Interaction>(port_in).unwrap() = Interaction::Hovered;
    // (Previous port Interaction:None)
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::None;

    app.update();

    // 4. Click Input Port (Press & Release)
    // No need to set Interaction::Pressed on port because WiringPending uses global click + hover
    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Pressed,
    );
    app.update();

    send_click(
        &mut app,
        MouseButton::Left,
        bevy::input::ButtonState::Released,
    );
    app.update();

    // 5. Verify Connection
    {
        let graph = app.world().resource::<tonarack::audio::graph::AudioGraph>();
        assert!(
            !graph.wires.is_empty(),
            "Wire should be created between source and target after click-click"
        );
        let wire = &graph.wires[0];
        assert_eq!(wire.source_node, source_node);
        assert_eq!(wire.target_node, target_node);
    }
}
