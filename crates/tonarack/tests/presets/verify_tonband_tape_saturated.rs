use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io::Write,
};

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{DataValue, GraphMessage, NodeId as EngineNodeId},
};
use bevy::prelude::*;
use crossbeam_channel::unbounded;
use tonarack::{
    audio::graph::NodeId,
    core::{
        module::ModuleRegistry,
        state::{NodeData, NodeMetadata, TonaRackState, WireData},
    },
    ui::library::{Preset, validate_preset_state},
};

const ROW1: f32 = 100.0;
const ROW2: f32 = 400.0;
const ROW3: f32 = 700.0;
const COL_STEP: f32 = 220.0;
const MIX_X: f32 = 50.0 + COL_STEP * 5.0;
const PRESETS_DIR: &str = "assets/presets";
const PRESET_FILE: &str = "assets/presets/tonband_tape_saturated.json";

fn add_node(
    state: &mut TonaRackState,
    registry: &ModuleRegistry,
    name: &str,
    pos: Vec2,
    id_override: Option<NodeId>,
) -> NodeId {
    if let Some(module) = registry.get(name) {
        // NOLINT: None means "assign a fresh NodeId"; NodeId::default() mints a new random UUID (Uuid::new_v4), so absence is intentional, not an error.
        let id = id_override.unwrap_or_default();
        state.nodes.insert(
            id.0,
            NodeData {
                name: None,
                group_id: None,
                state: module.default_state(),
                position: pos,
                metadata: NodeMetadata::new(),
            },
        );
        id
    } else {
        panic!("Module {name} not found in registry");
    }
}

fn add_wire(
    state: &mut TonaRackState,
    src: NodeId,
    src_port: &str,
    dst: NodeId,
    dst_port: &str,
    color: Color,
) {
    state.wires.push(WireData {
        source_node: src.0,
        source_port: src_port.to_string(),
        dest_node: dst.0,
        dest_port: dst_port.to_string(),
        color: LinearRgba::from(color),
    });
}

fn create_registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    registry
}

