use std::collections::HashMap;

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{DataValue, GraphMessage, NodeId as EngineNodeId},
};
use crossbeam_channel::unbounded;
use tonarack::{
    core::module::ModuleRegistry,
    ui::library::{Preset, validate_preset_state},
};

const SAMPLE_RATE: f64 = 44100.0;
const CHANNELS: usize = 2;
const WARMUP_BLOCKS: usize = 10;
const MAX_PROCESSING_BLOCKS: usize = 500;
const MIDI_NOTE: u8 = 48;
const MIDI_VELOCITY: f32 = 1.0;
const BUFFER_SIZE: usize = 1024;

#[test]
fn test_synthesis_showcase_validity_and_connectivity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let preset = Preset::SynthesisShowcase;
    let state = preset.build_state(&registry);

    assert!(
        !state.nodes.is_empty(),
        "SynthesisShowcase preset should have nodes"
    );
    assert!(
        !state.wires.is_empty(),
        "SynthesisShowcase preset should have wires"
    );

    // Verify overall validity via library validation
    validate_preset_state(&state, &registry).expect("SynthesisShowcase failed validation");

    // Verify node connectivity specifically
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

        let def = registry
            .get(name)
            .expect("Module not found")
            .spawn_audio_node()
            .definition();
        let is_source_def = def.inputs.is_empty();
        let is_sink_def = def.outputs.is_empty();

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

        if !is_source_like {
            assert!(
                ins > 0,
                "SynthesisShowcase: Intermediate Node '{name}' has 0 inputs connected!"
            );
        }
        if !is_sink_like {
            assert!(
                outs > 0,
                "SynthesisShowcase: Intermediate Node '{name}' has 0 outputs connected!"
            );
        }
    }
}

