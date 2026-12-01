#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioGraph, NodeId, Wire, WireConnected},
        core::state::TonaRackState,
        ui::{
            editor::GraphEditorWorld,
            view_map::NodeViewMap,
            widgets::cables_3d::{Cable3d, on_wire_connected, update_cable_physics_screen_space},
        },
    };
    use uuid::Uuid;

    #[test]
    fn test_cable_stability_under_zoom() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(AssetPlugin::default());
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<ColorMaterial>>();
        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
        app.init_resource::<NodeViewMap>();
        app.init_resource::<UiScale>(); // Default 1.0
        app.init_resource::<Time>(); // For physics dt
        app.init_resource::<TonaRackState>();
        app.init_resource::<tonarack::ui::widgets::cables_3d::PortVisualMap>();

        // Explicitly register types
        app.register_type::<Cable3d>();

        // Add Systems
        app.add_systems(
            Update,
            (on_wire_connected, update_cable_physics_screen_space).chain(),
        );

        // Setup World
        app.world_mut().spawn((
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        // Setup Camera for on_wire_connected
        app.world_mut().spawn((
            Camera2d,
            Camera::default(),
            Transform::default(),
            GlobalTransform::default(),
            tonarack::ui::editor::CableCamera,
        ));

        // Setup Node
        let node_id = NodeId(Uuid::new_v4());
        let node_entity = app
            .world_mut()
            .spawn((
                Node {
                    left: Val::Px(100.0),
                    top: Val::Px(100.0), // UI Y-Down
                    ..default()
                },
                node_id,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();

        // Spawn Output Port
        let port_out = app
            .world_mut()
            .spawn((
                Node {
                    width: Val::Px(10.0),
                    height: Val::Px(10.0),
                    ..default()
                },
                tonarack::ui::widgets::ports::Port {
                    node_id,
                    pin_id: "out".to_string(),
                    is_input: false,
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                ComputedNode::default(),
            ))
            .id();

        let circle_out = app
            .world_mut()
            .spawn((
                Node {
                    width: Val::Px(5.0),
                    height: Val::Px(5.0),
                    ..default()
                },
                tonarack::ui::widgets::ports::PortCircle,
                Transform::default(),
                GlobalTransform::default(),
                ComputedNode::default(),
            ))
            .id();
        app.world_mut().entity_mut(port_out).add_child(circle_out);
        app.world_mut().entity_mut(node_entity).add_child(port_out);

        app.world_mut()
            .resource_mut::<NodeViewMap>()
            .node_entities
            .insert(node_id, node_entity);

        // Setup Target Node
        let target_id = NodeId(Uuid::new_v4()); // Dummy target
        let node2_entity = app
            .world_mut()
            .spawn((
                Node {
                    left: Val::Px(300.0),
                    top: Val::Px(100.0),
                    ..default()
                },
                target_id,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();

        // Spawn Input Port
        let port_in = app
            .world_mut()
            .spawn((
                Node {
                    width: Val::Px(10.0),
                    height: Val::Px(10.0),
                    ..default()
                },
                tonarack::ui::widgets::ports::Port {
                    node_id: target_id,
                    pin_id: "in".to_string(),
                    is_input: true,
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                ComputedNode::default(),
            ))
            .id();

        let circle_in = app
            .world_mut()
            .spawn((
                Node {
                    width: Val::Px(5.0),
                    height: Val::Px(5.0),
                    ..default()
                },
                tonarack::ui::widgets::ports::PortCircle,
                Transform::default(),
                GlobalTransform::default(),
                ComputedNode::default(),
            ))
            .id();
        app.world_mut().entity_mut(port_in).add_child(circle_in);
        app.world_mut().entity_mut(node2_entity).add_child(port_in);

        app.world_mut()
            .resource_mut::<NodeViewMap>()
            .node_entities
            .insert(target_id, node2_entity);

        let wire = Wire {
            source_node: node_id,
            source_pin: "out".to_string(),
            target_node: target_id,
            target_pin: "in".to_string(),
        };
        app.world_mut()
            .resource_mut::<AudioGraph>()
            .wires
            .push(wire.clone());
        app.world_mut().write_message(WireConnected(wire));

        // Mock PortVisualMap
        app.world_mut()
            .resource_mut::<tonarack::ui::widgets::cables_3d::PortVisualMap>()
            .map
            .insert(
                (node_id, "out".to_string()),
                (Vec3::new(105.0, 105.0, 0.0), false),
            );
        app.world_mut()
            .resource_mut::<tonarack::ui::widgets::cables_3d::PortVisualMap>()
            .map
            .insert(
                (target_id, "in".to_string()),
                (Vec3::new(305.0, 105.0, 0.0), true),
            );

        // Run 1: Scale 1.0
        // Update multiple times to settle physics
        for _ in 0..5 {
            app.update();
        }

        let cable_pos_1 = {
            let mut q = app.world_mut().query::<&Cable3d>();
            let cable = q.single(app.world()).unwrap();
            cable.segments[0]
        };

        // Change Scale to 2.0
        // In the real app, sync_graph_scale keeps this consistent. We mimic it here.
        app.world_mut().resource_mut::<UiScale>().0 = 2.0;
        {
            let mut q = app
                .world_mut()
                .query_filtered::<&mut GlobalTransform, With<GraphEditorWorld>>();
            let mut world_gt = q.single_mut(app.world_mut()).unwrap();
            *world_gt = GlobalTransform::from(Transform::from_scale(Vec3::splat(2.0)));
        }

        // Run 2: Scale 2.0
        for _ in 0..5 {
            app.update();
        }

        let cable_pos_2 = {
            let mut q = app.world_mut().query::<&Cable3d>();
            let cable = q.single(app.world()).unwrap();
            cable.segments[0]
        };

        println!("Pos 1.0: {cable_pos_1:?}");
        println!("Pos 2.0: {cable_pos_2:?}");

        println!("Expected (Invariant): {cable_pos_1:?}");
        println!("Actual: {cable_pos_2:?}");

        let diff = (cable_pos_1 - cable_pos_2).length();
        assert!(
            diff < 1.0,
            "Cable segments changed under zoom! They should be invariant (Logical Space). Diff: {diff}"
        );
    }
}
