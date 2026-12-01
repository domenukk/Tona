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
const PROCESS_BLOCKS: usize = 500;
const BUFFER_SIZE: usize = 1024;
const MIDI_NOTE: u8 = 48;
const MIDI_VELOCITY: f32 = 1.0;

#[test]
fn test_utility_showcase_structure_and_modules() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // SAFETY: Registering a known, completely safe type for metadata deserialization
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    let state = Preset::UtilityShowcase.build_state(&registry);

    if state.nodes.is_empty() {
        println!("Skipping state-only preset: UtilityShowcase");
        return;
    }

    // Structure assertions
    assert_eq!(
        state.nodes.len(),
        16,
        "Expected 16 nodes in UtilityShowcase, got {}",
        state.nodes.len()
    );
    assert_eq!(
        state.wires.len(),
        17,
        "Expected 17 wires in UtilityShowcase, got {}",
        state.wires.len()
    );

    // Verify all expected module types
    let module_names: Vec<&str> = state
        .nodes
        .values()
        .map(|n| n.state.module_name())
        .collect();

    let expected_modules = [
        "Universal Sequencer",
        "Note to Freq",
        "Oscillator",
        "Mult",
        "Metering",
        "Oversample",
        "DiskWriter",
        "Output",
        "VoiceCombiner",
        "Tuning",
        "CV Out",
        "SamplingRecorder",
        "Mixer",
        "Visualizer",
    ];

    for expected in &expected_modules {
        assert!(
            module_names.contains(expected),
            "UtilityShowcase missing expected module: {expected}"
        );
    }

    // Verify we have two Oscillators with different waveforms
    let oscillator_count = module_names
        .iter()
        .filter(|&&name| name == "Oscillator")
        .count();
    assert_eq!(
        oscillator_count, 2,
        "UtilityShowcase should have 2 Oscillators, got {oscillator_count}"
    );

    // Validate structural integrity
    if let Err(error) = validate_preset_state(&state, &registry) {
        panic!("UtilityShowcase failed structural validation: {error}");
    }

    // Verify utility module-specific parameters
    let mut found_four_way_mult = false;
    for node_data in state.nodes.values() {
        let m_name = node_data.state.module_name();
        match m_name {
            "Mult" => {
                if let Some(audio_engine::graph::DataValue::Control(count)) =
                    node_data.state.get_parameter("output_count")
                {
                    assert!(
                        count >= 2.0,
                        "Mult output_count should be >= 2, got {count}"
                    );
                    if (count - 4.0).abs() < 0.01 {
                        found_four_way_mult = true;
                    }
                }
            }
            "VoiceCombiner" => {
                if let Some(audio_engine::graph::DataValue::Control(input_count)) =
                    node_data.state.get_parameter("input_count")
                {
                    assert!(
                        (input_count - 8.0).abs() < 0.01,
                        "VoiceCombiner input_count should be 8, got {input_count}"
                    );
                }
                if let Some(audio_engine::graph::DataValue::Control(stereo_width)) =
                    node_data.state.get_parameter("stereo_width")
                {
                    assert!(
                        stereo_width.abs() < 0.01,
                        "VoiceCombiner stereo_width should be 0, got {stereo_width}"
                    );
                }
            }
            "Tuning" => {
                if let Some(audio_engine::graph::DataValue::Control(range)) =
                    node_data.state.get_parameter("pitch_bend_range_semitones")
                {
                    assert!(
                        (range - 48.0).abs() < 0.01,
                        "Tuning pitch_bend_range_semitones should be 48, got {range}"
                    );
                }
            }
            "DiskWriter" => {
                if let Some(audio_engine::graph::DataValue::Control(record)) =
                    node_data.state.get_parameter("record")
                {
                    assert!(
                        record.abs() < 0.01,
                        "DiskWriter record should be 0.0, got {record}"
                    );
                }
            }
            "CV Out" => {
                if let Some(audio_engine::graph::DataValue::Control(base_freq)) =
                    node_data.state.get_parameter("base_frequency")
                {
                    assert!(
                        (base_freq - 440.0).abs() < 0.01,
                        "CV Out base_frequency should be 440, got {base_freq}"
                    );
                }
            }
            _ => {}
        }
    }
    assert!(
        found_four_way_mult,
        "UtilityShowcase should contain a 4-way Mult node"
    );
}

#[test]
fn test_utility_showcase_audio_fidelity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // SAFETY: Registering a known, completely safe type for metadata deserialization
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    let mut state = Preset::UtilityShowcase.build_state(&registry);

    if state.nodes.is_empty() {
        println!("Skipping state-only preset: UtilityShowcase");
        return;
    }

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(CHANNELS, SAMPLE_RATE).with_monitor(monitor_tx);

    // Check all modules are available
    for node_data in state.nodes.values() {
        let module_name = node_data.state.module_name();
        if registry.get(module_name).is_none() {
            println!("Skipping preset: module '{module_name}' not available");
            return;
        }
    }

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

    // 2. Propagate complex state
    for (id, node_data) in &state.nodes {
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::core::data_model::SequencerState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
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
                GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .expect("Failed to send SynthState");
        }
        if let Some(ps_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(ps_state.clone())),
            ))
            .expect("Failed to send PolySynthState");
        }
    }

    // 3. Set Master Output
    let master_node = state
        .nodes
        .iter()
        .find(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id);

    if let Some(master_id) = master_node {
        tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
            .expect("Failed to send SetMasterOutput");
    }

    // 4. Connect wires with port name fixups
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
        let Some(src_def) = node_defs.get(&wire.source_node) else {
            continue;
        };
        let Some(tgt_def) = node_defs.get(&wire.dest_node) else {
            continue;
        };

        let Some(output_port) = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
        else {
            continue;
        };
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

    // 5. Update Topology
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

            if node_location.contains_key(&src_id) && node_location.contains_key(&tgt_id) {
                let src_def = node_defs.get(&w.source_node)?;
                let tgt_def = node_defs.get(&w.dest_node)?;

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
        modulations: Vec::new(),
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

    // 6. MIDI Injection
    for (id, node_data) in &state.nodes {
        let m_name = node_data.state.module_name();
        let def = node_defs.get(id).expect("Node def not found");
        let is_midi_input = m_name == "Universal Sequencer";
        let has_midi_port = def
            .inputs
            .iter()
            .any(|p| p.name == "midi" || p.name == "events" || p.name == "in");

        if is_midi_input || has_midi_port {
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
            .expect("Failed to send MIDI event");
        }
    }

    // 7. Process audio
    let mut max_abs = 0.0f32;
    for _ in 0..PROCESS_BLOCKS {
        audio_state.process(&mut output, None, &rx);
        for &sample in &output {
            max_abs = max_abs.max(sample.abs());
        }
    }

    drop(audio_state);

    assert!(
        max_abs > 0.0,
        "UtilityShowcase preset produced silence (max amplitude: {max_abs})"
    );
}
