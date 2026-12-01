use std::{fs::File, io::Write};

use tonarack::core::{
    module::ModuleRegistry,
    state::{NodeData, NodeMetadata, TonaRackState, WireData},
};
use uuid::Uuid;

fn generate_showcase_state(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    // Add output node
    let output_id = Uuid::new_v4();
    state.nodes.insert(
        output_id,
        NodeData {
            state: registry.spawn_default_state("Output").unwrap(),
            position: bevy::math::Vec2::new(1000.0, 0.0),
            metadata: NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );

    // Add visualizer
    let vis_id = Uuid::new_v4();
    state.nodes.insert(
        vis_id,
        NodeData {
            state: registry.spawn_default_state("Visualizer").unwrap(),
            position: bevy::math::Vec2::new(1000.0, 200.0),
            metadata: NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );

    // Wire visualizer to output so output is visualized
    state.wires.push(WireData {
        source_node: vis_id,
        source_port: "out".to_string(),
        dest_node: output_id,
        dest_port: "in".to_string(),
        color: bevy::color::LinearRgba::WHITE,
    });

    // Now loop over all registered modules
    let mut x = 0.0;
    let mut y = 0.0;
    for (name, module) in &registry.modules {
        if name == "Output" || name == "Visualizer" || name == "Mixer" || name == "MasterBus" {
            continue;
        }

        let node_id = Uuid::new_v4();
        let default_state = module.default_state();
        state.nodes.insert(
            node_id,
            NodeData {
                state: default_state,
                position: bevy::math::Vec2::new(x, y),
                metadata: NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );

        // Inputs left unwired: visual showcase grid, not a playable patch.

        x += 200.0;
        if x > 2000.0 {
            x = 0.0;
            y += 200.0;
        }
    }

    state
}

fn main() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let state = generate_showcase_state(&registry);

    let json = serde_json::to_string_pretty(&state).unwrap();
    let mut file = File::create("../../assets/presets/all_modules_showcase.json").unwrap();
    file.write_all(json.as_bytes()).unwrap();
    println!("Generated!");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_showcase_state() {
        let mut registry = ModuleRegistry::default();
        tonarack::register_default_modules(&mut registry);

        let state = generate_showcase_state(&registry);

        assert!(state.nodes.len() > 2); // Output, Visualizer + modules
        assert_eq!(state.wires.len(), 1);
        assert_eq!(state.wires[0].source_port, "out");
        assert_eq!(state.wires[0].dest_port, "in");

        let has_output = state
            .nodes
            .values()
            .any(|n| n.state.module_name() == "Output");
        let has_vis = state
            .nodes
            .values()
            .any(|n| n.state.module_name() == "Visualizer");
        assert!(has_output);
        assert!(has_vis);
    }
}
