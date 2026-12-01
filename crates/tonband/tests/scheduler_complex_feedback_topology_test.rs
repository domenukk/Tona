//! Comprehensive topology and cycle-detection tests for `GraphScheduler` and `AudioThreadState`.

use tonband::{
    commands::{AudioCommand, RenderWire},
    engine::AudioThreadState,
    graph::{DataType, ExecutionUnit, NodeDefinition, NodeId, PortDefinition, PortType, Wire},
    scheduler::GraphScheduler,
};

#[test]
fn test_scheduler_linear_chain_all_forward() {
    let n1 = NodeId::new();
    let n2 = NodeId::new();
    let n3 = NodeId::new();
    let n4 = NodeId::new();
    let n5 = NodeId::new();

    let execution_order = vec![
        vec![ExecutionUnit::Node(n1)],
        vec![ExecutionUnit::Node(n2)],
        vec![ExecutionUnit::Node(n3)],
        vec![ExecutionUnit::Node(n4)],
        vec![ExecutionUnit::Node(n5)],
    ];
    let map = GraphScheduler::build_node_location_map(&execution_order);

    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n1, &n2));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n2, &n3));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n3, &n4));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n4, &n5));

    // Backward wires must be feedback
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &n5, &n1));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &n4, &n2));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &n3, &n3)); // self loop
}

#[test]
fn test_scheduler_intra_chain_multi_node_execution_units() {
    let n1 = NodeId::new();
    let n2 = NodeId::new();
    let n3 = NodeId::new();
    let n4 = NodeId::new();

    // Layer 0: Chain [n1, n2, n3]
    // Layer 1: Node n4
    let execution_order = vec![
        vec![ExecutionUnit::Chain(vec![n1, n2, n3])],
        vec![ExecutionUnit::Node(n4)],
    ];
    let map = GraphScheduler::build_node_location_map(&execution_order);

    // Intra-chain forward steps (same layer, same unit, strictly increasing pos)
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n1, &n2));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n2, &n3));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n1, &n3));

    // Chain to next layer
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n3, &n4));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &n2, &n4));

    // Intra-chain backward steps (same layer, same unit, decreasing pos)
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &n3, &n1));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &n2, &n1));

    // Next layer back to earlier layer
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &n4, &n1));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &n4, &n2));
}

#[test]
fn test_scheduler_diamond_dag_topology() {
    let a = NodeId::new();
    let b = NodeId::new();
    let c = NodeId::new();
    let d = NodeId::new();

    // Layer 0: [A]
    // Layer 1: [B, C] in parallel
    // Layer 2: [D]
    let execution_order = vec![
        vec![ExecutionUnit::Node(a)],
        vec![ExecutionUnit::Node(b), ExecutionUnit::Node(c)],
        vec![ExecutionUnit::Node(d)],
    ];
    let map = GraphScheduler::build_node_location_map(&execution_order);

    // All diamond paths are forward
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &a, &b));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &a, &c));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &b, &d));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &c, &d));

    // Reverse edges are feedback
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &d, &a));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &d, &b));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &d, &c));
}

#[test]
fn test_scheduler_nested_feedback_loops_classification() {
    let a = NodeId::new();
    let b = NodeId::new();
    let c = NodeId::new();
    let d = NodeId::new();
    let e = NodeId::new();

    // Order: Layer 0: A, Layer 1: B, Layer 2: C, Layer 3: D, Layer 4: E
    let execution_order = vec![
        vec![ExecutionUnit::Node(a)],
        vec![ExecutionUnit::Node(b)],
        vec![ExecutionUnit::Node(c)],
        vec![ExecutionUnit::Node(d)],
        vec![ExecutionUnit::Node(e)],
    ];
    let map = GraphScheduler::build_node_location_map(&execution_order);

    // Inner loop: B -> C -> B
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &b, &c));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &c, &b));

    // Outer loop: A -> B -> D -> E -> A
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &a, &b));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &b, &d));
    assert!(!GraphScheduler::is_feedback_wire_with_map(&map, &d, &e));
    assert!(GraphScheduler::is_feedback_wire_with_map(&map, &e, &a));
}

