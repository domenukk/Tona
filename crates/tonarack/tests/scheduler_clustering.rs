use audio_engine::{
    graph::{ExecutionUnit, NodeId, NodeId as AeNodeId, Wire, Wire as AeWire},
    scheduler::GraphScheduler,
};

#[test]
fn test_cluster_detection() {
    let scheduler = GraphScheduler::new();

    // Create a linear chain: A -> B -> C
    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_c = NodeId::new();

    let nodes = [id_a, id_b, id_c];

    let wires = [
        Wire {
            output_node: id_a,
            output_port: 0,
            input_node: id_b,
            input_port: 0,
        },
        Wire {
            output_node: id_b,
            output_port: 0,
            input_node: id_c,
            input_port: 0,
        },
    ];

    let ae_nodes: Vec<AeNodeId> = nodes.to_vec();
    let ae_wires: Vec<AeWire> = wires
        .iter()
        .map(|w| AeWire {
            output_node: w.output_node,
            output_port: 0,
            input_node: w.input_node,
            input_port: 0,
        })
        .collect();

    let optimizations = scheduler.optimize_graph(&ae_nodes, &ae_wires);

    println!("Found {} optimizations", optimizations.len());
    for opt in &optimizations {
        println!("{opt:?}");
    }

    assert_eq!(optimizations.len(), 1, "Should find 1 cluster");
    match &optimizations[0] {
        audio_engine::scheduler::OptimizationAction::ClusterChain(chain) => {
            assert_eq!(chain.len(), 3);
            assert_eq!(chain[0], id_a);
            assert_eq!(chain[1], id_b);
            assert_eq!(chain[2], id_c);
        }
    }
}

#[test]
fn test_no_cluster_branching() {
    let scheduler = GraphScheduler::new();

    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_c = NodeId::new();

    let nodes = [id_a, id_b, id_c];

    let wires = [
        Wire {
            output_node: id_a,
            output_port: 0,
            input_node: id_b,
            input_port: 0,
        },
        Wire {
            output_node: id_a,
            output_port: 0, // Same output port (split) or different (multi-out)?
            // Usually branching implies simple Split.
            input_node: id_c,
            input_port: 0,
        },
    ];

    let ae_nodes: Vec<AeNodeId> = nodes.to_vec();
    let ae_wires: Vec<AeWire> = wires
        .iter()
        .map(|w| AeWire {
            output_node: w.output_node,
            output_port: 0,
            input_node: w.input_node,
            input_port: 0,
        })
        .collect();

    let optimizations = scheduler.optimize_graph(&ae_nodes, &ae_wires);

    // A has 2 targets, so it shouldn't be start of a cluster with B or C.
    // B and C are terminals.

    assert_eq!(
        optimizations.len(),
        0,
        "Should find 0 clusters due to branching at A"
    );
}

#[test]
fn test_scheduler_parallelism() {
    let mut scheduler = GraphScheduler::new();

    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_c = NodeId::new();
    let id_d = NodeId::new();

    let nodes = [id_a, id_b, id_c, id_d];
    let wires = [
        Wire {
            output_node: id_a,
            output_port: 0,
            input_node: id_b,
            input_port: 0,
        },
        Wire {
            output_node: id_c,
            output_port: 0,
            input_node: id_d,
            input_port: 0,
        },
    ];

    let ae_nodes: Vec<AeNodeId> = nodes.to_vec();
    let ae_wires: Vec<AeWire> = wires
        .iter()
        .map(|w| AeWire {
            output_node: w.output_node,
            output_port: 0,
            input_node: w.input_node,
            input_port: 0,
        })
        .collect();

    scheduler.analyze_graph(&ae_nodes, &ae_wires);

    println!("Execution Order: {:?}", scheduler.execution_order);

    assert_eq!(scheduler.execution_order.len(), 1, "Should have 1 layer");

    // Layer 0 should contain both chains in parallel
    let layer_0 = &scheduler.execution_order[0];
    assert!(
        layer_0.contains(&ExecutionUnit::Chain(vec![id_a, id_b])),
        "Layer 0 missing chain A->B"
    );
    assert!(
        layer_0.contains(&ExecutionUnit::Chain(vec![id_c, id_d])),
        "Layer 0 missing chain C->D"
    );
}
