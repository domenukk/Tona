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
fn test_reconnect_cable() {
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
    app.add_plugins(bevy::asset::AssetPlugin::default());

    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>(); // Init manually
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::Touches>(); // Needed by interactions
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::gestures::PinchGesture>(); // Fix failure

    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_resource::<bevy::ui::UiScale>();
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

    // Mock Layout System
    app.add_systems(Update, |_q: Query<&mut Transform, With<Node>>| {});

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
    app.update();

    let world_entity: Entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .unwrap();

    let mut inputs = HashMap::new();
    inputs.insert("in".to_string(), Vec2::new(0.0, 0.0));
    let mut outputs = HashMap::new();
    outputs.insert("out".to_string(), Vec2::new(0.0, 0.0));

    // N1 at (100, -100) World
    let n1 = app
        .world_mut()
        .spawn((
            source_node,
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(100.0, -100.0, 0.0)),
            Visibility::Visible,
            InheritedVisibility::default(),
            ViewVisibility::default(),
            ComputedNode::default(),
            NodePortLocations {
                inputs: HashMap::new(),
                outputs: outputs.clone(),
            },
        ))
        .id();

    // N2 at (300, -100) World (Matches Cursor Y=100 in Screen with Y-Flip)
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
            ViewVisibility::default(),
            ComputedNode::default(),
        ))
        .id();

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

    app.world_mut().entity_mut(n1).add_child(p_out);
    app.world_mut().entity_mut(n2).add_child(p_in);

    // Stabilize
    for _ in 0..5 {
        app.update();
    }

    // 3. First Click: Disconnect
    println!("Step 1: Clicking Input Port to Disconnect...");
    {
        let mut interaction_res = app.world_mut().resource_mut::<InteractionState>();
        interaction_res.cursor_world_pos = Vec2::new(300.0, 100.0);
        interaction_res.cursor_pos = Vec2::new(300.0, 100.0);
    }

    *app.world_mut().get_mut::<Interaction>(p_in).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    app.update();

    // Verify Disconnected
    assert_eq!(
        app.world().resource::<AudioGraph>().wires.len(),
        0,
        "Wire should be removed"
    );

    // Verify Dragging Mode
    let mode = app.world().resource::<InteractionState>().mode.clone();
    assert!(
        matches!(mode, InteractionMode::DraggingWire { .. }),
        "Should be dragging wire"
    );

    // Force transition to WiringPending to test the "fail to reconnect" scenario
    // We assume the user managed to get into this state (e.g. by moving fast or some other glitch)
    app.world_mut().resource_mut::<InteractionState>().mode = InteractionMode::WiringPending {
        source_node,
        source_pin: "out".into(),
        source_entity: p_out,
    };
    app.world_mut()
        .resource_mut::<InteractionState>()
        .hovered_port = None;

    println!("Forced WiringPending mode...");

    // Step 4: Click again to Connect
    println!("Step 4: Click again to Connect...");

    // Update to process hover
    app.update();
    let hovered = app
        .world()
        .resource::<InteractionState>()
        .hovered_port
        .clone();
    println!("Hovered Port in WiringPending: {hovered:?}");
    assert!(hovered.is_some(), "Hovered port should be detected");

    let mut input = ButtonInput::<MouseButton>::default();
    input.press(MouseButton::Left);
    *app.world_mut().resource_mut::<ButtonInput<MouseButton>>() = input;

    app.update();

    // Verify Connected
    let wires_len = app.world().resource::<AudioGraph>().wires.len();
    println!("Wires len: {wires_len}");

    assert_eq!(wires_len, 1, "Wire should be reconnected via WiringPending");
    assert_eq!(
        app.world().resource::<InteractionState>().mode,
        InteractionMode::Idle,
        "Should return to Idle"
    );
}
