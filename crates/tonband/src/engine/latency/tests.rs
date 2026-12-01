use alloc::{boxed::Box, vec};

use crate::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{AudioBufferPool, DataBatch, GraphNode, NodeId, ProcessContext, RenderExecutionUnit},
};

// ── Minimal test node with configurable latency ──

#[derive(Debug)]
struct LatencyNode {
    latency: u32,
}
impl LatencyNode {
    fn new(latency: u32) -> Self {
        Self { latency }
    }
}
impl GraphNode for LatencyNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition::default()
    }
    fn latency_samples(&self) -> u32 {
        self.latency
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext,
    ) -> DataBatch {
        inputs
    }
}

// ── propagate_latency_for_node ──

#[test]
fn test_propagate_latency_no_wires() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(128))));
    state.node_id_to_dense.insert(id, 0);
    state.dense_to_id.push(id);

    let mut node_latencies = hashbrown::HashMap::new();
    node_latencies.insert(id, 128);

    state.propagate_latency_for_node(0, &node_latencies);

    // With no incoming wires, path latency = max_input(0) + own(128) = 128
    assert_eq!(state.path_latency_scratch[0], Some(128));
}

#[test]
fn test_propagate_latency_with_source() {
    let mut state = AudioThreadState::new(2, 44100.0);

    let id0 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(256))));
    state.node_id_to_dense.insert(id0, 0);
    state.dense_to_id.push(id0);

    let id1 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(64))));
    state.node_id_to_dense.insert(id1, 1);
    state.dense_to_id.push(id1);

    let mut node_latencies = hashbrown::HashMap::new();
    node_latencies.insert(id0, 256);
    node_latencies.insert(id1, 64);

    // First propagate source node
    state.propagate_latency_for_node(0, &node_latencies);
    assert_eq!(state.path_latency_scratch[0], Some(256));

    // Wire: node0 → node1
    let wire = crate::commands::RenderWire {
        source: id0,
        source_port: 0,
        target: id1,
        target_port: 0,
        feedback: false,
    };
    state.incoming_wires_scratch.resize(2, None);
    state.incoming_wires_scratch[1] = Some(vec![wire]);

    // Add node definition for node1 so delay insertion works
    state.node_definitions.resize(2, None);
    state.node_definitions[1] = Some(crate::graph::NodeDefinition {
        inputs: vec![crate::graph::PortDefinition::new(
            "input",
            vec![crate::graph::DataType::Audio],
            crate::graph::PortType::Optional,
            "",
        )],
        ..Default::default()
    });

    state.propagate_latency_for_node(1, &node_latencies);

    // Path latency for node1 = max_input_latency(256) + own(64) = 320
    assert_eq!(state.path_latency_scratch[1], Some(320));
}

// ── calculate_feedback_latency ──

#[test]
fn test_calculate_feedback_latency_no_path() {
    let mut state = AudioThreadState::new(2, 44100.0);

    let id0 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(100))));
    state.node_id_to_dense.insert(id0, 0);
    state.dense_to_id.push(id0);

    let id1 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(50))));
    state.node_id_to_dense.insert(id1, 1);
    state.dense_to_id.push(id1);

    let node_latencies = hashbrown::HashMap::from_iter([(id0, 100), (id1, 50)]);

    // No wires → no path from 0 to 1
    let lat = state.calculate_feedback_latency(0, 1, &node_latencies);
    assert_eq!(lat, 0, "No forward path → zero latency");
}

#[test]
fn test_calculate_feedback_latency_direct_path() {
    let mut state = AudioThreadState::new(2, 44100.0);

    let id0 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(100))));
    state.node_id_to_dense.insert(id0, 0);
    state.dense_to_id.push(id0);

    let id1 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(50))));
    state.node_id_to_dense.insert(id1, 1);
    state.dense_to_id.push(id1);

    let node_latencies = hashbrown::HashMap::from_iter([(id0, 100), (id1, 50)]);

    // Wire: 0 → 1 (non-feedback)
    state.topology_wires.push(crate::commands::RenderWire {
        source: id0,
        source_port: 0,
        target: id1,
        target_port: 0,
        feedback: false,
    });

    let lat = state.calculate_feedback_latency(0, 1, &node_latencies);
    // Path: start=0 (lat 100) → reaches end=1, total = 100 + 50 = 150
    assert_eq!(lat, 150, "Direct path: sum of both node latencies");
}

