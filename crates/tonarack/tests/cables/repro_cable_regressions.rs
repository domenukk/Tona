use std::collections::HashMap;

use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId},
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
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::window::WindowPlugin {
        primary_window: None,
        exit_condition: bevy::window::ExitCondition::DontExit,
        close_when_requested: false,
        ..default()
    });
    app.add_plugins(bevy::render::camera::CameraPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());

    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();
    app.add_message::<bevy::input::gestures::PinchGesture>(); // Fix missing message

    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>();
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::Touches>();

    // Widget States

    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_asset::<Font>();
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<tonarack::ui::view_map::NodeViewMap>();
    // Explicitly set 800x600 resolution (u32)
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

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

    // Spawn Source Node (N1) at (200, -300)
    let n1 = app
        .world_mut()
        .spawn((
            source_node,
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(200.0, -300.0, 0.0)),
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

    // Spawn Target Node (N2) at (600, -300)
    let n2 = app
        .world_mut()
        .spawn((
            target_node,
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(600.0, -300.0, 0.0)),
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
    // Source Out Port at (200, -300)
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
            GlobalTransform::from_translation(Vec3::new(200.0, -300.0, 0.0)),
            Node::default(),
        ))
        .set_parent_in_place(n1)
        .id();

    // Target In Port at (600, -300)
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
            GlobalTransform::from_translation(Vec3::new(600.0, -300.0, 0.0)),
            Node::default(),
        ))
        .set_parent_in_place(n2)
        .id();

    app.update();

    (app, source_node, target_node, port_out, port_in)
}

#[test]
fn test_connect_new_cable() {
    let (mut app, source_node, target_node, port_out, port_in) = setup_app();

    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<bevy::window::PrimaryWindow>>()
        .single(app.world())
        .unwrap();
    // 1. Click Output Port to start drag
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Pressed;
    app.world_mut()
        .write_message(bevy::input::mouse::MouseButtonInput {
            button: MouseButton::Left,
            state: bevy::input::ButtonState::Pressed,
            window: window_entity,
        });
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        // World (200, -300) -> Screen (200, 300).
        window.set_cursor_position(Some(Vec2::new(200.0, 300.0)));
    }

    app.update();

    // Verify Dragging
    {
        let state = app.world().resource::<InteractionState>();
        match &state.mode {
            InteractionMode::DraggingWire {
                source_node: n,
                source_pin: p,
                ..
            } => {
                assert_eq!(*n, source_node);
                assert_eq!(p, "out");
            }
            _ => panic!("Should be dragging wire from output, got {:?}", state.mode),
        }
    }

    // 2. Drag to Input Port
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        // Target at (600, -300) World -> 600 Screen X.
        window.set_cursor_position(Some(Vec2::new(600.0, 300.0)));
    }

    // Simulate Hover on Input Port
    *app.world_mut().get_mut::<Interaction>(port_in).unwrap() = Interaction::Hovered;

    app.update();

    // 3. Release Mouse
    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<bevy::window::PrimaryWindow>>()
        .single(app.world())
        .unwrap();
    app.world_mut()
        .write_message(bevy::input::mouse::MouseButtonInput {
            button: MouseButton::Left,
            state: bevy::input::ButtonState::Released,
            window: window_entity,
        });
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::None; // Reset source

    app.update();

    // 4. Verify Connection
    let graph = app.world().resource::<AudioGraph>();
    let has_wire = graph.wires.iter().any(|w| {
        w.source_node == source_node
            && w.source_pin == "out"
            && w.target_node == target_node
            && w.target_pin == "in"
    });
    assert!(has_wire, "Wire should be created between source and target");
}

#[test]
fn test_disconnect_output_port() {
    let (mut app, source_node, target_node, port_out, _port_in) = setup_app();

    // Setup existing wire
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.wires.push(tonarack::audio::graph::Wire {
            source_node,
            source_pin: "out".into(),
            target_node,
            target_pin: "in".into(),
        });
    }

    app.update();

    // 1. Click Output Port ( Connected )
    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<bevy::window::PrimaryWindow>>()
        .single(app.world())
        .unwrap();
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Pressed;
    app.world_mut()
        .write_message(bevy::input::mouse::MouseButtonInput {
            button: MouseButton::Left,
            state: bevy::input::ButtonState::Pressed,
            window: window_entity,
        });

    // Cursor at Output Port
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(Vec2::new(300.0, 300.0)));
    }

    app.update();

    // 2. Expect DraggingWire (Rewiring). Clicking a connected output should
    // initiate rewiring, removing the wire from the graph immediately.

    // Check if graph wire still exists immediately (it should probably be removed if rewiring started).
    let graph = app.world().resource::<AudioGraph>();
    assert!(
        graph.wires.is_empty(),
        "Wire should be removed from graph when rewiring starts from Output"
    );

    // Also check state
    let state = app.world().resource::<InteractionState>();
    if let InteractionMode::DraggingWire {
        source_node: src, ..
    } = state.mode
    {
        // When rewiring from Output, the anchor in DraggingWire should be the Target (Input).

        assert_eq!(
            src, target_node,
            "If rewiring from Output, we should be anchored to the Input (Target)"
        );
    } else {
        panic!("Should be dragging wire");
    }
}
