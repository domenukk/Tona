use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId},
    core::state::TonaRackState,
    ui::ui_actions::{remove_connection, spawn_connection},
};

// Mock App for Logic Verification
// We don't need UI or Rendering, just the Res<AudioGraph> / Res<TonaRackState> logic.

#[test]
fn test_spawn_and_remove_connection() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // 1. Setup Resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();

    // 2. Setup Mock Nodes in State (Usually UI does this, but for logic we simulate it)
    let node_a = NodeId(uuid::Uuid::new_v4());
    let node_b = NodeId(uuid::Uuid::new_v4());

    // 3. Test Connection
    // Use resource_scope to allow mutable access to both AudioGraph and TonaRackState
    app.world_mut()
        .resource_scope(|world, mut graph: Mut<AudioGraph>| {
            let mut state = world.resource_mut::<TonaRackState>();

            println!("Initial Graph Wires: {}", graph.wires.len());
            assert_eq!(graph.wires.len(), 0, "Graph should start empty");

            spawn_connection(
                &mut graph,
                &mut state,
                node_a,
                "out".to_string(),
                node_b,
                "in".to_string(),
            );

            println!("After Connection - Graph Wires: {}", graph.wires.len());
            let wire_count = graph.wires.len();
            assert_eq!(wire_count, 1, "Should have 1 wire after connection");

            let wire = &graph.wires[0];
            assert_eq!(wire.source_node, node_a);
            assert_eq!(wire.target_node, node_b);

            // 4. Test Removal
            remove_connection(&mut graph, &mut state, &node_a, "out", &node_b, "in");

            println!("After Removal - Graph Wires: {}", graph.wires.len());
            assert_eq!(graph.wires.len(), 0, "Graph should be empty after removal");
        });
}
