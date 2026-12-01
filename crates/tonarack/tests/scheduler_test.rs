#[cfg(test)]
mod tests {
    use audio_engine::{
        graph::{ExecutionUnit, NodeId, Wire},
        scheduler::GraphScheduler,
    };
    use uuid::Uuid;

    #[test]
    fn test_simple_linear_chain() {
        let node_a = NodeId(Uuid::new_v4());
        let node_b = NodeId(Uuid::new_v4());
        let node_c = NodeId(Uuid::new_v4());

        let nodes = vec![node_a, node_b, node_c];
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
        ];

        let mut scheduler = GraphScheduler::new();
        scheduler.analyze_graph(&nodes, &wires);

        // Expect 1 cluster chain: [A, B, C] in a single layer
        assert_eq!(scheduler.execution_order.len(), 1, "Should have 1 layer");
        let layer = &scheduler.execution_order[0];
        assert_eq!(layer.len(), 1, "Layer should have 1 execution unit");
        assert!(layer.contains(&ExecutionUnit::Chain(vec![node_a, node_b, node_c])));
    }

    #[test]
    fn test_fork_branching() {
        let node_a = NodeId(Uuid::new_v4());
        let node_b = NodeId(Uuid::new_v4());
        let node_c = NodeId(Uuid::new_v4());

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
                output_port: 0,
                input_node: node_c,
                input_port: 0,
            },
        ];

        let mut scheduler = GraphScheduler::new();
        scheduler.analyze_graph(&nodes, &wires);

        // Expect layers: [A], [B, C] (or [C, B])
        assert_eq!(scheduler.execution_order.len(), 2, "Should have 2 layers");

        let layer0 = &scheduler.execution_order[0];
        assert!(layer0.contains(&ExecutionUnit::Node(node_a)));

        let layer1 = &scheduler.execution_order[1];
        assert!(layer1.contains(&ExecutionUnit::Node(node_b)));
        assert!(layer1.contains(&ExecutionUnit::Node(node_c)));
    }

    #[test]
    fn test_join_merging() {
        let node_a = NodeId(Uuid::new_v4());
        let node_b = NodeId(Uuid::new_v4());
        let node_c = NodeId(Uuid::new_v4());

        let nodes = vec![node_a, node_b, node_c];
        let wires = vec![
            Wire {
                output_node: node_a,
                output_port: 0,
                input_node: node_c,
                input_port: 0,
            },
            Wire {
                output_node: node_b,
                output_port: 0,
                input_node: node_c,
                input_port: 1,
            },
        ];

        let mut scheduler = GraphScheduler::new();
        scheduler.analyze_graph(&nodes, &wires);

        // Expect layers: [A, B], [C]
        assert_eq!(scheduler.execution_order.len(), 2);

        let layer0 = &scheduler.execution_order[0];
        assert!(layer0.contains(&ExecutionUnit::Node(node_a)));
        assert!(layer0.contains(&ExecutionUnit::Node(node_b)));

        let layer1 = &scheduler.execution_order[1];
        assert!(layer1.contains(&ExecutionUnit::Node(node_c)));
    }

    #[test]
    fn test_cycle_handling() {
        let node_a = NodeId(Uuid::new_v4());
        let node_b = NodeId(Uuid::new_v4());

        let nodes = vec![node_a, node_b];
        let wires = vec![
            Wire {
                output_node: node_a,
                output_port: 0,
                input_node: node_b,
                input_port: 0,
            },
            // Feedback loop
            Wire {
                output_node: node_b,
                output_port: 0,
                input_node: node_a,
                input_port: 0,
            },
        ];

        let mut scheduler = GraphScheduler::new();
        scheduler.analyze_graph(&nodes, &wires);

        // Should detect cycle and put nodes in remaining layer.
        // Likely 1 layer containing both, or if graph analysis is smarter/dumber:
        assert_ne!(scheduler.execution_order.len(), 0);

        let mut seen_nodes = 0;
        for layer in &scheduler.execution_order {
            for unit in layer {
                match unit {
                    ExecutionUnit::Node(_) => seen_nodes += 1,
                    ExecutionUnit::Chain(chain) => seen_nodes += chain.len(),
                }
            }
        }
        assert_eq!(seen_nodes, 2);
    }

    #[test]
    fn test_optimize_graph_long_chain() {
        let n1 = NodeId(Uuid::new_v4());
        let n2 = NodeId(Uuid::new_v4());
        let n3 = NodeId(Uuid::new_v4());
        let n4 = NodeId(Uuid::new_v4());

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
        ];

        let scheduler = GraphScheduler::new();
        let optimizations = scheduler.optimize_graph(&nodes, &wires);

        assert_eq!(optimizations.len(), 1);
        let audio_engine::scheduler::OptimizationAction::ClusterChain(chain) = &optimizations[0];
        assert_eq!(chain.len(), 4);
        assert_eq!(chain, &vec![n1, n2, n3, n4]);
    }

    #[test]
    fn test_optimize_graph_cycle_does_not_hang() {
        let node_a = NodeId(Uuid::new_v4());
        let node_b = NodeId(Uuid::new_v4());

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

        let scheduler = GraphScheduler::new();
        // This should return immediately now without causing an OOM
        let optimizations = scheduler.optimize_graph(&nodes, &wires);

        assert_eq!(optimizations.len(), 1);
        let audio_engine::scheduler::OptimizationAction::ClusterChain(chain) = &optimizations[0];
        assert_eq!(chain.len(), 2);
    }
}
