use bevy::prelude::*;
use tonarack::audio::graph::{AudioGraph, NodeId, Wire};

#[test]
fn test_cable_exclusion() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    let source_a = NodeId::default();
    let source_b = NodeId::default();
    let target = NodeId::default();

    // 1. Connect A -> Target
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.add_wire(Wire {
            source_node: source_a,
            source_pin: "out".to_string(),
            target_node: target,
            target_pin: "in".to_string(),
        });
    }

    // Verify initial connection
    {
        let graph = app.world().resource::<AudioGraph>();
        assert_eq!(graph.wires.len(), 1);
        assert_eq!(graph.wires[0].source_node, source_a);
    }

    // 2. Connect B -> Target (Should replace A -> Target)
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.add_wire(Wire {
            source_node: source_b,
            source_pin: "out".to_string(),
            target_node: target,
            target_pin: "in".to_string(),
        });
    }

    // Verify exclusion
    {
        let graph = app.world().resource::<AudioGraph>();
        // This assertion creates the requirement (should allow only 1 cable per target port)
        assert_eq!(
            graph.wires.len(),
            1,
            "There should be only one wire connected to the target input"
        );
        assert_eq!(
            graph.wires[0].source_node, source_b,
            "The new wire should replace the old one"
        );
    }
}

#[test]
fn test_cable_exclusion_output() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    let source = NodeId::default();
    let target_a = NodeId::default();
    let target_b = NodeId::default();

    // 1. Connect Source -> Target A
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.add_wire(Wire {
            source_node: source,
            source_pin: "out".to_string(),
            target_node: target_a,
            target_pin: "in".to_string(),
        });
    }

    // 2. Connect Source -> Target B (Must replace Source -> Target A so no output port is ever connected twice)
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.add_wire(Wire {
            source_node: source,
            source_pin: "out".to_string(),
            target_node: target_b,
            target_pin: "in".to_string(),
        });
    }

    // Verify single-cable-per-output-port exclusion
    {
        let graph = app.world().resource::<AudioGraph>();
        assert_eq!(
            graph.wires.len(),
            1,
            "An output port must never be connected twice; connecting a second wire replaces the first"
        );
        assert_eq!(graph.wires[0].target_node, target_b);
    }
}

#[test]
fn test_all_presets_have_zero_ports_connected_twice() {
    let mut registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    for preset in tonarack::ui::library::Preset::ALL_PRESETS {
        if matches!(preset, tonarack::ui::library::Preset::Empty) {
            continue;
        }
        let state = preset.build_state(&registry);
        let mut seen_sources = std::collections::HashSet::new();
        let mut seen_targets = std::collections::HashSet::new();
        for wire in &state.wires {
            assert!(
                seen_sources.insert((wire.source_node, wire.source_port.clone())),
                "Preset '{}' connects output port {:?}:'{}' more than once",
                preset.name(),
                wire.source_node,
                wire.source_port
            );
            assert!(
                seen_targets.insert((wire.dest_node, wire.dest_port.clone())),
                "Preset '{}' connects input port {:?}:'{}' more than once",
                preset.name(),
                wire.dest_node,
                wire.dest_port
            );
        }
    }
}