// ── Full recalculate pipeline ──

#[test]
fn test_recalculate_latency_compensation_single_node() {
    let mut state = AudioThreadState::new(2, 44100.0);

    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(LatencyNode::new(512))));

    state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(0)]];
    state.recalculate_latency_compensation();

    assert_eq!(
        state.path_latency_scratch.first().copied().flatten(),
        Some(512),
        "Single node path latency = own latency"
    );
}

#[test]
fn test_calculate_feedback_latency_multi_hop_adjacency_list() {
    // Verifies the O(V+E) adjacency-list implementation produces correct
    // results for a 3-node chain: 0 → 1 → 2
    let mut state = AudioThreadState::new(2, 44100.0);

    let id0 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(100))));
    state.node_id_to_dense.insert(id0, 0);
    state.dense_to_id.push(id0);

    let id1 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(200))));
    state.node_id_to_dense.insert(id1, 1);
    state.dense_to_id.push(id1);

    let id2 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(50))));
    state.node_id_to_dense.insert(id2, 2);
    state.dense_to_id.push(id2);

    let node_latencies = hashbrown::HashMap::from_iter([(id0, 100), (id1, 200), (id2, 50)]);

    // Wire: 0 → 1, 1 → 2
    state.topology_wires.push(crate::commands::RenderWire {
        source: id0,
        source_port: 0,
        target: id1,
        target_port: 0,
        feedback: false,
    });
    state.topology_wires.push(crate::commands::RenderWire {
        source: id1,
        source_port: 0,
        target: id2,
        target_port: 0,
        feedback: false,
    });

    let lat = state.calculate_feedback_latency(0, 2, &node_latencies);
    // Path: 0 (100) → 1 (200) → reaches end 2 (50) = 350
    assert_eq!(lat, 350, "Multi-hop path: 100 + 200 + 50 = 350");
}

#[test]
fn test_calculate_feedback_latency_skips_feedback_wires() {
    // Feedback wires should NOT be traversed during feedback latency calc
    let mut state = AudioThreadState::new(2, 44100.0);

    let id0 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(100))));
    state.node_id_to_dense.insert(id0, 0);
    state.dense_to_id.push(id0);

    let id1 = NodeId::new();
    state.nodes.push(Some(Box::new(LatencyNode::new(50))));
    state.node_id_to_dense.insert(id1, 1);
    state.dense_to_id.push(id1);

    let node_latencies = hashbrown::HashMap::from_iter([(id0, 100), (id1, 50)]);

    // Only a feedback wire from 0 → 1 — should not be traversed
    state.topology_wires.push(crate::commands::RenderWire {
        source: id0,
        source_port: 0,
        target: id1,
        target_port: 0,
        feedback: true,
    });

    let lat = state.calculate_feedback_latency(0, 1, &node_latencies);
    assert_eq!(lat, 0, "Feedback wires should be excluded from traversal");
}

// ── Acceptance-criteria tests ──

/// Helper: create a `NodeDefinition` with the given number of input ports.
fn def_with_inputs(n: usize) -> crate::graph::NodeDefinition {
    let inputs = (0..n)
        .map(|i| {
            crate::graph::PortDefinition::new(
                alloc::format!("in_{i}"),
                vec![crate::graph::DataType::Audio],
                crate::graph::PortType::Optional,
                "",
            )
        })
        .collect();
    crate::graph::NodeDefinition {
        inputs,
        ..Default::default()
    }
}

/// Helper: register a node into the state manually (push node, id mappings).
/// Returns the dense id assigned to this node.
fn register_node(state: &mut AudioThreadState, id: NodeId, latency: u32) -> usize {
    let dense_id = state.nodes.len();
    state.nodes.push(Some(Box::new(LatencyNode::new(latency))));
    state.node_id_to_dense.insert(id, dense_id);
    state.dense_to_id.push(id);
    dense_id
}