fn generate_tonband_tape_saturated_json() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set");
    let workspace_root = std::path::Path::new(&manifest_dir)
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let abs_preset_file = workspace_root.join(PRESET_FILE);

    // Skip if the preset file already exists (committed to repo, properly formatted).
    if abs_preset_file.exists() {
        println!(
            "Preset file already exists at {}, skipping generation.",
            abs_preset_file.display()
        );
        return;
    }

    let registry = create_registry();
    let mut state = TonaRackState::new_default();
    let abs_presets_dir = workspace_root.join(PRESETS_DIR);
    std::fs::create_dir_all(&abs_presets_dir).expect("Failed to create presets directory");

    // --- NODES ---
    let id_seq = add_node(
        &mut state,
        &registry,
        "Universal Sequencer",
        Vec2::new(50.0, ROW1),
        None,
    );
    let id_drums = add_node(
        &mut state,
        &registry,
        "Drum Machine",
        Vec2::new(50.0 + COL_STEP, ROW1),
        None,
    );

    let id_poly_chords = add_node(
        &mut state,
        &registry,
        "Poly Synth",
        Vec2::new(50.0, ROW2),
        None,
    );
    let id_tape_chords = add_node(
        &mut state,
        &registry,
        "Tape Vibe",
        Vec2::new(50.0 + COL_STEP, ROW2),
        None,
    );

    let id_poly_lead = add_node(
        &mut state,
        &registry,
        "Poly Synth",
        Vec2::new(50.0, ROW3),
        None,
    );
    let id_tape_lead = add_node(
        &mut state,
        &registry,
        "Tape Vibe",
        Vec2::new(50.0 + COL_STEP, ROW3),
        None,
    );
    let id_chorus = add_node(
        &mut state,
        &registry,
        "ModEffect",
        Vec2::new(50.0 + COL_STEP * 2.0, ROW3),
        None,
    );
    let id_reverb = add_node(
        &mut state,
        &registry,
        "Reverb",
        Vec2::new(50.0 + COL_STEP * 3.0, ROW3),
        None,
    );

    let id_mixer = add_node(&mut state, &registry, "Mixer", Vec2::new(MIX_X, ROW2), None);
    let id_tape_master = add_node(
        &mut state,
        &registry,
        "Tape Vibe",
        Vec2::new(MIX_X + COL_STEP, ROW2),
        None,
    );
    let id_comp = add_node(
        &mut state,
        &registry,
        "Compressor",
        Vec2::new(MIX_X + COL_STEP * 2.0, ROW2),
        None,
    );
    let id_limiter = add_node(
        &mut state,
        &registry,
        "Limiter",
        Vec2::new(MIX_X + COL_STEP * 3.0, ROW2),
        None,
    );
    let id_vis = add_node(
        &mut state,
        &registry,
        "Visualizer",
        Vec2::new(MIX_X + COL_STEP * 4.0, ROW2),
        None,
    );
    let id_out = add_node(
        &mut state,
        &registry,
        "Output",
        Vec2::new(MIX_X + COL_STEP * 5.0, ROW2),
        None,
    );

    // --- PARAMETERS ---
    if let Some(s) = state.nodes.get_mut(&id_tape_chords.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<audio_engine::modules::tape_effect::TapeEffectState>()
    }) {
        s.drive = 2.5;
        s.wow_depth = 0.05;
        s.flutter_depth = 0.02;
        s.mix = 0.8;
    }

    if let Some(s) = state.nodes.get_mut(&id_tape_lead.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<audio_engine::modules::tape_effect::TapeEffectState>()
    }) {
        s.drive = 2.0;
        s.wow_depth = 0.03;
        s.flutter_depth = 0.015;
        s.mix = 0.7;
    }

    if let Some(s) = state.nodes.get_mut(&id_tape_master.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<audio_engine::modules::tape_effect::TapeEffectState>()
    }) {
        s.drive = 1.5;
        s.wow_depth = 0.01;
        s.flutter_depth = 0.005;
        s.mix = 0.5;
    }

    if let Some(s) = state.nodes.get_mut(&id_chorus.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<tonarack::modules::mod_effect::ModEffectState>()
    }) {
        s.depth = 0.6;
        s.rate = 1.5;
        s.mix = 0.4;
    }

    if let Some(s) = state.nodes.get_mut(&id_reverb.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<tonarack::modules::reverb::ReverbState>()
    }) {
        s.decay = 0.8;
        s.mix = 0.35;
    }

    if let Some(s) = state.nodes.get_mut(&id_poly_chords.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<tonarack::modules::poly_synth::PolySynthState>()
    }) {
        s.channel_map[0] = Some(tonarack::modules::poly_synth::PolySynthPatch::Pad);
    }

    if let Some(s) = state.nodes.get_mut(&id_poly_lead.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<tonarack::modules::poly_synth::PolySynthState>()
    }) {
        s.channel_map[0] = Some(tonarack::modules::poly_synth::PolySynthPatch::Saw);
    }

    if let Some(s) = state.nodes.get_mut(&id_seq.0).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<tonarack::core::data_model::SequencerState>()
    }) {
        let tracks = &mut s.sequencer_data.tracks;

        if let Some(track) = tracks.get_mut(0) {
            for i in (0..16).step_by(4) {
                track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                    step: i as f32,
                    note: 36,
                    note_index: 36,
                    duration: 0.1,
                    velocity: 0.9,
                    ..Default::default()
                });
            }
        }

        if let Some(track) = tracks.get_mut(2) {
            for i in (2..16).step_by(4) {
                track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                    step: i as f32,
                    note: 42,
                    note_index: 42,
                    duration: 0.1,
                    velocity: 0.7,
                    ..Default::default()
                });
            }
        }

        if let Some(track) = tracks.get_mut(1) {
            track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                step: 4.0,
                note: 38,
                note_index: 38,
                duration: 0.1,
                velocity: 0.9,
                ..Default::default()
            });
            track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                step: 12.0,
                note: 38,
                note_index: 38,
                duration: 0.1,
                velocity: 0.9,
                ..Default::default()
            });
        }

        if let Some(track) = tracks.get_mut(8) {
            let notes = [48, 52, 55, 59];
            for &note in &notes {
                track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                    step: 0.0,
                    note: note as u8,
                    note_index: note,
                    duration: 4.0,
                    velocity: 0.75,
                    ..Default::default()
                });
            }
        }

        if let Some(track) = tracks.get_mut(9) {
            let lead_notes = [(0.0, 72), (2.0, 74), (4.0, 76), (6.0, 79)];
            for (step, note) in lead_notes {
                track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                    step,
                    note: note as u8,
                    note_index: note,
                    duration: 1.5,
                    velocity: 0.8,
                    ..Default::default()
                });
            }
        }
    }

    // --- WIRING ---
    let red = Color::srgb(1.0, 0.3, 0.3);
    let green = Color::srgb(0.3, 1.0, 0.3);

    for i in 0..3 {
        add_wire(
            &mut state,
            id_seq,
            &format!("midi_drums_{i}"),
            id_drums,
            "midi",
            red,
        );
    }

    add_wire(&mut state, id_drums, "out", id_mixer, "in0", green);

    // Chords path
    add_wire(
        &mut state,
        id_seq,
        "midi_synth_0",
        id_poly_chords,
        "in",
        red,
    );
    add_wire(
        &mut state,
        id_poly_chords,
        "out",
        id_tape_chords,
        "in",
        green,
    );
    add_wire(&mut state, id_tape_chords, "out", id_mixer, "in1", green);

    // Lead path
    add_wire(&mut state, id_seq, "midi_synth_1", id_poly_lead, "in", red);
    add_wire(&mut state, id_poly_lead, "out", id_tape_lead, "in", green);
    add_wire(&mut state, id_tape_lead, "out", id_chorus, "in", green);
    add_wire(&mut state, id_chorus, "out", id_reverb, "in", green);
    add_wire(&mut state, id_reverb, "out", id_mixer, "in2", green);

    // Master path
    add_wire(&mut state, id_mixer, "out", id_tape_master, "in", green);
    add_wire(
        &mut state,
        id_tape_master,
        "out",
        id_comp,
        "in_signal",
        green,
    );
    add_wire(&mut state, id_comp, "out", id_limiter, "in", green);
    add_wire(&mut state, id_limiter, "out", id_vis, "in", green);
    add_wire(&mut state, id_vis, "out", id_out, "in", green);

    // --- EXPORT ---
    let json = serde_json::to_string_pretty(&state).expect("Failed to serialize state to JSON");
    let mut file = File::create(&abs_preset_file).expect("Failed to create preset JSON file");
    file.write_all(json.as_bytes())
        .expect("Failed to write preset JSON");
    println!("Successfully generated Tonband Tape Saturated preset at {PRESET_FILE}");
}

