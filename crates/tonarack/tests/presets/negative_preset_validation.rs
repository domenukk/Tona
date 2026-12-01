use bevy::prelude::*;
use tonarack::{
    // audio::graph::{DataType}, // Not used?
    core::{
        module::ModuleRegistry,
        state::{NodeData, TonaRackState},
    },
    ui::library::validate_preset_state,
};

#[test]
fn test_unconnected_output_fails_validation() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let mut state = TonaRackState::new_default();
    // Clear default state
    state.nodes.clear();
    state.wires.clear();

    // Add just an Output node
    let output_id = uuid::Uuid::new_v4();
    state.nodes.insert(
        output_id,
        NodeData {
            name: None,
            group_id: None,
            // NodeData
            state: Box::new(tonarack::modules::output::OutputState::default()),
            position: Vec2::ZERO,
            metadata: tonarack::core::state::NodeMetadata::new(), // Add metadata
        },
    );

    // Validate
    let result = validate_preset_state(&state, &registry);
    assert!(
        result.is_err(),
        "Unconnected Output node should fail validation"
    );
    let err = result.err().unwrap();
    // New logic returns: "Node 'Output' (ID: ...) missing required input on port 'in'"
    assert!(
        err.contains("missing required input on port 'in'"),
        "Error was: {err}"
    );
}

#[test]
fn test_unconnected_required_output_fails() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let mut state = TonaRackState::new_default();
    state.nodes.clear();
    state.wires.clear();

    // Add Lfo (has required output)
    let lfo_id = uuid::Uuid::new_v4();
    state.nodes.insert(
        lfo_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(tonarack::modules::lfo::LfoState::default()),
            position: Vec2::ZERO,
            metadata: tonarack::core::state::NodeMetadata::new(),
        },
    );

    // Validate
    let result = validate_preset_state(&state, &registry);
    assert!(
        result.is_err(),
        "Lfo with 0 outputs connected should FAIL. Result: {result:?}"
    );
    let err = result.err().unwrap();
    assert!(
        err.contains("missing required output on port 'out'"),
        "Error was: {err}"
    );
}
