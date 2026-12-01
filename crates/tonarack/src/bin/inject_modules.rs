use std::{collections::HashSet, fs};

use tonarack::core::{
    module::ModuleRegistry,
    state::{NodeData, NodeMetadata, TonaRackState, WireData},
};
use uuid::Uuid;

fn main() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let path = "assets/presets/all_modules_showcase.json";
    let json_str = fs::read_to_string(path).unwrap();
    let mut state: TonaRackState = serde_json::from_str(&json_str).unwrap();

    // Find missing modules
    let mut used_modules = HashSet::new();
    let mut output_node_id = None;
    for (id, node) in &state.nodes {
        let name = node.state.module_name();
        used_modules.insert(name.to_string());
        if name == "Output" {
            output_node_id = Some(*id);
        }
    }

    let output_id = output_node_id.expect("Preset must have an output node");

    // Spawn a dedicated mixer for the injected nodes so they can be muted.
    let mixer_id = Uuid::new_v4();
    let mixer_state = registry.spawn_default_state("Mixer").unwrap();

    state.nodes.insert(
        mixer_id,
        NodeData {
            name: None,
            state: mixer_state,
            position: bevy::math::Vec2::new(-200.0, -1000.0),
            metadata: NodeMetadata::new(),
            group_id: None,
        },
    );

    state.wires.push(WireData {
        source_node: mixer_id,
        source_port: "out".to_string(),
        dest_node: output_id,
        dest_port: "in".to_string(),
        color: bevy::color::LinearRgba::WHITE,
    });

    let mut x = -2000.0;
    let mut y = -1000.0;

    for (name, module) in &registry.modules {
        if used_modules.contains(name) {
            continue;
        }

        println!("Injecting: {name}");

        let node_id = Uuid::new_v4();
        let default_state = module.default_state();
        let audio_node = module.spawn_audio_node();
        let def = audio_node.definition();

        state.nodes.insert(
            node_id,
            NodeData {
                name: None,
                state: default_state,
                position: bevy::math::Vec2::new(x, y),
                metadata: NodeMetadata::new(),
                group_id: None,
            },
        );

        // Spawn an Oscillator and Envelope as signal sources for the injected node's mandatory inputs.
        let osc_id = Uuid::new_v4();
        state.nodes.insert(
            osc_id,
            NodeData {
                name: None,
                state: registry.spawn_default_state("Oscillator").unwrap(),
                position: bevy::math::Vec2::new(x - 300.0, y),
                metadata: NodeMetadata::new(),
                group_id: None,
            },
        );

        // And an envelope for control inputs
        let env_id = Uuid::new_v4();
        state.nodes.insert(
            env_id,
            NodeData {
                name: None,
                state: registry.spawn_default_state("Envelope").unwrap(),
                position: bevy::math::Vec2::new(x - 300.0, y + 200.0),
                metadata: NodeMetadata::new(),
                group_id: None,
            },
        );

        for input in &def.inputs {
            if input.required.is_mandatory() {
                // Route control inputs from the Envelope, audio inputs from the Oscillator.
                let source_id = if input
                    .data_types
                    .contains(&audio_engine::graph::DataType::Control)
                {
                    env_id
                } else {
                    osc_id
                };
                state.wires.push(WireData {
                    source_node: source_id,
                    source_port: "out".to_string(),
                    dest_node: node_id,
                    dest_port: input.name.clone(),
                    color: bevy::color::LinearRgba::WHITE,
                });
            }
        }

        let mut connected_output = false;
        for output in &def.outputs {
            if output.required.is_mandatory() {
                state.wires.push(WireData {
                    source_node: node_id,
                    source_port: output.name.clone(),
                    dest_node: mixer_id,
                    dest_port: "in_0".to_string(),
                    color: bevy::color::LinearRgba::WHITE,
                });
                connected_output = true;
            }
        }
        // Ensure the node reaches the mixer even if it has no mandatory outputs.
        if !connected_output && let Some(output) = def.outputs.first() {
            state.wires.push(WireData {
                source_node: node_id,
                source_port: output.name.clone(),
                dest_node: mixer_id,
                dest_port: "in_0".to_string(),
                color: bevy::color::LinearRgba::WHITE,
            });
        }

        x += 300.0;
        if x > 2000.0 {
            x = -2000.0;
            y += 400.0;
        }
    }

    // validate
    if let Err(e) = tonarack::ui::library::validate_preset_state(&state, &registry) {
        println!("Validation error: {e}");
    } else {
        println!("Validation passed!");
        let json = serde_json::to_string_pretty(&state).unwrap();
        let mut file = fs::File::create(path).unwrap();
        std::io::Write::write_all(&mut file, json.as_bytes()).unwrap();
        println!("Successfully injected missing modules into {path}");
    }
}
