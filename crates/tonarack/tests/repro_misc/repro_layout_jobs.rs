#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{DataType, NodeId},
        ui::{
            layout_jobs::update_node_port_locations,
            widgets::{
                node::{NodeBody, NodeInputContainer, NodeOutputContainer, NodePortLocations},
                ports::Port,
            },
        },
    };

    #[test]
    fn test_node_port_locations_population() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(tonarack::core::state::TonaRackState::default());

        // Verify resource exists
        assert!(
            app.world()
                .contains_resource::<tonarack::core::state::TonaRackState>()
        );

        // Register System
        app.insert_resource(tonarack::core::state::TonaRackState::default());
        app.add_systems(Update, update_node_port_locations);

        // Spawn Node Hierarchy
        let node_id = NodeId(uuid::Uuid::new_v4());

        // Wrapper for Port (since layout expects Wrappers now)
        // Wrappers have Node but NO Port component (Port is child)

        // Root
        let root = app
            .world_mut()
            .spawn((
                Node::default(),
                NodePortLocations::default(),
                node_id,
                ComputedNode {
                    size: Vec2::new(150.0, 100.0),
                    ..default()
                },
                Children::default(), // Will be populated
            ))
            .id();

        // Body
        let body = app.world_mut().spawn((Node::default(), NodeBody)).id();

        app.world_mut().entity_mut(root).add_child(body);

        // Input Container
        let input_container = app
            .world_mut()
            .spawn((Node::default(), NodeInputContainer))
            .id();
        app.world_mut().entity_mut(body).add_child(input_container);

        // Input Port Wrapper + Port
        let in_wrapper = app
            .world_mut()
            .spawn((
                Node::default(),
                Port {
                    node_id,
                    pin_id: "in".to_string(),
                    data_type: DataType::Audio,
                    is_input: true,
                },
            ))
            .id();

        let in_hitbox = app.world_mut().spawn((Node::default(),)).id();

        app.world_mut()
            .entity_mut(input_container)
            .add_child(in_wrapper);
        app.world_mut().entity_mut(in_wrapper).add_child(in_hitbox);

        // Output Container
        let output_container = app
            .world_mut()
            .spawn((Node::default(), NodeOutputContainer))
            .id();
        app.world_mut().entity_mut(body).add_child(output_container);

        // Output Port Wrapper + Port
        let out_wrapper = app
            .world_mut()
            .spawn((
                Node::default(),
                Port {
                    node_id,
                    pin_id: "out".to_string(),
                    data_type: DataType::Audio,
                    is_input: false,
                },
            ))
            .id();

        let out_hitbox = app.world_mut().spawn((Node::default(),)).id();

        app.world_mut()
            .entity_mut(output_container)
            .add_child(out_wrapper);
        app.world_mut()
            .entity_mut(out_wrapper)
            .add_child(out_hitbox);

        // Check Initial State (Empty)
        {
            let locs = app.world().get::<NodePortLocations>(root).unwrap();
            assert_eq!(locs.inputs.len(), 0);
            assert_eq!(locs.outputs.len(), 0);
        }

        // Run System
        app.update();

        // Check Result
        let locs = app.world().get::<NodePortLocations>(root).unwrap();

        println!("Locations: {locs:?}");

        assert!(locs.inputs.contains_key("in"), "Should populate inputs");
        assert!(locs.outputs.contains_key("out"), "Should populate outputs");

        let in_pos = locs.inputs.get("in").unwrap();
        assert_eq!(in_pos.y, 50.0, "Input Y mismatch");
        assert_eq!(in_pos.x, 75.0, "Input X mismatch");
    }
}