#[test]
fn test_scheduler_build_topology_maps_and_layer_planning() {
    let n1 = NodeId::new();
    let n2 = NodeId::new();
    let n3 = NodeId::new();
    let n4 = NodeId::new();

    let nodes = vec![n1, n2, n3, n4];
    let wires = vec![
        Wire {
            output_node: n1,
            output_port: 0,
            input_node: n2,
            input_port: 0,
        },
        Wire {
            output_node: n2,
            output_port: 0,
            input_node: n3,
            input_port: 0,
        },
        Wire {
            output_node: n3,
            output_port: 0,
            input_node: n4,
            input_port: 0,
        },
        // Feedback wire: n4 -> n2
        Wire {
            output_node: n4,
            output_port: 0,
            input_node: n2,
            input_port: 1,
        },
    ];

    let (adj, in_degree) = GraphScheduler::build_topology_maps(&nodes, &wires);
    assert_eq!(in_degree.get(&n1), Some(&0));
    assert_eq!(in_degree.get(&n2), Some(&2)); // fed by n1 and n4
    assert_eq!(in_degree.get(&n3), Some(&1));
    assert_eq!(in_degree.get(&n4), Some(&1));

    assert!(adj.get(&n1).unwrap().contains(&n2));
    assert!(adj.get(&n4).unwrap().contains(&n2));
}

// Dummy receiver for AudioThreadState execution tests
struct DummyReceiver;
impl tonband::queues::CommandReceiver for DummyReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[derive(Debug, Default)]
struct FeedbackTestPassthroughNode;
impl tonband::graph::GraphNode for FeedbackTestPassthroughNode {
    fn process_buffer(
        &mut self,
        inputs: tonband::graph::DataBatch,
        _frames: usize,
        _pool: &mut tonband::buffer_pool::AudioBufferPool,
        _ctx: &tonband::graph::ProcessContext,
    ) -> tonband::graph::DataBatch {
        inputs
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "FeedbackTestNode".into(),
            inputs: vec![
                PortDefinition::new("in0", vec![DataType::Audio], PortType::Optional, "In 0"),
                PortDefinition::new("in1", vec![DataType::Audio], PortType::Optional, "In 1"),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Out",
            )],
        }
    }
}

#[test]
fn test_scheduler_audio_thread_feedback_execution() {
    let mut state = AudioThreadState::new(2, 48_000.0);

    let n_in = NodeId::new();
    let n_fx = NodeId::new();
    let n_fb = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        n_in,
        Box::new(FeedbackTestPassthroughNode),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        n_fx,
        Box::new(FeedbackTestPassthroughNode),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        n_fb,
        Box::new(FeedbackTestPassthroughNode),
    ));

    let execution_order = vec![
        vec![ExecutionUnit::Node(n_in)],
        vec![ExecutionUnit::Node(n_fx)],
        vec![ExecutionUnit::Node(n_fb)],
    ];
    let map = GraphScheduler::build_node_location_map(&execution_order);

    let wires = vec![
        RenderWire {
            source: n_in,
            source_port: 0,
            target: n_fx,
            target_port: 0,
            feedback: GraphScheduler::is_feedback_wire_with_map(&map, &n_in, &n_fx),
        },
        RenderWire {
            source: n_fx,
            source_port: 0,
            target: n_fb,
            target_port: 0,
            feedback: GraphScheduler::is_feedback_wire_with_map(&map, &n_fx, &n_fb),
        },
        // Feedback wire: n_fb -> n_fx (port 1)
        RenderWire {
            source: n_fb,
            source_port: 0,
            target: n_fx,
            target_port: 1,
            feedback: GraphScheduler::is_feedback_wire_with_map(&map, &n_fb, &n_fx),
        },
    ];

    assert!(!wires[0].feedback, "n_in -> n_fx must be forward");
    assert!(!wires[1].feedback, "n_fx -> n_fb must be forward");
    assert!(wires[2].feedback, "n_fb -> n_fx must be feedback");

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires,
        execution_order,
        definitions: vec![],
    });

    let dummy_rx = DummyReceiver;
    let mut out_buffer = vec![0.0f32; 512];

    // Process multiple blocks to cycle audio through the feedback loop
    for _ in 0..10 {
        state.process(&mut out_buffer, None, &dummy_rx);
        for &s in &out_buffer {
            assert!(s.is_finite(), "Feedback loop sample must remain finite");
        }
    }
}
