use bevy::prelude::*;
use tonarack::{
    core::state::{NodeData, NodeMetadata, TonaRackState, WireData},
    modules::{
        amplifier::AmplifierState, ladder_filter::LadderFilterState as FilterState,
        oscillator::OscillatorState,
    },
};
use uuid::Uuid;

#[test]
fn test_complex_graph_export_import() {
    let mut state = TonaRackState::new_default();

    // 1. Create Nodes
    let osc_id = Uuid::new_v4();
    let gain_id = Uuid::new_v4();
    let filter_id = Uuid::new_v4();

    // Oscillator
    let osc_state = OscillatorState {
        freq: 110.0,
        pw: 0.4,
        waveform: 1.0,   // 1.0 maps to Saw
        oversample: 1.0, // 1.0 maps to true/on
        ..OscillatorState::default()
    };
    state.nodes.insert(
        osc_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(osc_state),
            position: Vec2::new(10.0, 20.0),
            metadata: NodeMetadata::new(),
        },
    );

    // Gain
    let gain_state = AmplifierState {
        gain: 0.75,
        pan: 0.0,
    };
    state.nodes.insert(
        gain_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(gain_state),
            position: Vec2::new(150.0, 20.0),
            metadata: NodeMetadata::new(),
        },
    );

    // Filter
    let filter_state = FilterState {
        cutoff: 2000.0,
        resonance: 2.5,
        filter_type: 0.0,
        drive: 1.0,
        oversample: false,
        ..Default::default()
    };
    state.nodes.insert(
        filter_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(filter_state),
            position: Vec2::new(300.0, 20.0),
            metadata: NodeMetadata::new(),
        },
    );

    // 2. Create Wires
    // Osc -> Gain
    state.wires.push(WireData {
        source_node: osc_id,
        source_port: "out".to_string(),
        dest_node: gain_id,
        dest_port: "in".to_string(),
        color: LinearRgba::WHITE,
    });

    // Gain -> Filter
    state.wires.push(WireData {
        source_node: gain_id,
        source_port: "out".to_string(),
        dest_node: filter_id,
        dest_port: "in".to_string(),
        color: LinearRgba::RED,
    });

    // 3. Serialize
    let json = serde_json::to_string_pretty(&state).unwrap();
    println!("Serialized JSON:\n{json}");

    // Verify raw JSON contains key elements
    assert!(json.contains("\"type\": \"Oscillator\""));
    assert!(json.contains("\"type\": \"Amplifier\""));
    assert!(json.contains("\"type\": \"Ladder Filter\""));
    assert!(json.contains("\"freq\": 110.0"));
    assert!(json.contains("\"gain\": 0.75"));
    assert!(json.contains("\"cutoff\": 2000.0"));

    // 4. Deserialize
    let loaded_state: TonaRackState = serde_json::from_str(&json).unwrap();

    // 5. Comparison
    assert_eq!(state.nodes.len(), loaded_state.nodes.len());
    assert_eq!(state.wires.len(), loaded_state.wires.len());

    // Verify Oscillator
    let loaded_osc = loaded_state.nodes.get(&osc_id).unwrap();
    assert_eq!(loaded_osc.position, Vec2::new(10.0, 20.0));
    let osc_inner = loaded_osc
        .state
        .as_any()
        .downcast_ref::<OscillatorState>()
        .unwrap();
    assert_eq!(osc_inner.freq, 110.0);
    assert_eq!(osc_inner.pw, 0.4);
    assert_eq!(osc_inner.waveform, 1.0);
    assert_eq!(osc_inner.oversample, 1.0);

    // Verify Filter
    let loaded_filter = loaded_state.nodes.get(&filter_id).unwrap();
    let filter_inner = loaded_filter
        .state
        .as_any()
        .downcast_ref::<FilterState>()
        .unwrap();
    assert_eq!(filter_inner.cutoff, 2000.0);
    assert_eq!(filter_inner.resonance, 2.5);
    assert_eq!(filter_inner.drive, 1.0);
    assert!(!filter_inner.oversample);

    // Verify Wires
    assert_eq!(state.wires, loaded_state.wires);

    // 6. Complex Changes: Remove Gain Node and rewire Osc -> Filter
    let mut modified_state = loaded_state; // Clone logic if needed, but we can move

    // Remove Gain
    modified_state.nodes.remove(&gain_id).unwrap();

    // Remove wires connected to Gain
    modified_state
        .wires
        .retain(|w| w.source_node != gain_id && w.dest_node != gain_id);

    // Add new wire Osc -> Filter
    modified_state.wires.push(WireData {
        source_node: osc_id,
        source_port: "out".to_string(),
        dest_node: filter_id,
        dest_port: "in".to_string(),
        color: LinearRgba::BLUE,
    });

    // Change Oscillator Param
    if let Some(osc_node) = modified_state.nodes.get_mut(&osc_id)
        && let Some(osc_state) = osc_node
            .state
            .as_any_mut()
            .downcast_mut::<OscillatorState>()
    {
        osc_state.freq = 220.0;
    }

    // 7. Serialize Modified
    let json_mod = serde_json::to_string_pretty(&modified_state).unwrap();

    // 8. Deserialize Modified
    let reloaded_mod: TonaRackState = serde_json::from_str(&json_mod).unwrap();

    // 9. Verify Modified
    assert_eq!(reloaded_mod.nodes.len(), 2); // Osc and Filter
    assert_eq!(reloaded_mod.wires.len(), 1); // Osc -> Filter

    // Verify Osc Param Change
    let reloaded_osc = reloaded_mod.nodes.get(&osc_id).unwrap();
    let osc_state_mod = reloaded_osc
        .state
        .as_any()
        .downcast_ref::<OscillatorState>()
        .unwrap();
    assert_eq!(osc_state_mod.freq, 220.0);

    // Verify Topology
    let wire = &reloaded_mod.wires[0];
    assert_eq!(wire.source_node, osc_id);
    assert_eq!(wire.dest_node, filter_id);
}

#[test]
fn test_reverb_persistence() {
    use tonarack::modules::reverb::ReverbState;

    let mut state = TonaRackState::new_default();
    let reverb_id = Uuid::new_v4();

    let reverb_state = ReverbState {
        mix: 0.5,
        decay: 0.8,
        damping: 0.2,
        pre_delay: 50.0,
        width: 1.0,
        mode: 2.0,
        tension: 0.4,
        shimmer: 0.6,
        send_level: 1.0,
        ..ReverbState::default()
    };

    state.nodes.insert(
        reverb_id,
        NodeData {
            name: None,
            group_id: None,
            state: Box::new(reverb_state),
            position: Vec2::new(10.0, 20.0),
            metadata: NodeMetadata::new(),
        },
    );

    let json = serde_json::to_string_pretty(&state).unwrap();

    let loaded_state: TonaRackState = serde_json::from_str(&json).unwrap();

    let loaded_reverb = loaded_state.nodes.get(&reverb_id).unwrap();
    let reverb_inner = loaded_reverb
        .state
        .as_any()
        .downcast_ref::<ReverbState>()
        .unwrap();

    assert_eq!(reverb_inner.mix, 0.5);
    assert_eq!(reverb_inner.decay, 0.8);
    assert_eq!(reverb_inner.damping, 0.2);
    assert_eq!(reverb_inner.pre_delay, 50.0);
    assert_eq!(reverb_inner.width, 1.0);
    assert_eq!(reverb_inner.mode, 2.0);
    assert_eq!(reverb_inner.tension, 0.4);
    assert_eq!(reverb_inner.shimmer, 0.6);
}
