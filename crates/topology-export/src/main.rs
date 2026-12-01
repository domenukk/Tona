use audio_engine::{
    graph::NodeId,
    hashbrown::HashMap,
    persistence::{SerializedGraph, SerializedNode, SerializedWire},
};
use uuid::Uuid;

fn build_graph() -> SerializedGraph {
    let mut graph = SerializedGraph {
        nodes: HashMap::new(),
        wires: Vec::new(),
    };

    // Use fixed UUIDs for reproducibility in this test tool
    let sampler_id = NodeId(Uuid::from_u64_pair(0, 1));
    let filter_id = NodeId(Uuid::from_u64_pair(0, 2));
    let mixer_id = NodeId(Uuid::from_u64_pair(0, 3));
    let limiter_id = NodeId(Uuid::from_u64_pair(0, 4));

    graph.nodes.insert(
        sampler_id,
        SerializedNode {
            module_type: "SamplerNode".into(),
            parameters: HashMap::new(),
        },
    );

    graph.nodes.insert(
        filter_id,
        SerializedNode {
            module_type: "FilterSelectionNode".into(),
            parameters: HashMap::new(),
        },
    );

    graph.nodes.insert(
        mixer_id,
        SerializedNode {
            module_type: "MixerNode".into(),
            parameters: HashMap::new(),
        },
    );

    graph.nodes.insert(
        limiter_id,
        SerializedNode {
            module_type: "LimiterNode".into(),
            parameters: HashMap::new(),
        },
    );

    // Wiring: Sampler -> Filter -> Mixer -> Limiter
    graph.wires.push(SerializedWire {
        source_node: sampler_id,
        source_port: "output".into(),
        target_node: filter_id,
        target_port: "input".into(),
    });

    graph.wires.push(SerializedWire {
        source_node: filter_id,
        source_port: "output".into(),
        target_node: mixer_id,
        target_port: "in1".into(),
    });

    graph.wires.push(SerializedWire {
        source_node: mixer_id,
        source_port: "output".into(),
        target_node: limiter_id,
        target_port: "input".into(),
    });

    graph
}

fn main() {
    let graph = build_graph();
    let json = serde_json::to_string_pretty(&graph).unwrap();
    println!("{json}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_graph_structure() {
        let graph = build_graph();
        assert_eq!(graph.nodes.len(), 4);
        assert_eq!(graph.wires.len(), 3);

        let json = serde_json::to_string(&graph).expect("Serialization failed");
        let deserialized: SerializedGraph =
            serde_json::from_str(&json).expect("Deserialization failed");
        assert_eq!(deserialized.nodes.len(), 4);
        assert_eq!(deserialized.wires.len(), 3);
    }
}
