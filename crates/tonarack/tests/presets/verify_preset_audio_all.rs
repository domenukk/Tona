use std::collections::HashMap;

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{DataValue, GraphMessage, NodeId as EngineNodeId},
};
use crossbeam_channel::unbounded;
// redundant import removed
use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

#[test]
fn test_all_presets_produce_audio() {
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    audio_engine::buffer_pool::clear_global_pool();
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // Cleanup any old failed preset files
    // NOLINT: best-effort cleanup of stale failed_preset_* files; if the cwd can't be read there is simply nothing to clean up.
    if let Ok(entries) = std::fs::read_dir(".") {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && name.starts_with("failed_preset_")
                && std::path::Path::new(name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                std::fs::remove_file(entry.path()).unwrap();
            }
        }
    }
    // SAFETY: Registering a known, completely safe type for metadata polymorphic deserialization testing
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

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

    let mut failed_presets = Vec::new();

    for preset in presets {
        const MAX_BLOCKS: usize = 500; // ~5 seconds

        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing audio production for preset: {preset:?}");

        let mut state = preset.build_state(&registry);

        if state.nodes.is_empty() {
            println!("  Skipping state-only preset: {preset:?}");
            continue;
        }

        // Skip presets containing feature-gated modules not available in this build
        let has_unavailable_module = state
            .nodes
            .values()
            .any(|n| registry.get(n.state.module_name()).is_none());
        if has_unavailable_module {
            println!("  Skipping preset {preset:?}: contains feature-gated modules");
            continue;
        }

        let (tx, rx) = unbounded::<AudioCommand>();
        let (monitor_tx, _monitor_rx) = unbounded();
        let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);
        audio_state.realtime_safety_checks = false;

        // 1. Spawn all nodes
        let mut node_defs = HashMap::new();
        for (id, node_data) in &state.nodes {
            let module_name = node_data.state.module_name();
            let module = registry
                .get(module_name)
                .unwrap_or_else(|| panic!("Unknown module: {module_name}"));
            let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
            let def = dsp_node.definition();
            node_defs.insert(*id, def);
            println!("  Found node: {id} ({module_name})");

            tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
                .unwrap();

            // Set parameters from preset by iterating over all known JSON keys of the state
            // NOLINT: node states always serialize to a JSON object; the non-object/Err arm has no parameter keys to enumerate, so skipping it is the correct no-op.
            if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
                for (key, _) in map {
                    if let Some(DataValue::Control(f)) = node_data.state.get_parameter(&key) {
                        tx.send(AudioCommand::UpdateParam(
                            EngineNodeId(*id),
                            key.clone().into(),
                            f,
                        ))
                        .unwrap();
                    }
                }
            }
        }

        // 1.5 Propagate complex state
        for (id, node_data) in &state.nodes {
            if let Some(seq_state) = node_data
                .state
                .as_any()
                .downcast_ref::<tonarack::core::data_model::SequencerState>()
            {
                println!(
                    "  Priming Universal Sequencer with state (Patterns: {})",
                    seq_state.sequencer_data.tracks[0].patterns.len()
                );
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        seq_state.clone(),
                    )),
                ))
                .unwrap();
            }
            if let Some(synth_state) = node_data
                .state
                .as_any()
                .downcast_ref::<tonarack::modules::synth::SynthState>()
            {
                println!("  Priming Synth with state");
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        synth_state.clone(),
                    )),
                ))
                .unwrap();
            }
            if let Some(synth_state) = node_data
                .state
                .as_any()
                .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>(
            ) {
                println!("  Priming Poly Synth with state");
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        synth_state.clone(),
                    )),
                ))
                .unwrap();
            }

            let module_name = node_data.state.module_name();
            if module_name == "Sampler" {
                if let Some(path) = node_data.state.get_string_parameter("sample_path") {
                    println!("  Loading sample for Sampler node {id}");
                    // NOLINT: the referenced sample file may be absent in the test environment; a decode failure just means this Sampler runs without a preloaded sample.
                    if let Ok(decoded) =
                        tonarack::audio::decoder::decode_audio_file(std::path::Path::new(&path))
                    {
                        tx.send(AudioCommand::LoadSample {
                            node_id: EngineNodeId(*id),
                            note: 60,
                            data: std::sync::Arc::new(decoded.samples),
                            sample_rate: Some(decoded.sample_rate as f32),
                            channels: Some(decoded.channels as usize),
                            base_bpm: None,
                            layer: 0, // layer
                        })
                        .unwrap();
                    } else {
                        println!("Failed to decode sample {path:?}");
                    }
                }
            } else if module_name == "Synth" {
                if let Some(synth_state) = node_data
                    .state
                    .as_any()
                    .downcast_ref::<tonarack::modules::synth::SynthState>()
                {
                    tx.send(AudioCommand::SendNodeMessage(
                        EngineNodeId(*id),
                        audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                            synth_state.clone(),
                        )),
                    ))
                    .unwrap();
                } else {
                    println!("Warning: Could not downcast SynthState for Synth node.");
                }
            } else if module_name == "Poly Synth"
                && let Some(ps_state) = node_data
                    .state
                    .as_any()
                    .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>(
                )
            {
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        ps_state.clone(),
                    )),
                ))
                .unwrap();
            }
        }

        // 2. Set Master Output
        let master_node = state
            .nodes
            .iter()
            .find(|(_, n)| n.state.module_name() == "Output")
            .map(|(id, _)| *id);

        if let Some(master_id) = master_node {
            tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
                .unwrap();
        }

        // 3. Connect wires
        for wire in &mut state.wires {
            let tgt_def = node_defs.get(&wire.dest_node).unwrap();
            let src_def = node_defs.get(&wire.source_node).unwrap();
            if wire.dest_port == "in" && !tgt_def.inputs.iter().any(|p| p.name == "in") {
                if tgt_def.inputs.iter().any(|p| p.name == "events") {
                    wire.dest_port = "events".to_string();
                } else if tgt_def.inputs.iter().any(|p| p.name == "midi") {
                    wire.dest_port = "midi".to_string();
                }
            }
            if wire.source_port == "midi_out"
                && !src_def.outputs.iter().any(|p| p.name == "midi_out")
            {
                if src_def.outputs.iter().any(|p| p.name == "midi_out_0") {
                    wire.source_port = "midi_out_0".to_string();
                } else if src_def.outputs.iter().any(|p| p.name == "events") {
                    wire.source_port = "events".to_string();
                }
            }
        }

        let mut engine_wires = Vec::new();
        for wire in &state.wires {
            let Some(src_def) = node_defs.get(&wire.source_node) else {
                panic!(
                    "Source node {} (from wire) not found in node_defs! Known nodes: {:?}",
                    wire.source_node,
                    node_defs.keys()
                );
            };
            let Some(tgt_def) = node_defs.get(&wire.dest_node) else {
                panic!(
                    "Dest node {} (from wire) not found in node_defs! Known nodes: {:?}",
                    wire.dest_node,
                    node_defs.keys()
                );
            };

            let Some(output_port) = src_def
                .outputs
                .iter()
                .position(|p| p.name == wire.source_port)
            else {
                println!(
                    "  WARNING: Skipping invalid wire: {} -> {} (Source port '{}' not found on source node)",
                    wire.source_node, wire.dest_node, wire.source_port
                );
                continue;
            };
            let Some(input_port) = tgt_def.inputs.iter().position(|p| p.name == wire.dest_port)
            else {
                println!(
                    "  WARNING: Skipping invalid wire: {} -> {} (Port '{}' not found on target node)",
                    wire.source_node, wire.dest_node, wire.dest_port
                );
                continue;
            };

            engine_wires.push(audio_engine::graph::Wire {
                output_node: EngineNodeId(wire.source_node),
                output_port,
                input_node: EngineNodeId(wire.dest_node),
                input_port,
            });
        }

        // 4. Update Topology (scheduler logic)
        let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
        let engine_node_ids: Vec<EngineNodeId> =
            state.nodes.keys().map(|&id| EngineNodeId(id)).collect();
        scheduler.analyze_graph(&engine_node_ids, &engine_wires);

        // Compute render wires (simplified from backend.rs)
        let node_location = audio_engine::scheduler::GraphScheduler::build_node_location_map(
            &scheduler.execution_order,
        );

        let render_wires: Vec<_> = state
            .wires
            .iter()
            .filter_map(|w| {
                let src_id = EngineNodeId(w.source_node);
                let tgt_id = EngineNodeId(w.dest_node);

                if node_location.contains_key(&src_id) && node_location.contains_key(&tgt_id) {
                    let src_def = node_defs.get(&w.source_node).unwrap();
                    let tgt_def = node_defs.get(&w.dest_node).unwrap();

                    let output_port = src_def
                        .outputs
                        .iter()
                        .position(|p| p.name == w.source_port)?;
                    let input_port = tgt_def.inputs.iter().position(|p| p.name == w.dest_port)?;

                    Some(audio_engine::commands::RenderWire {
                        source: src_id,
                        source_port: output_port,
                        target: tgt_id,
                        target_port: input_port,
                        feedback:
                            audio_engine::scheduler::GraphScheduler::is_feedback_wire_with_map(
                                &node_location,
                                &src_id,
                                &tgt_id,
                            ),
                    })
                } else {
                    None
                }
            })
            .collect();

        tx.send(AudioCommand::UpdateTopology {
            wires: render_wires,
            execution_order: scheduler.execution_order.clone(),
            definitions: node_defs
                .iter()
                .map(|(id, def)| (EngineNodeId(*id), def.clone()))
                .collect(),
            modulations: std::vec::Vec::new(),
        })
        .unwrap();

        tx.send(AudioCommand::UpdateTransport(
            audio_engine::graph::Transport {
                playing: true,
                bpm: 120.0,
                time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
                ..Default::default()
            },
        ))
        .unwrap();

        // 5. MIDI Injection (Before Processing so Arpeggiator catches Step 0)
        // 6. Process audio
        let mut output = vec![0.0; 1024]; // 512 frames * 2 channels

        // Warm up and process commands
        for _ in 0..10 {
            audio_state.process(&mut output, None, &rx);
        }

        // Process more to let audio bloom
        let mut max_abs = 0.0f32;
        // 5. MIDI Injection
        for (id, node_data) in &state.nodes {
            let m_name = node_data.state.module_name();
            let def = node_defs.get(id).unwrap();
            let is_midi_input = m_name == "Midi Input"
                || m_name == "Keyboard Input"
                || m_name == "Universal Sequencer"
                || m_name == "Arpeggiator";
            let has_midi_port = def
                .inputs
                .iter()
                .any(|p| p.name == "midi" || p.name == "events" || p.name == "in");
            let is_synth = m_name == "Poly Synth"
                || m_name == "Drum Machine"
                || m_name == "Synth"
                || m_name == "CLAP Host";

            if is_midi_input || has_midi_port || is_synth {
                let note_on = audio_engine::events::TimedMidiEvent {
                    timing: 0,
                    event: audio_engine::events::MidiEvent::NoteOn {
                        channel: 0,
                        note: 48,
                        velocity: 1.0,
                    },
                };
                if m_name == "Midi Input" || m_name == "Keyboard Input" {
                    println!("DEBUG: Sending GraphMessage::MidiEvent to {m_name} ({id})");
                    tx.send(AudioCommand::SendNodeMessage(
                        EngineNodeId(*id),
                        audio_engine::graph::GraphMessage::MidiEvent(vec![note_on]),
                    ))
                    .unwrap();
                }

                // Use SendNodeMessage to avoid buffer overwrite by wires
                println!("DEBUG: Sending GraphMessage::MidiEvent to {m_name} ({id})");
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    GraphMessage::MidiEvent(vec![note_on]),
                ))
                .unwrap();
            }
        }

        // 6. Process audio
        for _ in 0..MAX_BLOCKS {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                max_abs = max_abs.max(s.abs());
            }
        }

        // Explicitly drop the audio state to ensure worker threads are cleaned
        // up before the next preset iteration starts.
        drop(audio_state);

        println!("  Max amplitude: {max_abs}");
        if max_abs <= 0.0 {
            println!("ERROR: Preset {preset:?} produced no audio");
            let json = serde_json::to_string_pretty(&state).unwrap();
            if let Err(e) = std::fs::write(format!("failed_preset_{preset:?}.json"), json) {
                eprintln!("Warning: Failed to save failed preset debug JSON: {e}");
            }
            failed_presets.push(preset);
        }
    }

    assert!(
        failed_presets.is_empty(),
        "The following presets produced no audio: {failed_presets:?}"
    );
}
