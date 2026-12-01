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

fn setup_app() -> (App, NodeId, NodeId, Entity, Entity) {
    let mut app = App::new();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());
    app.add_plugins(bevy::render::camera::CameraPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::text::TextPlugin);

    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();

    app.init_resource::<bevy::prelude::ButtonInput<MouseButton>>();
    app.init_resource::<bevy::prelude::ButtonInput<KeyCode>>();
    app.init_resource::<bevy::prelude::Touches>();

    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::input::gestures::PinchGesture>();

    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<Mesh>();

    // New Widget Resources

    app.init_resource::<bevy::prelude::ManualTextureViews>();
    app.init_asset::<bevy::prelude::Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Image>();
    app.init_resource::<bevy::ui::UiScale>();
    app.init_resource::<tonarack::ui::view_map::NodeViewMap>();

    app.world_mut().spawn(Window {
        resolution: bevy::window::WindowResolution::new(800, 600),
        ..default()
    });

    app.add_plugins(tonarack::ui::theme::ThemePlugin);
    app.add_plugins(tonarack::ui::materials::MaterialsPlugin);
    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin);

    app.add_plugins(GraphEditorPlugin);
    app.add_plugins(Cables3dPlugin);
    app.add_plugins(GraphInteractionPlugin);

    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();

    app.add_systems(Update, |_q: Query<&mut Transform, With<Node>>| {});

    let source_node = NodeId::default();
    let target_node = NodeId::default();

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

    // N1 at (0, 0) -> Screen (400, 300) (Center of 800x600)
    let n1 = app
        .world_mut()
        .spawn((
            source_node,
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, 0.0)),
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

    // N2 at (200, 0) -> Screen (600, 300)
    let n2 = app
        .world_mut()
        .spawn((
            target_node,
            Node::default(),
            GlobalTransform::from_translation(Vec3::new(200.0, 0.0, 0.0)),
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
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, 0.0)),
            Node::default(),
        ))
        .set_parent_in_place(n1)
        .id();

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
            GlobalTransform::from_translation(Vec3::new(200.0, 0.0, 0.0)),
            Node::default(),
        ))
        .set_parent_in_place(n2)
        .id();

    // CONNECT THEM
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

    (app, source_node, target_node, port_out, port_in)
}

#[test]
fn test_disconnect_and_reconnect_toggle() {
    let (mut app, source_node, target_node, port_out, _port_in) = setup_app();

    // 1. Hover Output Port
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(Vec2::new(400.0, 300.0)));
    }
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Hovered;
    app.update();

    // 2. Click (Press) Output -> Disconnects
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();

    // Verify Wire Removed
    {
        let graph = app.world().resource::<AudioGraph>();
        assert!(
            graph.wires.is_empty(),
            "Wire should be removed on click press"
        );
    }

    // 3. Release Mouse
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Hovered;
    app.update();

    {
        let state = app.world().resource::<InteractionState>();
        match &state.mode {
            InteractionMode::WiringPending {
                source_node: n,
                source_pin: p,
                ..
            } => {
                // We are dragging FROM the target (Input) back to source?
                // The wire end belongs to the TARGET (Input).
                assert_eq!(*n, target_node);
                assert_eq!(p, "in");
            }
            InteractionMode::DraggingWire { .. } => {
                panic!(
                    "Should be WiringPending after release, but got DraggingWire (Sticky drag not robust for click-toggle)"
                );
            }
            _ => panic!(
                "Should be WiringPending (Sticky) after disconnect click-release, got {:?}",
                state.mode
            ),
        }
    }

    // 5. Click Output Again (Reconnect)
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();

    // 6. Release (Finish Reconnect)
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    *app.world_mut().get_mut::<Interaction>(port_out).unwrap() = Interaction::Hovered;
    app.update();

    // 7. Verify Wire Restored
    {
        let graph = app.world().resource::<AudioGraph>();
        let has_wire = graph.wires.iter().any(|w| {
            w.source_node == source_node
                && w.source_pin == "out"
                && w.target_node == target_node
                && w.target_pin == "in"
        });
        assert!(has_wire, "Wire should be re-established after second click");
    }
}

#[test]
fn test_disconnect_input_and_reconnect() {
    let (mut app, node1, node2, _e1, _e2) = setup_app();

    // 1. Create initial connection (Out -> In)
    {
        use bevy::ecs::system::SystemState;
        let mut system_state: SystemState<(ResMut<AudioGraph>, ResMut<TonaRackState>)> =
            SystemState::new(app.world_mut());
        let (mut graph, mut state) = system_state.get_mut(app.world_mut()).unwrap();

        tonarack::ui::ui_actions::spawn_connection(
            &mut graph,
            &mut state,
            node1,
            "out".to_string(),
            node2,
            "in".to_string(),
        );
    }
    app.update();

    // Find Ports
    let mut port_in = Entity::PLACEHOLDER;
    for (e, _i, p, _gt) in app
        .world_mut()
        .query::<(Entity, &Interaction, &Port, &GlobalTransform)>()
        .iter(app.world())
    {
        if p.node_id == node2 && p.pin_id == "in" {
            port_in = e;
        }
    }

    // 2. Click Input Port (Start Dragging from Output)
    if let Some(mut window) = app
        .world_mut()
        .query::<&mut Window>()
        .iter_mut(app.world_mut())
        .next()
    {
        window.set_cursor_position(Some(Vec2::new(600.0, 300.0)));
    }
    *app.world_mut().get_mut::<Interaction>(port_in).unwrap() = Interaction::Hovered;
    app.update();

    *app.world_mut().get_mut::<Interaction>(port_in).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();

    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    *app.world_mut().get_mut::<Interaction>(port_in).unwrap() = Interaction::Hovered;
    app.update();

    // Verify Wire Removed
    {
        let graph = app.world().resource::<AudioGraph>();
        assert!(
            graph.wires.is_empty(),
            "Wire should be removed on input click"
        );
    }

    // Verify Dragging Mode (Should be Dragging from Output)
    {
        let interaction = app.world().resource::<InteractionState>();
        match &interaction.mode {
            InteractionMode::WiringPending {
                source_node,
                source_pin,
                ..
            }
            | InteractionMode::DraggingWire {
                source_node,
                source_pin,
                ..
            } => {
                assert_eq!(
                    *source_node, node1,
                    "Should be dragging from Node 1 (Output Node)"
                );
                assert_eq!(*source_pin, "out", "Should be dragging from 'out' pin");
            }
            _ => panic!(
                "Should be in DraggingWire or WiringPending mode, got {:?}",
                interaction.mode
            ),
        }
    }

    // 3. Click Input Port AGAIN (Reconnect)
    *app.world_mut().get_mut::<Interaction>(port_in).unwrap() = Interaction::Pressed;
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();

    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    *app.world_mut().get_mut::<Interaction>(port_in).unwrap() = Interaction::Hovered;
    app.update();

    // Verify Wire Re-established
    {
        let graph = app.world().resource::<AudioGraph>();
        assert_eq!(
            graph.wires.len(),
            1,
            "Wire should be re-established after second click on input"
        );
        let wire = &graph.wires[0];
        assert_eq!(wire.source_node, node1);
        assert_eq!(wire.target_node, node2);
    }
}

// test_proximity_click_without_interaction removed as it tests unsupported behavior (manual hit testing without Interaction::Pressed)
