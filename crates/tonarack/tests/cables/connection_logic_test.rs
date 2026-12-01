#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioGraph, NodeId},
        core::state::TonaRackState,
        ui::ui_actions::{remove_connection, spawn_connection},
    };

    #[test]
    fn test_single_connection_policy() {
        use bevy::ecs::system::SystemState;

        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<AudioGraph>();
        app.init_resource::<TonaRackState>();

        let target_node = NodeId(uuid::Uuid::new_v4());
        let source_a = NodeId(uuid::Uuid::new_v4());
        let source_b = NodeId(uuid::Uuid::new_v4());

        let target_pin = "Input".to_string();
        let source_pin = "Output".to_string();

        let mut system_state: SystemState<(ResMut<AudioGraph>, ResMut<TonaRackState>)> =
            SystemState::new(app.world_mut());

        // 1. Connect Source A -> Target
        {
            let (mut graph, mut state) = system_state.get_mut(app.world_mut()).unwrap();
            let wire = spawn_connection(
                &mut graph,
                &mut state,
                source_a,
                source_pin.clone(),
                target_node,
                target_pin.clone(),
            );
            core::hint::black_box(wire);
        }

        {
            let graph = app.world().resource::<AudioGraph>();
            assert_eq!(graph.wires.len(), 1, "Should have 1 wire");
            let wire = &graph.wires[0];
            assert_eq!(wire.source_node, source_a);
            assert_eq!(wire.target_node, target_node);
        }

        // 2. Connect Source B -> Target (Should replace A)
        {
            let (mut graph, mut state) = system_state.get_mut(app.world_mut()).unwrap();
            let wire = spawn_connection(
                &mut graph,
                &mut state,
                source_b,
                source_pin.clone(),
                target_node,
                target_pin.clone(),
            );
            // Replaced wire A was returned
            assert!(wire.is_some());
        }

        {
            let graph = app.world().resource::<AudioGraph>();
            assert_eq!(
                graph.wires.len(),
                1,
                "Should still have 1 wire (replacement)"
            );
            let wire = &graph.wires[0];
            assert_eq!(wire.source_node, source_b, "Source should be B");
            assert_eq!(wire.target_node, target_node);
        }

        // 3. Connect B -> Target again (Should be no-op/update)
        {
            let (mut graph, mut state) = system_state.get_mut(app.world_mut()).unwrap();
            let wire = spawn_connection(
                &mut graph,
                &mut state,
                source_b,
                source_pin,
                target_node,
                target_pin,
            );
            core::hint::black_box(wire);
        }

        {
            let graph = app.world().resource::<AudioGraph>();
            assert_eq!(graph.wires.len(), 1, "Should ignore duplicate");
        }
    }

    #[test]
    fn test_spawn_and_remove_connection() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.init_resource::<AudioGraph>();
        app.init_resource::<TonaRackState>();

        let node_a = NodeId(uuid::Uuid::new_v4());
        let node_b = NodeId(uuid::Uuid::new_v4());

        app.world_mut()
            .resource_scope(|world, mut graph: Mut<AudioGraph>| {
                let mut state = world.resource_mut::<TonaRackState>();

                assert_eq!(graph.wires.len(), 0, "Graph should start empty");

                let wire = spawn_connection(
                    &mut graph,
                    &mut state,
                    node_a,
                    "out".to_string(),
                    node_b,
                    "in".to_string(),
                );
                core::hint::black_box(wire);

                assert_eq!(graph.wires.len(), 1, "Should have 1 wire after connection");

                remove_connection(&mut graph, &mut state, &node_a, "out", &node_b, "in");

                assert_eq!(graph.wires.len(), 0, "Graph should be empty after removal");
            });
    }
}
