use tonband::{
    graph::{ExecutionUnit, NodeId, Wire},
    scheduler::{GraphScheduler, OptimizationAction},
};

#[test]
fn test_build_topology_maps_empty() {
    let nodes = vec![];
    let wires = vec![];
    let (adj, in_degree) = GraphScheduler::build_topology_maps(&nodes, &wires);
    assert_eq!(adj.len(), 0);
    assert_eq!(in_degree.len(), 0);
}

#[test]
fn test_build_topology_maps_simple() {
    let node_a = NodeId::new();
    let node_b = NodeId::new();
    let nodes = vec![node_a, node_b];
    let wires = vec![Wire {
        output_node: node_a,
        output_port: 0,
        input_node: node_b,
        input_port: 0,
    }];
    let (adj, in_degree) = GraphScheduler::build_topology_maps(&nodes, &wires);

    assert_eq!(adj.len(), 2);
    assert_eq!(adj.get(&node_a).unwrap(), &vec![node_b]);
    assert_eq!(adj.get(&node_b).unwrap(), &vec![]);

    assert_eq!(in_degree.len(), 2);
    assert_eq!(*in_degree.get(&node_a).unwrap(), 0);
    assert_eq!(*in_degree.get(&node_b).unwrap(), 1);
}

#[test]
fn test_optimize_graph_chain() {
    let scheduler = GraphScheduler::new();
    let node_a = NodeId::new();
    let node_b = NodeId::new();
    let nodes = vec![node_a, node_b];
    let wires = vec![Wire {
        output_node: node_a,
        output_port: 0,
        input_node: node_b,
        input_port: 0,
    }];

    let opts = scheduler.optimize_graph(&nodes, &wires);
    assert_eq!(opts.len(), 1);
    match &opts[0] {
        OptimizationAction::ClusterChain(chain) => {
            assert_eq!(chain, &vec![node_a, node_b]);
        }
    }
}

#[test]
fn test_analyze_graph_linear_clustered() {
    let mut scheduler = GraphScheduler::new();
    let node_a = NodeId::new();
    let node_b = NodeId::new();
    let nodes = vec![node_a, node_b];
    let wires = vec![Wire {
        output_node: node_a,
        output_port: 0,
        input_node: node_b,
        input_port: 0,
    }];

    scheduler.analyze_graph(&nodes, &wires);

    assert_eq!(scheduler.execution_order.len(), 1);
    assert_eq!(
        scheduler.execution_order[0],
        vec![ExecutionUnit::Chain(vec![node_a, node_b])]
    );
}

#[test]
fn test_analyze_graph_parallel() {
    let mut scheduler = GraphScheduler::new();
    let node_a = NodeId::new();
    let node_b = NodeId::new();
    let node_c = NodeId::new();
    let nodes = vec![node_a, node_b, node_c];
    let wires = vec![
        Wire {
            output_node: node_a,
            output_port: 0,
            input_node: node_b,
            input_port: 0,
        },
        Wire {
            output_node: node_a,
            output_port: 1,
            input_node: node_c,
            input_port: 0,
        },
    ];

    scheduler.analyze_graph(&nodes, &wires);

    assert_eq!(scheduler.execution_order.len(), 2);
    assert_eq!(
        scheduler.execution_order[0],
        vec![ExecutionUnit::Node(node_a)]
    );

    let layer1 = &scheduler.execution_order[1];
    assert_eq!(layer1.len(), 2);
    assert!(layer1.contains(&ExecutionUnit::Node(node_b)));
    assert!(layer1.contains(&ExecutionUnit::Node(node_c)));
}

#[test]
fn test_analyze_graph_cycle() {
    let mut scheduler = GraphScheduler::new();
    let node_a = NodeId::new();
    let node_b = NodeId::new();
    let nodes = vec![node_a, node_b];
    let wires = vec![
        Wire {
            output_node: node_a,
            output_port: 0,
            input_node: node_b,
            input_port: 0,
        },
        Wire {
            output_node: node_b,
            output_port: 0,
            input_node: node_a,
            input_port: 0,
        },
    ];

    scheduler.analyze_graph(&nodes, &wires);

    println!("Execution order: {:?}", scheduler.execution_order);

    assert_eq!(scheduler.execution_order.len(), 1);
    let layer = &scheduler.execution_order[0];
    assert_eq!(layer.len(), 1);
    assert_eq!(layer[0], ExecutionUnit::Chain(vec![node_a, node_b]));
}

#[test]
fn test_analyze_graph_complex_cycle() {
    let mut scheduler = GraphScheduler::new();
    let node_a = NodeId::new();
    let node_b = NodeId::new();
    let node_c = NodeId::new();
    let node_d = NodeId::new();
    let nodes = vec![node_a, node_b, node_c, node_d];
    let wires = vec![
        Wire {
            output_node: node_a,
            output_port: 0,
            input_node: node_b,
            input_port: 0,
        },
        Wire {
            output_node: node_b,
            output_port: 0,
            input_node: node_c,
            input_port: 0,
        },
        Wire {
            output_node: node_c,
            output_port: 0,
            input_node: node_a,
            input_port: 0,
        },
        Wire {
            output_node: node_b,
            output_port: 1,
            input_node: node_d,
            input_port: 0,
        },
    ];

    scheduler.analyze_graph(&nodes, &wires);

    println!(
        "Execution order complex cycle: {:?}",
        scheduler.execution_order
    );

    // All nodes should be scheduled.
    let mut scheduled_nodes = std::collections::HashSet::new();
    for layer in &scheduler.execution_order {
        for unit in layer {
            match unit {
                ExecutionUnit::Node(id) => {
                    scheduled_nodes.insert(*id);
                }
                ExecutionUnit::Chain(chain) => {
                    for &id in chain {
                        scheduled_nodes.insert(id);
                    }
                }
            }
        }
    }
    assert_eq!(scheduled_nodes.len(), 4);
    assert!(scheduled_nodes.contains(&node_a));
    assert!(scheduled_nodes.contains(&node_b));
    assert!(scheduled_nodes.contains(&node_c));
    assert!(scheduled_nodes.contains(&node_d));
}
