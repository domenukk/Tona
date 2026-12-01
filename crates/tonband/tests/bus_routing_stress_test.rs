#![cfg(feature = "all_modules")]

use tonband::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{ExecutionUnit, NodeId},
    modules::{track_bus::TrackBusNode, voice_combiner::VoiceCombinerNode},
};

struct EmptyCommandReceiver;
impl tonband::engine::CommandReceiver for EmptyCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_bus_routing_dynamic_spawning() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let mut nodes = Vec::new();

    // Spawn 100 buses
    for _ in 0..100 {
        let id = NodeId::new();
        state.handle_command(AudioCommand::SpawnNode(
            id,
            Box::new(TrackBusNode::default()),
        ));
        nodes.push(id);
    }

    let mut graph_wires = Vec::new();
    let mut wires = Vec::new();
    for i in 0..99 {
        graph_wires.push(tonband::graph::Wire {
            output_node: nodes[i],
            output_port: 0,
            input_node: nodes[i + 1],
            input_port: 0,
        });
        wires.push(tonband::commands::RenderWire {
            source: nodes[i],
            source_port: 0,
            target: nodes[i + 1],
            target_port: 0,
            feedback: false,
        });
    }

    let mut scheduler = tonband::scheduler::GraphScheduler::new();
    scheduler.analyze_graph(&nodes, &graph_wires);

    state.handle_command(AudioCommand::UpdateTopology {
        wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: Vec::new(),
        modulations: Vec::new(),
    });

    let mut out_buffer = vec![0.0; 256];

    // Process 10 times to ensure buffer pool handles 100 deep chain without leak
    for _ in 0..10 {
        state.process(&mut out_buffer, None, &EmptyCommandReceiver);
    }

    // Verify output is finite after 100-bus chain processing
    for &sample in &out_buffer {
        assert!(
            sample.is_finite(),
            "100-bus chain produced non-finite output"
        );
    }

    // Now despawn half of them and rewire
    for &node_id in &nodes[50..100] {
        state.handle_command(AudioCommand::DespawnNode(node_id));
    }

    scheduler.analyze_graph(&nodes[0..50], &[]);
    state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(), // No wires
        execution_order: scheduler.execution_order.clone(),
        definitions: Vec::new(),
        modulations: Vec::new(),
    });

    for _ in 0..10 {
        state.process(&mut out_buffer, None, &EmptyCommandReceiver);
    }

    // Verify output remains finite after despawning and rewiring
    for &sample in &out_buffer {
        assert!(
            sample.is_finite(),
            "Post-despawn processing produced non-finite output"
        );
    }
}

#[test]
fn test_voice_combiner_routing() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        id,
        Box::new(VoiceCombinerNode::default()),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(),
        execution_order: vec![vec![ExecutionUnit::Node(id)]],
        definitions: Vec::new(),
        modulations: Vec::new(),
    });

    let mut out_buffer = vec![0.0; 256];
    state.process(&mut out_buffer, None, &EmptyCommandReceiver);

    // Verify voice combiner produced finite output
    for &sample in &out_buffer {
        assert!(
            sample.is_finite(),
            "VoiceCombiner produced non-finite output"
        );
    }
}
