use std::{collections::HashMap, fs, path::Path};

use bevy::prelude::*;
use tonarack::{
    core::{
        module::ModuleRegistry,
        state::{NodeData, TonaRackState},
    },
    modules::{midi_input::MidiInputState, output::OutputState},
    ui::library::sanitize_connections,
};

#[test]
fn fix_all_presets() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // SAFETY: Registering safe metadata types for preset deserialization.
    unsafe {
        use serde_anymap::serdeany::RegistryBuilder;
        RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
        RegistryBuilder::register::<tonarack::core::metadata::FilePath>();
        RegistryBuilder::register::<tonarack::core::metadata::PluginState>();
        RegistryBuilder::register::<tonarack::core::metadata::IsCollapsed>();
        RegistryBuilder::register::<tonarack::core::metadata::IsBypassed>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let local_presets = Path::new(&manifest_dir).join("assets/presets");
    let presets_dir = if local_presets.is_dir() {
        local_presets
    } else {
        Path::new(&manifest_dir).join("../../assets/presets")
    };
    let temp_out_dir = tempfile::tempdir().expect("create temp dir for fix_all_presets");

    let mut all_presets: HashMap<String, TonaRackState> = HashMap::new();

    for entry in fs::read_dir(presets_dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            let content = fs::read_to_string(&path).unwrap();
            let name = path.file_stem().unwrap().to_str().unwrap().to_string();
            match TonaRackState::from_json_with_registry(&content, &registry) {
                Ok(state) => {
                    all_presets.insert(name, state);
                }
                Err(e) => panic!("Error deserializing preset '{name}': {e}"),
            }
        }
    }

    let mut overall_changed = false;

    for (name, state) in &mut all_presets {
        let mut changed = false;

        let initial_wires = state.wires.len();
        sanitize_connections(state);
        if state.wires.len() != initial_wires {
            println!(
                "[{}] Sanitized {} duplicate wires",
                name,
                initial_wires - state.wires.len()
            );
            changed = true;
        }

        // Check for missing nodes referenced by wires
        let mut missing_nodes = Vec::new();
        for wire in &state.wires {
            if !state.nodes.contains_key(&wire.dest_node) {
                missing_nodes.push((wire.dest_node, wire.source_node));
            }
        }

        for (missing_id, source_id) in missing_nodes {
            println!("[{name}] Found missing node {missing_id:?} (connected from {source_id:?})");
            let pos = if let Some(src) = state.nodes.get(&source_id) {
                src.position + Vec2::new(200.0, 0.0)
            } else {
                Vec2::new(0.0, 0.0)
            };

            state.nodes.insert(
                missing_id,
                NodeData {
                    name: None,
                    group_id: None,
                    state: Box::new(OutputState::default()),
                    position: pos,
                    metadata: tonarack::core::state::NodeMetadata::new(),
                },
            );
            changed = true;
            println!("  Restored missing Output node at {pos:?}");
        }

        let wires_snapshot = state.wires.clone();
        for (id, node) in &mut state.nodes {
            if node.state.module_name() == "Empty" {
                let input_count = wires_snapshot.iter().filter(|w| w.dest_node == *id).count();
                let output_count = wires_snapshot
                    .iter()
                    .filter(|w| w.source_node == *id)
                    .count();

                if input_count == 0 && output_count > 0 {
                    println!("[{name}] Fixing Midi Input: {id:?}");
                    node.state = Box::new(MidiInputState);
                    changed = true;
                } else if input_count > 0 && output_count == 0 {
                    println!("[{name}] Fixing Output: {id:?}");
                    node.state = Box::new(OutputState::default());
                    changed = true;
                } else if input_count > 1 {
                    println!("[{name}] Fixing Mixer: {id:?}");
                    node.state = Box::new(audio_engine::modules::mixer::MixerState::default());
                    changed = true;
                }
            }
        }

        if changed {
            overall_changed = true;
            let out_path = temp_out_dir.path().join(format!("{name}.json"));
            let new_json = serde_json::to_string_pretty(state).unwrap();
            fs::write(&out_path, new_json).unwrap();
        }
    }

    if overall_changed {
        println!("Presets were sanitized into temporary directory");
    }

    // Verify at least one preset was loaded and processed
    assert!(
        !all_presets.is_empty(),
        "Should have found at least one preset file to process"
    );
}
