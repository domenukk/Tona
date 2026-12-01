use tonarack::{
    core::module::ModuleRegistry,
    ui::library::{Preset, validate_preset_state},
};

#[test]
fn test_all_presets_valid() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // Iterate over all presets (except Empty, which we might want to skip or handle)
    let presets = [
        Preset::EurorackVibes,
        Preset::BassFace,
        Preset::GenerativeDream,
        Preset::DuophonicLead,
        Preset::DroneScape,
        Preset::TechnoRumble,
        Preset::GlitchGarden,
        Preset::EtherealPad,
        Preset::LeadScreamer,
        Preset::NoiseIndustrial,
        Preset::CyberpunkBass,
        Preset::HeavenlyChords,
        Preset::KitchenSink,
        Preset::ModuleShowcaseNew,
        Preset::PolysynthShowcase,
        Preset::CaveSoundscape,
        Preset::AdditiveShowcase,
        Preset::AuditShowcase,
        Preset::TonbandTapeSaturated,
        Preset::Benchmarking,
        Preset::BenchmarkingParallel,
        Preset::BundledInstruments,
        Preset::PremiumInstruments,
        Preset::SynthesisShowcase,
        Preset::AllModulesShowcase,
        Preset::LightRain,
        Preset::Thunderstorm,
        Preset::ChordCathedral,
        Preset::DeepCavern,
        Preset::EuclideanPolyrhythm,
        Preset::HowlingWinds,
        Preset::LivePerformance,
        Preset::PhysicalResonance,
        Preset::RingModMayhem,
        Preset::RobotVoice,
        Preset::SpectralShimmer,
        Preset::EffectsExtended,
        Preset::UtilityShowcase,
        Preset::IoMidiShowcase,
        Preset::SequencerClipShowcase,
        Preset::ExperimentalShowcase,
        Preset::PluginHostsShowcase,
        Preset::FmCueShowcase,
    ];

    for preset in presets {
        use std::collections::{HashMap, HashSet, VecDeque};

        println!("Verifying preset: {preset:?}");

        let state = preset.build_state(&registry);

        if state.nodes.is_empty() {
            println!("  Skipping state-only preset: {preset:?}");
            continue;
        }

        // 1. Basic validation (Required ports, connectivity)
        if preset == Preset::DuophonicLead {
            println!("DEBUG: Validating DuophonicLead nodes:");
            for (id, node) in &state.nodes {
                println!("  ID: {}, Type: {}", id, node.state.module_name());
            }
        }
        match validate_preset_state(&state, &registry) {
            Ok(()) => println!("  Basic validation OK"),
            Err(e) if e.contains("unknown module type") => {
                println!("  Skipping preset {preset:?}: {e} (requires feature-gated module)");
                continue;
            }
            Err(e) => panic!("Preset {preset:?} failed basic validation: {e}"),
        }

        // 2. Check for Output and Visualizer nodes
        let has_visualizer = state
            .nodes
            .values()
            .any(|n| n.state.module_name() == "Visualizer");
        let has_output = state
            .nodes
            .values()
            .any(|n| n.state.module_name() == "Output");

        if !has_visualizer {
            println!("  Warning: Preset {preset:?} is missing a 'Visualizer' node");
        }
        assert!(has_output, "Preset {preset:?} is missing an 'Output' node");

        // 3. Check connectivity (All nodes should reach Output)
        // Build a graph for traversal

        let mut adj = HashMap::new();
        for wire in &state.wires {
            adj.entry(wire.source_node)
                .or_insert_with(Vec::new)
                .push(wire.dest_node);
        }

        let output_node_ids: Vec<_> = state
            .nodes
            .iter()
            .filter(|(_, n)| n.state.module_name() == "Output")
            .map(|(id, _)| *id)
            .collect();

        // Build reverse adj
        let mut rev_adj = HashMap::new();
        for wire in &state.wires {
            rev_adj
                .entry(wire.dest_node)
                .or_insert_with(Vec::new)
                .push(wire.source_node);
        }

        let mut reachable_to_output = HashSet::new();
        let mut queue = VecDeque::new();
        for out_id in &output_node_ids {
            reachable_to_output.insert(*out_id);
            queue.push_back(*out_id);
        }

        while let Some(curr) = queue.pop_front() {
            if let Some(preds) = rev_adj.get(&curr) {
                for &pred in preds {
                    if reachable_to_output.insert(pred) {
                        queue.push_back(pred);
                    }
                }
            }
        }

        for (id, node) in &state.nodes {
            let module_name = node.state.module_name();
            // External sinks don't route audio to the Output node
            if matches!(
                module_name,
                "SamplingRecorder" | "DiskWriter" | "MIDI Output" | "MidiOutput" | "OSC Output"
            ) {
                continue;
            }
            assert!(
                reachable_to_output.contains(id),
                "Preset {:?} has an isolated node: {} (ID: {:?}). All nodes must connect to Output.",
                preset,
                node.state.module_name(),
                id
            );

            let mut wire_count = 0;
            for wire in &state.wires {
                if wire.source_node == *id || wire.dest_node == *id {
                    wire_count += 1;
                }
            }
            assert!(
                wire_count != 0,
                "Preset {:?} has a completely un-connected node: {} (ID: {:?}). No nodes should start entirely unconnected.",
                preset,
                node.state.module_name(),
                id
            );
        }

        // 4. Check for Visualizer before Output
        // For every output, there should be a Visualizer in its direct ancestry
        for out_id in &output_node_ids {
            let mut found_viz = false;
            let mut visited = HashSet::new();
            let mut q = VecDeque::new();
            q.push_back(*out_id);
            visited.insert(*out_id);

            while let Some(curr) = q.pop_front() {
                let node_name = state.nodes.get(&curr).unwrap().state.module_name();
                if node_name == "Visualizer" {
                    found_viz = true;
                    break;
                }
                if let Some(preds) = rev_adj.get(&curr) {
                    for &pred in preds {
                        if visited.insert(pred) {
                            q.push_back(pred);
                        }
                    }
                }
            }

            if !found_viz {
                println!(
                    "  Warning: Preset {preset:?} has an Output node that is not preceded by a Visualizer"
                );
            }
        }

        println!("  Full structural validation OK");
    }
}
