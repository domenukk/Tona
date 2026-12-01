use std::collections::HashMap;

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{DataValue, GraphMessage, NodeId as EngineNodeId},
};
use crossbeam_channel::unbounded;
use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

const SAMPLE_RATE: f64 = 44100.0;
const CHANNELS: usize = 2;
const WARMUP_BLOCKS: usize = 10;
const PROCESS_BLOCKS: usize = 500;
const BUFFER_SIZE: usize = 1024;
const MIDI_NOTE: u8 = 48;
const MIDI_VELOCITY: f32 = 1.0;

#[test]
fn test_audit_showcase_validity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // SAFETY: Registering a known, completely safe type for metadata polymorphic deserialization testing
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    let state = Preset::AuditShowcase.build_state(&registry);

    if state.nodes.is_empty() {
        println!("Skipping state-only preset: AuditShowcase");
        return;
    }

    verify_structure_and_ports(&state, &registry);
    verify_audio_production(&state, &registry);
}

fn verify_structure_and_ports(
    state: &tonarack::core::state::TonaRackState,
    registry: &ModuleRegistry,
) {
    assert_eq!(
        state.nodes.len(),
        7,
        "Expected exactly 7 nodes in AuditShowcase"
    );
    assert_eq!(
        state.wires.len(),
        6,
        "Expected exactly 6 wires in AuditShowcase"
    );

    // Validate preset structural integrity
    if let Err(error) = tonarack::ui::library::validate_preset_state(state, registry) {
        panic!("AuditShowcase failed structural validation: {error}");
    }
}

fn verify_audio_production(
    state: &tonarack::core::state::TonaRackState,
    registry: &ModuleRegistry,
) {
    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(CHANNELS, SAMPLE_RATE).with_monitor(monitor_tx);

    let mut node_defs = HashMap::new();

    // 1. Spawn all nodes
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let module = registry
            .get(module_name)
            .unwrap_or_else(|| panic!("Unknown module: {module_name}"));
        let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
        let def = dsp_node.definition();
        node_defs.insert(*id, def);

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .expect("Failed to send SpawnNode command");

        // NOLINT: node states always serialize to a JSON object; the non-object/Err arm has no parameter keys to enumerate, so skipping it is the correct no-op.
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
            for (key, _) in map {
                if let Some(DataValue::Control(param_val)) = node_data.state.get_parameter(&key) {
                    tx.send(AudioCommand::UpdateParam(
                        EngineNodeId(*id),
                        key.clone().into(),
                        param_val,
                    ))
                    .expect("Failed to send UpdateParam command");
                }
            }
        }
    }

    // 2. Propagate complex state (Universal Sequencer)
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
            .expect("Failed to prime Universal Sequencer state");
        }
    }

    // 3. Set Master Output
    let master_node = state
        .nodes
        .iter()
        .find(|(_, node)| node.state.module_name() == "Output")
        .map(|(id, _)| *id);

    if let Some(master_id) = master_node {
        tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
            .expect("Failed to set master output");
    }

    // 4. Connect wires
    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let src_def = node_defs
            .get(&wire.source_node)
            .unwrap_or_else(|| panic!("Source node {} not found", wire.source_node));
        let tgt_def = node_defs
            .get(&wire.dest_node)
            .unwrap_or_else(|| panic!("Dest node {} not found", wire.dest_node));

        let output_port = src_def
            .outputs
            .iter()
            .position(|port| port.name == wire.source_port)
            .unwrap_or_else(|| {
                panic!(
                    "Output port '{}' not found on node {}",
                    wire.source_port, wire.source_node
                )
            });
        let input_port = tgt_def
            .inputs
            .iter()
            .position(|port| port.name == wire.dest_port)
            .unwrap_or_else(|| {
                panic!(
                    "Input port '{}' not found on node {}",
                    wire.dest_port, wire.dest_node
                )
            });

        engine_wires.push(audio_engine::graph::Wire {
            output_node: EngineNodeId(wire.source_node),
            output_port,
            input_node: EngineNodeId(wire.dest_node),
            input_port,
        });
    }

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
        .filter_map(|wire| {
            let src_id = EngineNodeId(wire.source_node);
            let tgt_id = EngineNodeId(wire.dest_node);

            if node_location.contains_key(&src_id) && node_location.contains_key(&tgt_id) {
                let src_def = node_defs
                    .get(&wire.source_node)
                    .expect("Source def missing");
                let tgt_def = node_defs.get(&wire.dest_node).expect("Target def missing");

                let output_port = src_def
                    .outputs
                    .iter()
                    .position(|port| port.name == wire.source_port)
                    .expect("Output port missing");
                let input_port = tgt_def
                    .inputs
                    .iter()
                    .position(|port| port.name == wire.dest_port)
                    .expect("Input port missing");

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
    .expect("Failed to send UpdateTopology command");

    tx.send(AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
            ..Default::default()
        },
    ))
    .expect("Failed to send UpdateTransport command");

    let mut output = vec![0.0; BUFFER_SIZE];

    for _ in 0..WARMUP_BLOCKS {
        audio_state.process(&mut output, None, &rx);
    }

    // 5. MIDI Injection
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let def = node_defs.get(id).expect("Node def missing");
        let is_midi_input = module_name == "Universal Sequencer";
        let has_midi_port = def
            .inputs
            .iter()
            .any(|port| port.name == "midi" || port.name == "events" || port.name == "in");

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

    // 6. Process audio
    let mut max_abs = 0.0f32;
    for _ in 0..PROCESS_BLOCKS {
        audio_state.process(&mut output, None, &rx);
        for &sample in &output {
            max_abs = max_abs.max(sample.abs());
        }
    }

    // Explicitly drop the audio state to ensure worker threads are cleaned up
    // while TLS (tracing subscriber) is still alive.
    drop(audio_state);

    assert!(
        max_abs > 0.0,
        "AuditShowcase preset produced silence (max amplitude: {max_abs})"
    );
}
