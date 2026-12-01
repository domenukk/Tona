#[cfg(test)]
mod tests {
    use std::{collections::HashMap, fs, path::Path};

    use audio_engine::NodeId;
    use tonarack::{
        audio::{backend::AudioCommand, offline_renderer::OfflineRenderContext},
        core::module::ModuleRegistry,
        register_default_modules,
    };

    #[test]
    fn test_all_presets_audio() {
        let mut registry = ModuleRegistry::default();
        register_default_modules(&mut registry);

        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let presets_dir = Path::new(manifest_dir).join("../../assets/presets");

        let entries = fs::read_dir(presets_dir).unwrap();
        for entry in entries {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
                let filename = path.file_name().unwrap().to_str().unwrap();
                println!("Testing preset: {filename}");
                test_single_preset(&path, &registry);
            }
        }
    }

    fn test_single_preset(path: &Path, registry: &ModuleRegistry) {
        let json_str = fs::read_to_string(path).unwrap();
        let state =
            tonarack::core::state::TonaRackState::from_json_with_registry(&json_str, registry)
                .unwrap_or_else(|e| panic!("Failed to deserialize preset {}: {e}", path.display()));

        let mut renderer = OfflineRenderContext::new(44100.0, 2);
        let sender = renderer.command_sender();

        let mut spawned_nodes = HashMap::new();
        let mut node_definitions = Vec::new();
        let mut output_node_id = None;

        // 1. Spawn Nodes
        for (uuid, node_data) in &state.nodes {
            let node_id = NodeId(*uuid);
            let module_type = node_data.state.module_name();

            let module = registry.get(module_type).unwrap_or_else(|| {
                panic!(
                    "Unknown module type '{module_type}' in preset {}",
                    path.display()
                )
            });
            let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
            let def = dsp_node.definition();
            node_definitions.push((node_id, def.clone()));

            sender
                .send(AudioCommand::SpawnNode(node_id, dsp_node))
                .unwrap();

            spawned_nodes.insert(node_id, def);

            if module_type == "Output" {
                output_node_id = Some(node_id);
            }
        }

        assert!(
            output_node_id.is_some(),
            "No Output node found in preset {}",
            path.display()
        );
        if let Some(out_id) = output_node_id {
            sender
                .send(AudioCommand::SetMasterOutput(Some(out_id)))
                .unwrap();
        }

        // 2. Build Wires
        let mut engine_wires = Vec::new();
        for wire_val in &state.wires {
            let src_id = NodeId(wire_val.source_node);
            let dst_id = NodeId(wire_val.dest_node);
            let src_port = wire_val.source_port.as_str();
            let dst_port = wire_val.dest_port.as_str();

            let src_def = spawned_nodes.get(&src_id).expect("source node spawned");
            let dst_def = spawned_nodes.get(&dst_id).expect("dest node spawned");

            let output_port = src_def
                .outputs
                .iter()
                .position(|p| p.name == src_port)
                .or_else(|| {
                    if (src_def.name == "Mixer" || src_def.name == "master_bus")
                        && src_port.starts_with("out")
                    {
                        src_def.outputs.iter().position(|p| p.name == "out")
                    } else {
                        None
                    }
                });
            let input_port = dst_def.inputs.iter().position(|p| p.name == dst_port);

            assert!(
                output_port.is_some() && input_port.is_some(),
                "Port not found for wire: {}:{} -> {}:{} in preset {}",
                src_def.name,
                src_port,
                dst_def.name,
                dst_port,
                path.display()
            );

            if let (Some(out_idx), Some(in_idx)) = (output_port, input_port) {
                engine_wires.push(audio_engine::graph::Wire {
                    output_node: src_id,
                    output_port: out_idx,
                    input_node: dst_id,
                    input_port: in_idx,
                });
            }
        }

        // 3. Schedule and Update Topology
        let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
        let engine_nodes: Vec<audio_engine::NodeId> = spawned_nodes.keys().copied().collect();

        scheduler.analyze_graph(&engine_nodes, &engine_wires);

        // Convert execution order to RenderWires (simplified for test, assuming no feedback for now)

        let mut render_wires = Vec::new();
        for wire in &engine_wires {
            render_wires.push(audio_engine::commands::RenderWire {
                source: wire.output_node,
                source_port: wire.output_port,
                target: wire.input_node,
                target_port: wire.input_port,
                feedback: false, // Assume no feedback for simplicity in this test
            });
        }

        sender
            .send(AudioCommand::UpdateTopology {
                wires: render_wires,
                execution_order: scheduler.execution_order.clone(),
                definitions: node_definitions,
                modulations: Vec::new(),
            })
            .unwrap();

        // 4. Render Audio
        // Render 0.1 seconds
        let output = renderer.render(0.1, |_| {});

        assert!(
            !output.is_empty(),
            "Output is empty for preset {}",
            path.display()
        );
        println!(
            "Successfully rendered {} samples for preset {}",
            output.len(),
            path.display()
        );
    }
}