#[test]
fn test_synthesis_showcase_audio_fidelity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // SAFETY: Registering a known, completely safe type for metadata polymorphic deserialization testing
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    let preset = Preset::SynthesisShowcase;
    let mut state = preset.build_state(&registry);

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(CHANNELS, SAMPLE_RATE).with_monitor(monitor_tx);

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

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .expect("Failed to send SpawnNode");

        // NOLINT: node states always serialize to a JSON object; the non-object/Err arm has no parameter keys to enumerate, so skipping it is the correct no-op.
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
            for (key, _) in map {
                if let Some(DataValue::Control(f)) = node_data.state.get_parameter(&key) {
                    tx.send(AudioCommand::UpdateParam(
                        EngineNodeId(*id),
                        key.clone().into(),
                        f,
                    ))
                    .expect("Failed to send UpdateParam");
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
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
            ))
            .expect("Failed to send SequencerState");
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::synth::SynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .expect("Failed to send SynthState");
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .expect("Failed to send PolySynthState");
        }

        let module_name = node_data.state.module_name();
        if module_name == "Sampler"
            && let Some(path) = node_data.state.get_string_parameter("sample_path")
        {
            match tonarack::audio::decoder::decode_audio_file(std::path::Path::new(&path)) {
                Ok(decoded) => {
                    tx.send(AudioCommand::LoadSample {
                        node_id: EngineNodeId(*id),
                        note: 60,
                        data: std::sync::Arc::new(decoded.samples),
                        sample_rate: Some(decoded.sample_rate as f32),
                        channels: Some(decoded.channels as usize),
                        base_bpm: None,
                        layer: 0,
                    })
                    .expect("Failed to send LoadSample");
                }
                Err(err) => {
                    eprintln!("Note: Optional preset sample '{path}' not decoded: {err}");
                }
            }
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
            .expect("Failed to send SetMasterOutput");
    }

    // 3. Connect wires
    for wire in &mut state.wires {
        let tgt_def = node_defs.get(&wire.dest_node).expect("Dest node not found");
        let src_def = node_defs
            .get(&wire.source_node)
            .expect("Source node not found");
        if wire.dest_port == "in" && !tgt_def.inputs.iter().any(|p| p.name == "in") {
            if tgt_def.inputs.iter().any(|p| p.name == "events") {
                wire.dest_port = "events".to_string();
            } else if tgt_def.inputs.iter().any(|p| p.name == "midi") {
                wire.dest_port = "midi".to_string();
            }
        }
        if wire.source_port == "midi_out" && !src_def.outputs.iter().any(|p| p.name == "midi_out") {
            if src_def.outputs.iter().any(|p| p.name == "midi_out_0") {
                wire.source_port = "midi_out_0".to_string();
            } else if src_def.outputs.iter().any(|p| p.name == "events") {
                wire.source_port = "events".to_string();
            }
        }
    }

    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let src_def = node_defs
            .get(&wire.source_node)
            .expect("Source node not found");
        let tgt_def = node_defs.get(&wire.dest_node).expect("Dest node not found");

        let output_port = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
            .unwrap_or_else(|| panic!("Output port not found"));
        let Some(input_port) = tgt_def.inputs.iter().position(|p| p.name == wire.dest_port) else {
            continue;
        };

        engine_wires.push(audio_engine::graph::Wire {
            output_node: EngineNodeId(wire.source_node),
            output_port,
            input_node: EngineNodeId(wire.dest_node),
            input_port,
        });
    }

    // 4. Update Topology
    let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
    let engine_node_ids: Vec<EngineNodeId> =
        state.nodes.keys().map(|&id| EngineNodeId(id)).collect();
    scheduler.analyze_graph(&engine_node_ids, &engine_wires);

    let node_location = audio_engine::scheduler::GraphScheduler::build_node_location_map(
        &scheduler.execution_order,
    );

    let render_wires: Vec<_> = state
        .wires
        .iter()
        .filter_map(|w| {
            let src_id = EngineNodeId(w.source_node);
            let tgt_id = EngineNodeId(w.dest_node);

            if let Some(dest_node_data) = state.nodes.get(&w.dest_node) {
                let dest_module_name = dest_node_data.state.module_name();
                let is_dest_synth = dest_module_name.contains("Synth")
                    || dest_module_name.contains("Pad")
                    || dest_module_name.contains("Lead");
                if is_dest_synth && (w.dest_port == "midi" || w.dest_port == "events") {
                    return None;
                }
            }

            if node_location.contains_key(&src_id) && node_location.contains_key(&tgt_id) {
                let src_def = node_defs
                    .get(&w.source_node)
                    .expect("Source node not found");
                let tgt_def = node_defs.get(&w.dest_node).expect("Dest node not found");

                let output_port = src_def
                    .outputs
                    .iter()
                    .position(|p| p.name == w.source_port)
                    .expect("Output port not found");
                let input_port = tgt_def
                    .inputs
                    .iter()
                    .position(|p| p.name == w.dest_port)
                    .expect("Input port not found");

                Some(audio_engine::commands::RenderWire {
                    source: src_id,
                    source_port: output_port,
                    target: tgt_id,
                    target_port: input_port,
                    feedback: audio_engine::scheduler::GraphScheduler::is_feedback_wire_with_map(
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
    .expect("Failed to send UpdateTopology");

    tx.send(AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
            ..Default::default()
        },
    ))
    .expect("Failed to send UpdateTransport");

    let mut output = vec![0.0; BUFFER_SIZE];

    for _ in 0..WARMUP_BLOCKS {
        audio_state.process(&mut output, None, &rx);
    }

    let mut max_abs = 0.0f32;

    for (id, node_data) in &state.nodes {
        let m_name = node_data.state.module_name();
        let def = node_defs.get(id).expect("Node def not found");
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
                    note: MIDI_NOTE,
                    velocity: MIDI_VELOCITY,
                },
            };
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::MidiEvent(vec![note_on]),
            ))
            .expect("Failed to send MidiEvent");
        }
    }

    for _ in 0..MAX_PROCESSING_BLOCKS {
        audio_state.process(&mut output, None, &rx);
        for &s in &output {
            max_abs = max_abs.max(s.abs());
        }
    }

    // Explicitly drop the audio state to ensure worker threads are cleaned up
    // while TLS (tracing subscriber) is still alive.
    drop(audio_state);

    assert!(max_abs > 0.0, "SynthesisShowcase preset produced no audio");
}
