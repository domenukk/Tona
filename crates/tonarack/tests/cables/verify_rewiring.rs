use std::collections::HashMap;

use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId, Wire},
    core::state::TonaRackState,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        interaction::{GraphInteractionPlugin, InteractionMode, InteractionState},
        widgets::{cables_3d::Cables3dPlugin, node::NodePortLocations, ports::Port},
    },
};
use vut::Interaction;

#[test]
fn test_rewiring_interaction() {
    let mut app = App::new();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::log::LogPlugin {
        level: bevy::log::Level::WARN,
        filter: "wgpu=error,tona=debug".to_string(),
        ..default()
    });
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());
    app.add_plugins(bevy::render::camera::CameraPlugin);
    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>();
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::Touches>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::gestures::PinchGesture>();
    app.add_plugins(bevy::asset::AssetPlugin::default());

    // Register Assets
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    // app.init_asset::<bevy::prelude::Shader>(); // Duplicate?
    app.init_resource::<bevy::ui::UiScale>();
    // app.init_resource::<bevy::ui::UiScale>(); // Duplicate
    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.init_resource::<tonarack::ui::view_map::NodeViewMap>();
    app.world_mut().spawn(Window::default());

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

    // Mock Layout System (Simplified)
    app.add_systems(Update, |_q: Query<&mut Transform, With<Node>>| {
        // Just keep them at 0 or whatever, we manually place them via GlobalTransform for the test mostly
    });

    // 1. Setup Graph with 1 Connection
    let source_node = NodeId::default();
    let target_node = NodeId::default();

    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.wires.push(Wire {
            source_node,
            source_pin: "out".into(),
            target_node,
            target_pin: "in".into(),
        });
    }

    // 2. Spawn Entities
    // We need GraphEditorWorld
    app.update(); // Startup

    let world_entity: Entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .unwrap();

    // Spawn Nodes
    let mut inputs = HashMap::new();
    inputs.insert("in".to_string(), Vec2::new(0.0, 0.0));
    let mut outputs = HashMap::new();
    outputs.insert("out".to_string(), Vec2::new(0.0, 0.0));

    let n1 = app
        .world_mut()
        .spawn((
            source_node,
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(100.0, -100.0, 0.0)),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(),
            ComputedNode::default(), // Needed for query
            NodePortLocations {
                inputs: HashMap::new(),
                outputs: outputs.clone(),
            },
        ))
        .id();

    let n2 = app
        .world_mut()
        .spawn((
            target_node,
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(300.0, -100.0, 0.0)),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(),
            ComputedNode::default(),
            NodePortLocations {
                inputs: inputs.clone(),
                outputs: HashMap::new(),
            },
        ))
        .id();

    app.world_mut().entity_mut(world_entity).add_child(n1);
    app.world_mut().entity_mut(world_entity).add_child(n2);

    // Spawn Port Entities (REQUIRED for interaction query)
    let p_out = app
        .world_mut()
        .spawn((
            Port {
                node_id: source_node,
                pin_id: "out".into(),
                is_input: false,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::None,
            GlobalTransform::from_translation(Vec3::new(100.0, -100.0, 0.0)),
            Node::default(),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(), // Interaction query requires ViewVisibility
            ComputedNode::default(), // Interaction query requires ComputedNode? Maybe not, but safer
        ))
        .id();

    // Target Port (Input)
    let p_in = app
        .world_mut()
        .spawn((
            Port {
                node_id: target_node,
                pin_id: "in".into(),
                is_input: true,
                data_type: tonarack::audio::graph::DataType::Audio,
            },
            Interaction::None,
            GlobalTransform::from_translation(Vec3::new(300.0, -100.0, 0.0)),
            Node::default(),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(),
            ComputedNode::default(),
        ))
        .id();

    // Link ports to nodes
    app.world_mut().entity_mut(n1).add_child(p_out);
    app.world_mut().entity_mut(n2).add_child(p_in);

    // Run updates to stabilize and spawn cable
    for _ in 0..5 {
        app.update();
    }

    // Verify Cable Exists
    assert_eq!(
        app.world().resource::<AudioGraph>().wires.len(),
        1,
        "Should have 1 wire initially"
    );

    {
        let mut interaction_res = app.world_mut().resource_mut::<InteractionState>();
        interaction_res.cursor_world_pos = Vec2::new(300.0, 100.0);
        interaction_res.cursor_pos = Vec2::new(300.0, 100.0);
    }

    // Debug Port Position
    let p_gt = *app.world().get::<GlobalTransform>(p_in).unwrap();
    println!("Port P_IN GlobalTransform: {:?}", p_gt.translation());

    // Manually trigger Pressed on the port
    *app.world_mut().get_mut::<Interaction>(p_in).unwrap() = Interaction::Pressed;

    // Simulate Mouse Button Press
    let mut input = ButtonInput::<MouseButton>::default();
    input.press(MouseButton::Left);
    *app.world_mut().resource_mut::<ButtonInput<MouseButton>>() = input;

    // We also need to ensure `hovered_port` logic doesn't interfere, but `check_port_interactions` handles the click first.

    println!("Simulating Click on Input Port...");
    app.update();

    // 4. Verify Result
    // Wire should be removed from AudioGraph
    let wires = &app.world().resource::<AudioGraph>().wires;
    assert_eq!(
        wires.len(),
        0,
        "Wire should be removed after clicking connected input port"
    );

    // InteractionMode should be DraggingWire
    let mode = &app.world().resource::<InteractionState>().mode;
    match mode {
        InteractionMode::DraggingWire {
            source_node: s,
            source_pin: p,
            ..
        } => {
            assert_eq!(
                *s, source_node,
                "Should be dragging from ORIGINAL Source Node"
            );
            assert_eq!(p, "out", "Should be dragging from ORIGINAL Source Pin");
        }
        _ => panic!("Expected InteractionMode::DraggingWire, got {mode:?}"),
    }

    println!("Test Passed: Wire disconnected and switched to drag mode!");
}