/// Helper: set the node definition for a dense id with the given number of inputs.
fn set_node_def(state: &mut AudioThreadState, dense_id: usize, num_inputs: usize) {
    if dense_id >= state.node_definitions.len() {
        state.node_definitions.resize(dense_id + 1, None);
    }
    state.node_definitions[dense_id] = Some(def_with_inputs(num_inputs));
}

#[test]
fn test_parallel_paths_delay_compensation() {
    // Graph: Source_A (256 lat) ──port 0──╮
    //                                     Mixer (0 lat) → output
    // Source_B (0 lat)   ──port 1──╯
    //
    // After PDC, Mixer's port 1 (from Source_B) should get 256-sample delay.
    let mut state = AudioThreadState::new(2, 44100.0);

    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_mixer = NodeId::new();

    let dense_a = register_node(&mut state, id_a, 256);
    let dense_b = register_node(&mut state, id_b, 0);
    let dense_mixer = register_node(&mut state, id_mixer, 0);

    // Mixer needs 2 input ports for delay insertion to work.
    set_node_def(&mut state, dense_mixer, 2);

    // Wires: A→Mixer:0, B→Mixer:1
    state.topology_wires.push(crate::commands::RenderWire {
        source: id_a,
        source_port: 0,
        target: id_mixer,
        target_port: 0,
        feedback: false,
    });
    state.topology_wires.push(crate::commands::RenderWire {
        source: id_b,
        source_port: 0,
        target: id_mixer,
        target_port: 1,
        feedback: false,
    });

    // Execution order: sources first, then mixer
    state.topology_execution_order = vec![
        vec![
            RenderExecutionUnit::Node(dense_a),
            RenderExecutionUnit::Node(dense_b),
        ],
        vec![RenderExecutionUnit::Node(dense_mixer)],
    ];

    state.recalculate_latency_compensation();

    // Path latencies: A=256, B=0, Mixer = max(256,0) + 0 = 256
    assert_eq!(
        state.path_latency_scratch.get(dense_a).copied().flatten(),
        Some(256),
    );
    assert_eq!(
        state.path_latency_scratch.get(dense_b).copied().flatten(),
        Some(0),
    );
    assert_eq!(
        state
            .path_latency_scratch
            .get(dense_mixer)
            .copied()
            .flatten(),
        Some(256),
    );

    // Port 0 (from A, latency 256) should NOT be delayed (it's the max).
    // Port 1 (from B, latency 0) should get 256-sample delay compensation.
    let delay_map = state.input_delay_frames[dense_mixer]
        .as_ref()
        .expect("Mixer should have delay entries");
    assert!(
        !delay_map.contains_key(&0),
        "Port 0 (max latency path) should not be delayed"
    );
    assert_eq!(
        delay_map.get(&1).copied(),
        Some(256),
        "Port 1 (zero-latency path) should get 256-sample delay"
    );
}

#[test]
fn test_topology_change_recalculation() {
    // Phase 1: Source (128 lat) → Output (0 lat)
    //   → no compensation needed (single path).
    // Phase 2: Add Source_B (512 lat) → Output:1
    //   → Output port 0 should now get 512-128 = 384 delay.
    let mut state = AudioThreadState::new(2, 44100.0);

    let id_src = NodeId::new();
    let id_out = NodeId::new();

    let dense_src = register_node(&mut state, id_src, 128);
    let dense_out = register_node(&mut state, id_out, 0);

    set_node_def(&mut state, dense_out, 1);

    state.topology_wires.push(crate::commands::RenderWire {
        source: id_src,
        source_port: 0,
        target: id_out,
        target_port: 0,
        feedback: false,
    });
    state.topology_execution_order = vec![
        vec![RenderExecutionUnit::Node(dense_src)],
        vec![RenderExecutionUnit::Node(dense_out)],
    ];

    state.recalculate_latency_compensation();

    // With single input, no delay compensation needed.
    let has_delays = state
        .input_delay_frames
        .get(dense_out)
        .and_then(|o| o.as_ref())
        .is_none_or(|m| m.is_empty());
    assert!(has_delays, "Single path: no delay compensation needed");

    // Phase 2: add a high-latency node on a second input
    let id_src_b = NodeId::new();
    let dense_src_b = register_node(&mut state, id_src_b, 512);

    // Update definition to 2 inputs
    set_node_def(&mut state, dense_out, 2);

    state.topology_wires.push(crate::commands::RenderWire {
        source: id_src_b,
        source_port: 0,
        target: id_out,
        target_port: 1,
        feedback: false,
    });
    state.topology_execution_order = vec![
        vec![
            RenderExecutionUnit::Node(dense_src),
            RenderExecutionUnit::Node(dense_src_b),
        ],
        vec![RenderExecutionUnit::Node(dense_out)],
    ];

    state.recalculate_latency_compensation();

    // Now max input = 512, so port 0 (128) needs 512-128 = 384 delay
    let delay_map = state.input_delay_frames[dense_out]
        .as_ref()
        .expect("Output should have delay entries after topology change");
    assert_eq!(
        delay_map.get(&0).copied(),
        Some(384),
        "Port 0 should get 384-sample delay after adding high-latency source"
    );
    assert!(
        !delay_map.contains_key(&1),
        "Port 1 (max latency path) should not be delayed"
    );
}

