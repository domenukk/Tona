use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

#[test]
fn test_preset_graph_connectivity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let mut all_ok = true;

    for &preset in Preset::ALL_PRESETS {
        if preset == Preset::Empty {
            continue;
        }
        let state = preset.build_state(&registry);
        if state.nodes.is_empty() {
            continue;
        }

        let mut in_counts = std::collections::HashMap::new();
        let mut out_counts = std::collections::HashMap::new();

        for id in state.nodes.keys() {
            in_counts.insert(*id, 0);
            out_counts.insert(*id, 0);
        }

        for wire in &state.wires {
            *in_counts.entry(wire.dest_node).or_insert(0) += 1;
            *out_counts.entry(wire.source_node).or_insert(0) += 1;
        }

        for (id, node) in &state.nodes {
            let name = node.state.module_name();
            let ins = in_counts[id];
            let outs = out_counts[id];

            let def = registry.get(name).unwrap().spawn_audio_node().definition();
            let is_source_def = def.inputs.is_empty();
            let is_sink_def = def.outputs.is_empty();

            // Loose definitions of what is "source-like" or "sink-like" in these presets
            let is_source_like = is_source_def
                || name == "Oscillator"
                || name == "Poly Synth"
                || name == "Midi Input"
                || name == "Lfo"
                || name == "LFO"
                || name == "Noise"
                || name == "Random"
                || name == "Sampler"
                || name == "Universal Sequencer"
                || name == "Euclidean Sequencer"
                || name == "Test Tone"
                || name == "Wavetable"
                || name == "Timeline"
                || name == "Clock"
                || name == "Constant";
            let is_sink_like = is_sink_def
                || name == "Output"
                || name == "Visualizer"
                || name == "Metering"
                || name == "SamplingRecorder"
                || name == "AudioInput";

            if !is_source_like && ins == 0 {
                println!(
                    "Preset {}: Intermediate Node '{}' has 0 inputs connected!",
                    preset.name(),
                    name
                );
                all_ok = false;
            }
            if !is_sink_like && outs == 0 {
                println!(
                    "Preset {}: Intermediate Node '{}' has 0 outputs connected!",
                    preset.name(),
                    name
                );
                all_ok = false;
            }
        }
    }

    assert!(
        all_ok,
        "Some presets had unconnected ports that they shouldn't have."
    );
}