fn verify_preset_structure() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let preset = Preset::TonbandTapeSaturated;
    let state = preset.build_state(&registry);
    assert!(
        !state.nodes.is_empty(),
        "TonbandTapeSaturated preset nodes should not be empty"
    );

    match validate_preset_state(&state, &registry) {
        Ok(()) => println!("TonbandTapeSaturated basic validation OK"),
        Err(e) => panic!("TonbandTapeSaturated failed basic validation: {e}"),
    }

    let has_visualizer = state
        .nodes
        .values()
        .any(|n| n.state.module_name() == "Visualizer");
    let has_output = state
        .nodes
        .values()
        .any(|n| n.state.module_name() == "Output");

    assert!(
        has_visualizer,
        "TonbandTapeSaturated is missing a Visualizer node"
    );
    assert!(has_output, "TonbandTapeSaturated is missing an Output node");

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
        assert!(
            reachable_to_output.contains(id),
            "TonbandTapeSaturated has an isolated node: {} (ID: {:?})",
            node.state.module_name(),
            id
        );
    }
    println!("TonbandTapeSaturated full structural verification passed");
}

fn verify_preset_audio_production() {
    const MAX_BLOCKS: usize = 500;

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let preset = Preset::TonbandTapeSaturated;
    let state = preset.build_state(&registry);

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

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
            .expect("Failed to send SpawnNode command");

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
            .expect("Failed to send SequencerState custom message");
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
            .expect("Failed to send PolySynthState custom message");
        }
    }

    let master_node = state
        .nodes
        .iter()
        .find(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id);

    if let Some(master_id) = master_node {
        tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
            .expect("Failed to send SetMasterOutput command");
    }

    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let src_def = node_defs
            .get(&wire.source_node)
            .expect("Source node definition not found");
        let tgt_def = node_defs
            .get(&wire.dest_node)
            .expect("Target node definition not found");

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
        .filter_map(|w| {
            let src_id = EngineNodeId(w.source_node);
            let tgt_id = EngineNodeId(w.dest_node);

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

    tx.send(AudioCommand::UpdateTopology {
        wires: render_wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: node_defs
            .iter()
            .map(|(id, def)| (EngineNodeId(*id), def.clone()))
            .collect(),
        modulations: std::vec::Vec::new(),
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
                    note: 48,
                    velocity: 1.0,
                },
            };
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::MidiEvent(vec![note_on]),
            ))
            .expect("Failed to send MidiEvent message");
        }
    }

    let mut output = vec![0.0; 1024];

    for _ in 0..10 {
        audio_state.process(&mut output, None, &rx);
    }

    let mut max_abs = 0.0f32;

    for _ in 0..MAX_BLOCKS {
        audio_state.process(&mut output, None, &rx);
        for &s in &output {
            max_abs = max_abs.max(s.abs());
        }
    }

    // Explicitly drop the audio state to ensure worker threads are cleaned up
    // while TLS (tracing subscriber) is still alive.
    drop(audio_state);

    println!("TonbandTapeSaturated max amplitude: {max_abs}");
    assert!(max_abs > 0.0, "TonbandTapeSaturated produced no audio");
}

#[test]
fn test_tonband_tape_saturated_preset_e2e() {
    generate_tonband_tape_saturated_json();
    verify_preset_structure();
    verify_preset_audio_production();
}