#[test]
fn test_zero_latency_paths_not_delayed() {
    // All nodes have 0 latency → no delay compensation should be inserted.
    // Graph: A (0) → Mixer:0, B (0) → Mixer:1
    let mut state = AudioThreadState::new(2, 44100.0);

    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_mixer = NodeId::new();

    let dense_a = register_node(&mut state, id_a, 0);
    let dense_b = register_node(&mut state, id_b, 0);
    let dense_mixer = register_node(&mut state, id_mixer, 0);

    set_node_def(&mut state, dense_mixer, 2);

    state.topology_wires.push(crate::commands::RenderWire {
        source: id_a,
        source_port: 0,
        target: id_mixer,
        target_port: 0,
        feedback: false,
    });
    state.topology_wires.push(crate::commands::RenderWire {
        source: id_b,
        source_port: 0,
        target: id_mixer,
        target_port: 1,
        feedback: false,
    });

    state.topology_execution_order = vec![
        vec![
            RenderExecutionUnit::Node(dense_a),
            RenderExecutionUnit::Node(dense_b),
        ],
        vec![RenderExecutionUnit::Node(dense_mixer)],
    ];

    state.recalculate_latency_compensation();

    // No delays should be inserted anywhere.
    let has_any_delay = state
        .input_delay_frames
        .iter()
        .any(|entry| entry.as_ref().is_some_and(|m| !m.is_empty()));
    assert!(
        !has_any_delay,
        "Zero-latency graph should have no delay compensation"
    );
}

#[test]
fn test_three_way_merge_max_latency() {
    // Three paths merge into one node:
    //   A (100 lat) → Mixer:0
    //   B (300 lat) → Mixer:1
    //   C (50 lat)  → Mixer:2
    //
    // Max input latency = 300
    //   Port 0 delay = 300 - 100 = 200
    //   Port 1 delay = 0 (it's the max)
    //   Port 2 delay = 300 - 50  = 250
    let mut state = AudioThreadState::new(2, 44100.0);

    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_c = NodeId::new();
    let id_mixer = NodeId::new();

    let dense_a = register_node(&mut state, id_a, 100);
    let dense_b = register_node(&mut state, id_b, 300);
    let dense_c = register_node(&mut state, id_c, 50);
    let dense_mixer = register_node(&mut state, id_mixer, 0);

    set_node_def(&mut state, dense_mixer, 3);

    state.topology_wires.push(crate::commands::RenderWire {
        source: id_a,
        source_port: 0,
        target: id_mixer,
        target_port: 0,
        feedback: false,
    });
    state.topology_wires.push(crate::commands::RenderWire {
        source: id_b,
        source_port: 0,
        target: id_mixer,
        target_port: 1,
        feedback: false,
    });
    state.topology_wires.push(crate::commands::RenderWire {
        source: id_c,
        source_port: 0,
        target: id_mixer,
        target_port: 2,
        feedback: false,
    });

    state.topology_execution_order = vec![
        vec![
            RenderExecutionUnit::Node(dense_a),
            RenderExecutionUnit::Node(dense_b),
            RenderExecutionUnit::Node(dense_c),
        ],
        vec![RenderExecutionUnit::Node(dense_mixer)],
    ];

    state.recalculate_latency_compensation();

    let delay_map = state.input_delay_frames[dense_mixer]
        .as_ref()
        .expect("Mixer should have delay entries for 3-way merge");
    assert_eq!(
        delay_map.get(&0).copied(),
        Some(200),
        "Port 0 (100 lat) should get 200-sample delay (300-100)"
    );
    assert!(
        !delay_map.contains_key(&1),
        "Port 1 (300 lat, max) should not be delayed"
    );
    assert_eq!(
        delay_map.get(&2).copied(),
        Some(250),
        "Port 2 (50 lat) should get 250-sample delay (300-50)"
    );
}

