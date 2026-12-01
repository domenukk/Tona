#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::{AudioGraph, NodeId},
        core::state::TonaRackState,
        ui::ui_actions::spawn_connection,
    };

    #[test]
    fn test_single_connection_policy() {
        use bevy::ecs::system::SystemState;

        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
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
            spawn_connection(
                &mut graph,
                &mut state,
                source_a,
                source_pin.clone(),
                target_node,
                target_pin.clone(),
            );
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
            spawn_connection(
                &mut graph,
                &mut state,
                source_b,
                source_pin.clone(),
                target_node,
                target_pin.clone(),
            );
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
            spawn_connection(
                &mut graph,
                &mut state,
                source_b,
                source_pin,
                target_node,
                target_pin,
            );
        }

        {
            let graph = app.world().resource::<AudioGraph>();
            assert_eq!(graph.wires.len(), 1, "Should ignore duplicate");
        }
    }

    #[test]
    fn test_single_connection_policy_via_undo_command_replaces_and_restores_wire() {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
        app.init_resource::<TonaRackState>();
        app.init_resource::<tonarack::ui::undo::UndoStack>();

        let target_node = NodeId(uuid::Uuid::new_v4());
        let source_a = NodeId(uuid::Uuid::new_v4());
        let source_b = NodeId(uuid::Uuid::new_v4());

        // 1. Connect Source A -> Target via UndoStack
        app.world_mut()
            .resource_scope(|world, mut stack: Mut<tonarack::ui::undo::UndoStack>| {
                let cmd = tonarack::ui::undo::AddConnectionCommand::new(
                    source_a,
                    "out".to_string(),
                    target_node,
                    "in".to_string(),
                );
                stack.push(cmd, world);
            });

        assert_eq!(app.world().resource::<AudioGraph>().wires.len(), 1);
        assert_eq!(app.world().resource::<TonaRackState>().wires.len(), 1);

        // 2. Connect Source B -> Target via UndoStack (must replace Source A in both AudioGraph and TonaRackState)
        app.world_mut()
            .resource_scope(|world, mut stack: Mut<tonarack::ui::undo::UndoStack>| {
                let cmd = tonarack::ui::undo::AddConnectionCommand::new(
                    source_b,
                    "out".to_string(),
                    target_node,
                    "in".to_string(),
                );
                stack.push(cmd, world);
            });

        {
            let graph = app.world().resource::<AudioGraph>();
            assert_eq!(graph.wires.len(), 1, "AudioGraph must have 1 wire");
            assert_eq!(graph.wires[0].source_node, source_b);

            let state = app.world().resource::<TonaRackState>();
            assert_eq!(
                state.wires.len(),
                1,
                "TonaRackState must also replace the old wire on the same input port"
            );
            assert_eq!(state.wires[0].source_node, source_b.0);
        }

        // 3. Undo the replacement -> must restore Source A -> Target
        app.world_mut()
            .resource_scope(|world, mut stack: Mut<tonarack::ui::undo::UndoStack>| {
                stack.undo(world);
            });

        {
            let graph = app.world().resource::<AudioGraph>();
            assert_eq!(
                graph.wires.len(),
                1,
                "Undoing a wire replacement must restore the displaced wire"
            );
            assert_eq!(graph.wires[0].source_node, source_a);

            let state = app.world().resource::<TonaRackState>();
            assert_eq!(state.wires.len(), 1);
            assert_eq!(state.wires[0].source_node, source_a.0);
        }
    }
}
