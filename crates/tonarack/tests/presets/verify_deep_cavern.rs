use tonarack::{
    core::module::ModuleRegistry,
    ui::library::{Preset, validate_preset_state},
};

#[test]
fn verify_deep_cavern_preset_structure_and_audio() {
    // Set headless to avoid window creation
    // SAFETY: We strictly control test environment and don't spawn threads before this.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
    }

    let preset = Preset::DeepCavern;
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // 1. Verify State Structure & Connectivity
    let state = preset.build_state(&registry);
    assert!(
        !state.nodes.is_empty(),
        "DeepCavern state should not be empty"
    );
    assert!(
        !state.wires.is_empty(),
        "DeepCavern wires should not be empty"
    );

    // Check expected nodes exist
    let node_types: std::collections::HashSet<_> = state
        .nodes
        .values()
        .map(|n| n.state.module_name())
        .collect();

    assert!(
        node_types.contains("Midi Input") || node_types.contains("Universal Sequencer"),
        "Missing Midi Input or Universal Sequencer node"
    );
    assert!(node_types.contains("Poly Synth"), "Missing Poly Synth node");
    assert!(node_types.contains("Delay"), "Missing Delay node");
    assert!(node_types.contains("Reverb"), "Missing Reverb node");
    assert!(node_types.contains("Visualizer"), "Missing Visualizer node");
    assert!(node_types.contains("Output"), "Missing Output node");

    // Validate required ports and graph reachability
    match validate_preset_state(&state, &registry) {
        Ok(()) => println!("DeepCavern structural validation OK"),
        Err(e) => panic!("DeepCavern failed structural validation: {e}"),
    }

    // 2. Verify Audio Generation via offline engine (no Bevy app needed)
    println!("\n--- VERIFYING DEEP CAVERN AUDIO ---");
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let state = preset.build_state(&registry);

    let (tx, rx) = crossbeam_channel::unbounded::<tonarack::audio::backend::AudioCommand>();
    let (monitor_tx, _monitor_rx) = crossbeam_channel::unbounded();
    let mut audio_state = audio_engine::AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    let mut node_defs = std::collections::HashMap::new();
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let module = registry
            .get(module_name)
            .unwrap_or_else(|| panic!("Unknown module: {module_name}"));
        let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
        let def = dsp_node.definition();
        node_defs.insert(*id, def);

        tx.send(audio_engine::AudioCommand::SpawnNode(
            audio_engine::graph::NodeId(*id),
            dsp_node,
        ))
        .expect("Failed to send SpawnNode");

        // NOLINT: node states always serialize to a JSON object; the non-object/Err arm has no parameter keys to enumerate, so skipping it is the correct no-op.
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
            for (key, _) in map {
                if let Some(audio_engine::graph::DataValue::Control(f)) =
                    node_data.state.get_parameter(&key)
                {
                    tx.send(audio_engine::AudioCommand::UpdateParam(
                        audio_engine::graph::NodeId(*id),
                        key.clone().into(),
                        f,
                    ))
                    .expect("Failed to send UpdateParam");
                }
            }
        }

        // Send custom state messages for sequencers and synths
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::core::data_model::SequencerState>()
        {
            tx.send(audio_engine::AudioCommand::SendNodeMessage(
                audio_engine::graph::NodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
            ))
            .expect("Failed to send SequencerState");
        }
    }

    let master_node = state
        .nodes
        .iter()
        .find(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id);

    if let Some(master_id) = master_node {
        tx.send(audio_engine::AudioCommand::SetMasterOutput(Some(
            audio_engine::graph::NodeId(master_id),
        )))
        .expect("Failed to send SetMasterOutput");
    }

    // Build topology
    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let src_def = node_defs
            .get(&wire.source_node)
            .expect("Source node def not found");
        let tgt_def = node_defs
            .get(&wire.dest_node)
            .expect("Target node def not found");

        let output_port = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
            .expect("Output port not found");
        let input_port = tgt_def
            .inputs
            .iter()
            .position(|p| p.name == wire.dest_port)
            .expect("Input port not found");

        engine_wires.push(audio_engine::graph::Wire {
            output_node: audio_engine::graph::NodeId(wire.source_node),
            output_port,
            input_node: audio_engine::graph::NodeId(wire.dest_node),
            input_port,
        });
    }

    let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
    let engine_node_ids: Vec<audio_engine::graph::NodeId> = state
        .nodes
        .keys()
        .map(|&id| audio_engine::graph::NodeId(id))
        .collect();
    scheduler.analyze_graph(&engine_node_ids, &engine_wires);

    let node_location = audio_engine::scheduler::GraphScheduler::build_node_location_map(
        &scheduler.execution_order,
    );

    let render_wires: Vec<_> = state
        .wires
        .iter()
        .filter_map(|w| {
            let src_id = audio_engine::graph::NodeId(w.source_node);
            let tgt_id = audio_engine::graph::NodeId(w.dest_node);

            if node_location.contains_key(&src_id) && node_location.contains_key(&tgt_id) {
                let src_def = node_defs.get(&w.source_node).expect("Source def not found");
                let tgt_def = node_defs.get(&w.dest_node).expect("Target def not found");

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

    tx.send(audio_engine::AudioCommand::UpdateTopology {
        wires: render_wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: node_defs
            .iter()
            .map(|(id, def)| (audio_engine::graph::NodeId(*id), def.clone()))
            .collect(),
        modulations: Vec::new(),
    })
    .expect("Failed to send UpdateTopology");

    tx.send(audio_engine::AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
            ..Default::default()
        },
    ))
    .expect("Failed to send UpdateTransport");

    // Inject MIDI into the sequencer and synth nodes
    for (id, node_data) in &state.nodes {
        let m_name = node_data.state.module_name();
        if m_name == "Poly Synth"
            || m_name == "Universal Sequencer"
            || m_name == "Midi Input"
            || m_name == "Keyboard Input"
        {
            let note_on = audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 48,
                    velocity: 0.8,
                },
            };
            tx.send(audio_engine::AudioCommand::SendNodeMessage(
                audio_engine::graph::NodeId(*id),
                audio_engine::graph::GraphMessage::MidiEvent(vec![note_on]),
            ))
            .expect("Failed to send MidiEvent");
        }
    }

    // Process audio
    let mut output = vec![0.0; 1024];
    for _ in 0..10 {
        audio_state.process(&mut output, None, &rx);
    }

    let mut max_abs = 0.0f32;
    for _ in 0..2000 {
        audio_state.process(&mut output, None, &rx);
        for &s in &output {
            max_abs = max_abs.max(s.abs());
        }
        if max_abs > 0.0001 {
            break;
        }
    }

    // Explicitly drop the audio state before assertions to ensure worker
    // threads are cleaned up while TLS (tracing subscriber) is still alive.
    drop(audio_state);

    println!("DeepCavern max amplitude: {max_abs}");
    assert!(
        max_abs > 0.0001,
        "DeepCavern preset produced no audio (max amp: {max_abs})"
    );
}
