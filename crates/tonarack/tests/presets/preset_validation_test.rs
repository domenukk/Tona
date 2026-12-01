use bevy::prelude::*;
use tonarack::{
    core::{
        module::ModuleRegistry,
        state::{NodeMetadata, TonaRackState},
    },
    impl_node_state,
};

// Mock Node States for testing
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct MockOscillator;
impl_node_state!(MockOscillator, "MockOscillator");

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct MockOutput;
impl_node_state!(MockOutput, "MockOutput");

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct MockFilter;
impl_node_state!(MockFilter, "MockFilter");

// Helper check function
fn validate_preset(state: &TonaRackState, _registry: &ModuleRegistry) -> Result<(), String> {
    let mut inputs = std::collections::HashSet::new();
    for wire in &state.wires {
        let key = (wire.dest_node, wire.dest_port.clone());
        if !inputs.insert(key) {
            return Err(format!(
                "Validation Failed: Input port {:?} on node {:?} has multiple cables!",
                wire.dest_port, wire.dest_node
            ));
        }
    }

    // 2. Output Node Exists
    let has_output = state.nodes.values().any(|n| {
        n.state.module_name() == "MockOutput" || n.state.module_name() == "MasterOutputNode"
    });
    if !has_output {
        return Err("Validation Failed: No output node found in preset.".into());
    }

    let connected_nodes: std::collections::HashSet<_> = state
        .wires
        .iter()
        .flat_map(|w| vec![w.source_node, w.dest_node])
        .collect();

    for (id, node) in &state.nodes {
        if !connected_nodes.contains(id) && state.nodes.len() > 1 {
            return Err(format!(
                "Validation Failed: Node {:?} ({}) is isolated (no wires).",
                id,
                node.state.module_name()
            ));
        }
    }

    Ok(())
}

#[test]
fn test_preset_validation_pass() {
    let mut state = TonaRackState::default();
    let registry = ModuleRegistry::default();

    let id_osc = uuid::Uuid::new_v4();
    let id_out = uuid::Uuid::new_v4();

    state.nodes.insert(
        id_osc,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOscillator),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );
    state.nodes.insert(
        id_out,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOutput),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );

    state.wires.push(tonarack::core::state::WireData {
        source_node: id_osc,
        source_port: "out".into(),
        dest_node: id_out,
        dest_port: "in".into(),
        color: LinearRgba::WHITE,
    });

    assert_eq!(validate_preset(&state, &registry), Ok(()));
}

#[test]
fn test_preset_validation_fail_double_cable() {
    let mut state = TonaRackState::default();
    let registry = ModuleRegistry::default();

    let id_osc1 = uuid::Uuid::new_v4();
    let id_osc2 = uuid::Uuid::new_v4();
    let id_out = uuid::Uuid::new_v4();

    // Setup nodes (needs output to pass that check)
    state.nodes.insert(
        id_osc1,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOscillator),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );
    state.nodes.insert(
        id_osc2,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOscillator),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );
    state.nodes.insert(
        id_out,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOutput),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );

    // Two cables to same input on Output node
    state.wires.push(tonarack::core::state::WireData {
        source_node: id_osc1,
        source_port: "out".into(),
        dest_node: id_out,
        dest_port: "in".into(),
        color: LinearRgba::WHITE,
    });
    state.wires.push(tonarack::core::state::WireData {
        source_node: id_osc2,
        source_port: "out".into(),
        dest_node: id_out,
        dest_port: "in".into(),
        color: LinearRgba::WHITE,
    });

    let res = validate_preset(&state, &registry);
    assert!(res.is_err());
    assert!(res.unwrap_err().contains("multiple cables"));
}

#[test]
fn test_preset_validation_fail_no_output() {
    let mut state = TonaRackState::default();
    let registry = ModuleRegistry::default();

    let id_osc = uuid::Uuid::new_v4();
    state.nodes.insert(
        id_osc,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOscillator),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );

    let res = validate_preset(&state, &registry);
    assert!(res.is_err());
    assert!(res.unwrap_err().contains("No output node"));
}

#[test]
fn test_preset_validation_fail_isolated_node() {
    let mut state = TonaRackState::default();
    let registry = ModuleRegistry::default();

    let id_osc = uuid::Uuid::new_v4();
    let id_out = uuid::Uuid::new_v4();
    let id_iso = uuid::Uuid::new_v4();

    state.nodes.insert(
        id_osc,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOscillator),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );
    state.nodes.insert(
        id_out,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockOutput),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );
    state.nodes.insert(
        id_iso,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(MockFilter),
            position: Vec2::ZERO,
            group_id: None,
            metadata: NodeMetadata::default(),
        },
    );

    // Connect Osc -> Out, leave Iso disconnected
    state.wires.push(tonarack::core::state::WireData {
        source_node: id_osc,
        source_port: "out".into(),
        dest_node: id_out,
        dest_port: "in".into(),
        color: LinearRgba::WHITE,
    });

    let res = validate_preset(&state, &registry);
    assert!(res.is_err());
    assert!(res.unwrap_err().contains("is isolated"));
}
