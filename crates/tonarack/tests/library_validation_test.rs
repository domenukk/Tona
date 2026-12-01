#![cfg(feature = "all_nodes")]
use bevy::prelude::LinearRgba;
use tonarack::{
    core::{
        module::{ModuleRegistry, TonaRackModule},
        state::{NodeData, TonaRackState},
    },
    modules::{
        amplifier::{AmplifierModule, AmplifierState},
        oscillator::{OscillatorModule, OscillatorState},
        output::{OutputModule, OutputState},
        visualizer::{VisualizerModule, VisualizerState},
    },
    ui::library::validate_preset_state,
};
use uuid::Uuid;

#[test]
fn test_producer_validation() {
    // 1. Setup Registry
    let mut registry = ModuleRegistry::default();
    registry.register::<OscillatorModule>();
    registry.register::<AmplifierModule>();
    registry.register::<OutputModule>();
    registry.register::<VisualizerModule>();

    // 2. Create Valid State (Produce -> Output)
    let mut state = TonaRackState::new_default();

    // Add Oscillator
    let osc_id = Uuid::new_v4();
    state.nodes.insert(
        osc_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(OscillatorState::default()),
            position: bevy::prelude::Vec2::new(0.0, 0.0),
            metadata: tonarack::core::state::NodeMetadata::new(),
        },
    );

    // Add Output
    let out_id = Uuid::new_v4();
    state.nodes.insert(
        out_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(OutputState::default()),
            position: bevy::prelude::Vec2::new(100.0, 0.0),
            metadata: tonarack::core::state::NodeMetadata::new(),
        },
    );

    // Add Visualizer
    let vis_id = Uuid::new_v4();
    state.nodes.insert(
        vis_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(VisualizerState {}),
            position: bevy::prelude::Vec2::new(50.0, 0.0),
            metadata: tonarack::core::state::NodeMetadata::new(),
        },
    );

    // Connect Osc -> Visualizer
    state.wires.push(tonarack::core::state::WireData {
        source_node: osc_id,
        source_port: "out".to_string(),
        dest_node: vis_id,
        dest_port: "in".to_string(),
        color: LinearRgba::WHITE,
    });

    // Connect Visualizer -> Output
    state.wires.push(tonarack::core::state::WireData {
        source_node: vis_id,
        source_port: "out".to_string(),
        dest_node: out_id,
        dest_port: "in".to_string(),
        color: LinearRgba::WHITE,
    });

    let result = validate_preset_state(&state, &registry);
    assert!(
        result.is_ok(),
        "State with Oscillator and Output connected should be valid: {:?}",
        result.err()
    );
}

#[test]
fn test_missing_producer_validation() {
    // 1. Setup Registry
    let mut registry = ModuleRegistry::default();
    registry.register::<OscillatorModule>();
    registry.register::<AmplifierModule>();
    registry.register::<OutputModule>();

    // 2. Create Invalid State (Gain -> Output only, no Producer)
    let mut state = TonaRackState::new_default();

    // Add Gain
    let gain_id = Uuid::new_v4();
    state.nodes.insert(
        gain_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(AmplifierState {
                gain: 1.0,
                pan: 0.0,
            }),
            position: bevy::prelude::Vec2::new(0.0, 0.0),
            metadata: tonarack::core::state::NodeMetadata::new(),
        },
    );

    // Add Output
    let out_id = Uuid::new_v4();
    state.nodes.insert(
        out_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(OutputState::default()),
            position: bevy::prelude::Vec2::new(100.0, 0.0),
            metadata: tonarack::core::state::NodeMetadata::new(),
        },
    );

    // Add Visualizer
    let vis_id = Uuid::new_v4();
    state.nodes.insert(
        vis_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(VisualizerState {}),
            position: bevy::prelude::Vec2::new(50.0, 0.0),
            metadata: tonarack::core::state::NodeMetadata::new(),
        },
    );

    // Connect Gain -> Visualizer
    state.wires.push(tonarack::core::state::WireData {
        source_node: gain_id,
        source_port: "out".to_string(),
        dest_node: vis_id,
        dest_port: "in".to_string(),
        color: LinearRgba::WHITE,
    });

    // Connect Visualizer -> Output
    state.wires.push(tonarack::core::state::WireData {
        source_node: vis_id,
        source_port: "out".to_string(),
        dest_node: out_id,
        dest_port: "in".to_string(),
        color: LinearRgba::WHITE,
    });

    let result = validate_preset_state(&state, &registry);
    assert!(result.is_err(), "State without Producer should be invalid");
}

#[test]
fn test_required_port_flag() {
    let osc = OscillatorModule;
    let def = osc.spawn_audio_node().definition();
    let out_port = def.outputs.iter().find(|p| p.name == "out").unwrap();
    assert!(
        out_port.required.is_mandatory(),
        "Oscillator 'out' port should be marked required"
    );

    let gain = AmplifierModule;
    let def_gain = gain.spawn_audio_node().definition();
    let out_gain = def_gain.outputs.iter().find(|p| p.name == "out").unwrap();
    assert!(
        out_gain.required.is_mandatory(),
        "Gain 'out' port should be required"
    );
}
