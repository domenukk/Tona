use hashbrown::HashMap;
use tonband::{
    graph::{DataType, NodeDefinition, NodeId, PortDefinition, PortType},
    persistence::{SerializedGraph, SerializedNode, SerializedWire, compile_topology},
};

#[test]
fn test_serialization_deserialization() {
    let mut nodes = HashMap::new();
    let node_id = NodeId::new();
    nodes.insert(
        node_id,
        SerializedNode {
            module_type: "Oscillator".into(),
            parameters: {
                let mut p = HashMap::new();
                p.insert("frequency".into(), 440.0);
                p
            },
        },
    );

    let wires = vec![SerializedWire {
        source_node: node_id,
        source_port: "output".into(),
        target_node: NodeId::new(),
        target_port: "input".into(),
    }];

    let graph = SerializedGraph { nodes, wires };

    let serialized = serde_json::to_string(&graph).unwrap();
    let deserialized: SerializedGraph = serde_json::from_str(&serialized).unwrap();

    assert_eq!(deserialized.nodes.len(), 1);
    assert_eq!(deserialized.wires.len(), 1);

    // Check content
    let deserialized_node = deserialized.nodes.get(&node_id).unwrap();
    assert_eq!(deserialized_node.module_type, "Oscillator");
    assert_eq!(deserialized_node.parameters.get("frequency"), Some(&440.0));
}

#[test]
fn test_resolve_wires() {
    let node_src = NodeId::new();
    let node_tgt = NodeId::new();

    let graph = SerializedGraph {
        nodes: HashMap::new(),
        wires: vec![SerializedWire {
            source_node: node_src,
            source_port: "out".into(),
            target_node: node_tgt,
            target_port: "in".into(),
        }],
    };

    let mut definitions = HashMap::new();
    definitions.insert(
        node_src,
        NodeDefinition {
            name: "Source".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
        },
    );
    definitions.insert(
        node_tgt,
        NodeDefinition {
            name: "Target".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
            outputs: vec![],
        },
    );

    let resolved = graph.resolve_wires(&definitions).unwrap();

    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].output_node, node_src);
    assert_eq!(resolved[0].output_port, 0);
    assert_eq!(resolved[0].input_node, node_tgt);
    assert_eq!(resolved[0].input_port, 0);
}

#[test]
fn test_compile_topology() {
    let node_src = NodeId::new();
    let node_tgt = NodeId::new();

    let nodes = vec![node_src, node_tgt];
    let wires = vec![SerializedWire {
        source_node: node_src,
        source_port: "out".into(),
        target_node: node_tgt,
        target_port: "in".into(),
    }];

    let definitions = vec![
        (
            node_src,
            NodeDefinition {
                name: "Source".into(),
                inputs: vec![],
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "",
                )],
            },
        ),
        (
            node_tgt,
            NodeDefinition {
                name: "Target".into(),
                inputs: vec![PortDefinition::new(
                    "in",
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "",
                )],
                outputs: vec![],
            },
        ),
    ];

    let (render_wires, execution_order) = compile_topology(&nodes, &wires, &definitions).unwrap();

    assert_eq!(render_wires.len(), 1);
    assert_eq!(render_wires[0].source, node_src);
    assert_eq!(render_wires[0].target, node_tgt);
    assert!(!render_wires[0].feedback);

    assert_ne!(execution_order.len(), 0);
}