#[test]
fn test_serial_chain_no_compensation_needed() {
    // Linear chain: A (64 lat) → B (128 lat) → C (32 lat)
    // Each node has only a single input, so there is no merge point
    // requiring delay compensation.
    let mut state = AudioThreadState::new(2, 44100.0);

    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_c = NodeId::new();

    let dense_a = register_node(&mut state, id_a, 64);
    let dense_b = register_node(&mut state, id_b, 128);
    let dense_c = register_node(&mut state, id_c, 32);

    // Each downstream node has exactly 1 input
    set_node_def(&mut state, dense_b, 1);
    set_node_def(&mut state, dense_c, 1);

    state.topology_wires.push(crate::commands::RenderWire {
        source: id_a,
        source_port: 0,
        target: id_b,
        target_port: 0,
        feedback: false,
    });
    state.topology_wires.push(crate::commands::RenderWire {
        source: id_b,
        source_port: 0,
        target: id_c,
        target_port: 0,
        feedback: false,
    });

    state.topology_execution_order = vec![
        vec![RenderExecutionUnit::Node(dense_a)],
        vec![RenderExecutionUnit::Node(dense_b)],
        vec![RenderExecutionUnit::Node(dense_c)],
    ];

    state.recalculate_latency_compensation();

    // Path latencies should accumulate: A=64, B=64+128=192, C=192+32=224
    assert_eq!(
        state.path_latency_scratch.get(dense_a).copied().flatten(),
        Some(64),
    );
    assert_eq!(
        state.path_latency_scratch.get(dense_b).copied().flatten(),
        Some(192),
    );
    assert_eq!(
        state.path_latency_scratch.get(dense_c).copied().flatten(),
        Some(224),
    );

    // No delay compensation should be inserted (single input at each merge point).
    let has_any_delay = state
        .input_delay_frames
        .iter()
        .any(|entry| entry.as_ref().is_some_and(|m| !m.is_empty()));
    assert!(
        !has_any_delay,
        "Serial chain: no delay compensation needed at any node"
    );
}

#[test]
fn test_refresh_latency_compensation_if_changed_updates_parallel_delays() {
    let mut state = AudioThreadState::new(2, 48_000.0);

    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_mixer = NodeId::new();

    let dense_a = register_node(&mut state, id_a, 0);
    let dense_b = register_node(&mut state, id_b, 0);
    let dense_mixer = register_node(&mut state, id_mixer, 0);

    set_node_def(&mut state, dense_mixer, 2);

    state.topology_wires.push(crate::commands::RenderWire {
        source: id_a,
        source_port: 0,
        target: id_mixer,
        target_port: 0,
        feedback: false,
    });
    state.topology_wires.push(crate::commands::RenderWire {
        source: id_b,
        source_port: 0,
        target: id_mixer,
        target_port: 1,
        feedback: false,
    });

    state.topology_execution_order = vec![
        vec![
            RenderExecutionUnit::Node(dense_a),
            RenderExecutionUnit::Node(dense_b),
        ],
        vec![RenderExecutionUnit::Node(dense_mixer)],
    ];

    state.recalculate_latency_compensation();
    assert!(!state.refresh_latency_compensation_if_changed());

    // Mutate node A's latency from 0 to 240 samples without rebuilding topology.
    state.nodes[dense_a] = Some(Box::new(LatencyNode::new(240)));
    assert!(state.refresh_latency_compensation_if_changed());
    assert!(!state.refresh_latency_compensation_if_changed());

    let delay_map = state.input_delay_frames[dense_mixer]
        .as_ref()
        .expect("Mixer should have delay entries after runtime latency change");
    assert_eq!(delay_map.get(&1).copied(), Some(240));
}
