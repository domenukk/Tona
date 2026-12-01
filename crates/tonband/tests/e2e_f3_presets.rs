use hashbrown::HashMap;
use tonband::persistence::{SerializedGraph, SerializedNode};

#[test]
fn test_preset_loading_and_validity() {
    let mut nodes = HashMap::new();

    let mut params = HashMap::new();
    params.insert("Gain".to_string(), 0.5);

    let id = tonband::graph::NodeId::new();

    nodes.insert(
        id,
        SerializedNode {
            module_type: "Gain".to_string(),
            parameters: params,
        },
    );

    let preset = SerializedGraph {
        nodes,
        wires: vec![],
    };

    // We assume serde_json is available in dev-deps
    let json = serde_json::to_string(&preset).unwrap();
    let loaded: SerializedGraph = serde_json::from_str(&json).unwrap();

    assert_eq!(preset.nodes.len(), loaded.nodes.len());
    let node = &loaded.nodes[&id];
    assert_eq!(node.module_type, "Gain");
    assert_eq!(node.parameters["Gain"], 0.5);
}
