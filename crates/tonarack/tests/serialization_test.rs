#[cfg(test)]
mod tests {
    use tonarack::{
        core::state::{NodeData, NodeMetadata, TonaRackState, WireData},
        modules::amplifier::AmplifierState,
    };
    use uuid::Uuid;

    #[test]
    fn test_state_serialization_roundtrip() {
        let mut original_state = TonaRackState::default();

        let node_id = Uuid::new_v4();
        let gain_state = AmplifierState {
            gain: 0.75,
            pan: 0.0,
        };

        original_state.nodes.insert(
            node_id,
            NodeData {
                group_id: None,
                state: Box::new(gain_state),
                position: bevy::prelude::Vec2::ZERO,
                metadata: NodeMetadata::default(),
                name: None,
            },
        );

        original_state.wires.push(WireData {
            source_node: node_id,
            source_port: "out".to_string(),
            dest_node: Uuid::new_v4(), // Dummy dest
            dest_port: "in".to_string(),
            color: bevy::prelude::LinearRgba::WHITE,
        });

        // Serialize
        let serialized = serde_json::to_string_pretty(&original_state).unwrap();
        println!("Serialized State:\n{serialized}");

        // Deserialize
        let deserialized: TonaRackState = serde_json::from_str(&serialized).unwrap();

        // Verify
        assert_eq!(original_state.wires.len(), deserialized.wires.len());
        assert_eq!(original_state.nodes.len(), deserialized.nodes.len());

        let restored_node = deserialized.nodes.get(&node_id).unwrap();
        // 3. Verify values
        let amp_state = deserialized.nodes.get(&node_id).unwrap();
        assert_eq!(amp_state.state.module_name(), "Amplifier");

        // We can check parameter via get_parameter trait method
        let val = restored_node.state.get_parameter("gain");
        if let Some(tonarack::audio::graph::DataValue::Control(v)) = val {
            assert_eq!(v, 0.75);
        } else {
            panic!("Parameter 'gain' failed to restore correctly");
        }
    }
}
