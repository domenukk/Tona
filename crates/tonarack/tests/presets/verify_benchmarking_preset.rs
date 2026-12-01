use std::collections::HashMap;

use audio_engine::{
    AudioCommand, AudioThreadState,
    commands::RenderWire,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphMessage, NodeId as EngineNodeId, Transport, Wire},
    scheduler::GraphScheduler,
};
use crossbeam_channel::unbounded;
use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

const SAMPLE_RATE: f64 = 44100.0;
const CHANNELS: usize = 2;
const WARMUP_BLOCKS: usize = 10;
const MAX_TEST_BLOCKS: usize = 500;
const MIDI_NOTE: u8 = 48;
const MIDI_VELOCITY: f32 = 1.0;
const BUFFER_SIZE: usize = 1024;

#[test]
fn test_benchmarking_preset_validity_and_audio() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // SAFETY: Registering a known, completely safe type for metadata polymorphic deserialization testing
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    let preset = Preset::Benchmarking;
    println!("Testing validity and audio production for preset: {preset:?}");

    let state = preset.build_state(&registry);
    assert!(
        !state.nodes.is_empty(),
        "Benchmarking preset state should not be empty"
    );

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(CHANNELS, SAMPLE_RATE).with_monitor(monitor_tx);

    // 1. Spawn all nodes and verify required ports
    let mut node_defs = HashMap::new();
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let module = registry
            .get(module_name)
            .unwrap_or_else(|| panic!("Unknown module in Benchmarking preset: {module_name}"));
        let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
        let def = dsp_node.definition();
        node_defs.insert(*id, def);
        println!("  Spawned node: {id} ({module_name})");

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .expect("Failed to send SpawnNode command");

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
                    .expect("Failed to send UpdateParam command");
                }
            }
        }
    }

    // Verify required port fulfillment, port-group connectivity, and reachability
    if let Err(err) = tonarack::ui::library::validate_preset_state(&state, &registry) {
        panic!("Benchmarking preset failed structural validation: {err}");
    }

    // 1.5 Propagate complex state
    for (id, node_data) in &state.nodes {
        if let Some(ps_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            println!("  Priming Poly Synth with state");
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(ps_state.clone())),
            ))
            .expect("Failed to send Custom PolySynthState message");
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
            .expect("Failed to send SetMasterOutput command");
    } else {
        panic!("No Output node found in Benchmarking preset");
    }

    // 3. Connect wires
    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let src_def = node_defs
            .get(&wire.source_node)
            .expect("Source node not found in node_defs");
        let tgt_def = node_defs
            .get(&wire.dest_node)
            .expect("Dest node not found in node_defs");

        let output_port = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
            .unwrap_or_else(|| {
                panic!(
                    "Output port '{}' not found on node {} ({:?})",
                    wire.source_port, wire.source_node, src_def
                )
            });
        let input_port = tgt_def
            .inputs
            .iter()
            .position(|p| p.name == wire.dest_port)
            .unwrap_or_else(|| {
                panic!(
                    "Input port '{}' not found on node {} ({:?})",
                    wire.dest_port, wire.dest_node, tgt_def
                )
            });

        engine_wires.push(Wire {
            output_node: EngineNodeId(wire.source_node),
            output_port,
            input_node: EngineNodeId(wire.dest_node),
            input_port,
        });
    }

    // 4. Update Topology (scheduler logic)
    let mut scheduler = GraphScheduler::default();
    let engine_node_ids: Vec<EngineNodeId> =
        state.nodes.keys().map(|&id| EngineNodeId(id)).collect();
    scheduler.analyze_graph(&engine_node_ids, &engine_wires);

    let node_location = GraphScheduler::build_node_location_map(&scheduler.execution_order);

    let render_wires: Vec<_> = state
        .wires
        .iter()
        .filter_map(|w| {
            let src_id = EngineNodeId(w.source_node);
            let tgt_id = EngineNodeId(w.dest_node);

            if node_location.contains_key(&src_id) && node_location.contains_key(&tgt_id) {
                let src_def = node_defs.get(&w.source_node).expect("Source node missing");
                let tgt_def = node_defs.get(&w.dest_node).expect("Dest node missing");

                let output_port = src_def
                    .outputs
                    .iter()
                    .position(|p| p.name == w.source_port)
                    .expect("Source port missing");
                let input_port = tgt_def
                    .inputs
                    .iter()
                    .position(|p| p.name == w.dest_port)
                    .expect("Dest port missing");

                Some(RenderWire {
                    source: src_id,
                    source_port: output_port,
                    target: tgt_id,
                    target_port: input_port,
                    feedback: GraphScheduler::is_feedback_wire_with_map(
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
    .expect("Failed to send UpdateTopology command");

    tx.send(AudioCommand::UpdateTransport(Transport {
        playing: true,
        bpm: 120.0,
        time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
        ..Default::default()
    }))
    .expect("Failed to send UpdateTransport command");

    let mut output = vec![0.0; BUFFER_SIZE];

    // Warm up and process commands
    for _ in 0..WARMUP_BLOCKS {
        audio_state.process(&mut output, None, &rx);
    }

    // 5. MIDI Injection
    for (id, node_data) in &state.nodes {
        let m_name = node_data.state.module_name();
        let def = node_defs.get(id).expect("Node def missing");
        let is_midi_input = m_name == "Midi Input";
        let has_midi_port = def
            .inputs
            .iter()
            .any(|p| p.name == "midi" || p.name == "events" || p.name == "in");
        let is_synth = m_name == "Poly Synth";

        if is_midi_input || has_midi_port || is_synth {
            let note_on = TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: MIDI_NOTE,
                    velocity: MIDI_VELOCITY,
                },
            };

            println!("DEBUG: Sending GraphMessage::MidiEvent to {m_name} ({id})");
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::MidiEvent(vec![note_on]),
            ))
            .expect("Failed to send MidiEvent message");
        }
    }

    // 6. Process audio and verify amplitude
    let mut max_abs = 0.0f32;
    for _ in 0..MAX_TEST_BLOCKS {
        audio_state.process(&mut output, None, &rx);
        for &s in &output {
            max_abs = max_abs.max(s.abs());
        }
    }

    println!("  Max amplitude observed: {max_abs}");
    assert!(
        max_abs > 0.0,
        "ERROR: Benchmarking preset produced no audio!"
    );

    // Verify no validation errors occurred in the engine.
    // Access errors before drop since it borrows audio_state.
    let errors = &audio_state.last_validation_errors;
    assert!(
        errors.is_empty(),
        "Benchmarking preset generated engine validation errors:\n{errors:#?}"
    );

    // Explicitly drop the audio state to ensure worker threads are cleaned up
    // while TLS (tracing subscriber) is still alive.
    drop(audio_state);

    println!("Benchmarking preset verification completed successfully!");
}
