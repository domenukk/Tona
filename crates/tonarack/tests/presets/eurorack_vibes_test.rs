use std::collections::{HashMap, HashSet, VecDeque};

use audio_engine::offline_renderer::OfflineRenderContext;
use tonarack::{
    audio::persistence::{extract_export_data, rehydrate_graph_from_export_data},
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::library::{Preset, validate_preset_state},
};

const SAMPLE_RATE: f64 = 44100.0;
const CHANNELS: usize = 2;
const PLAYBACK_THRESHOLD: f32 = 0.0001;
const CLIPPING_THRESHOLD: f32 = 2.0;
const RENDER_TIME_WARMUP: f64 = 0.1;
const RENDER_TIME_PLAYBACK: f64 = 2.0;
const MIDI_NOTE_C3: u8 = 48;
const MIDI_VELOCITY: f32 = 0.8;
const MIDI_CHANNEL: u8 = 0;

#[test]
fn test_eurorack_vibes_preset() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let preset = Preset::EurorackVibes;
    let state = preset.build_state(&registry);

    assert!(
        !state.nodes.is_empty(),
        "EurorackVibes preset should contain nodes"
    );

    println!("Validating basic structure...");
    validate_basic_structure(&state, &registry);

    println!("Validating graph connectivity...");
    validate_graph_connectivity(&state);

    println!("Validating audio fidelity...");
    validate_audio_fidelity(preset, &registry);
}

fn validate_basic_structure(state: &TonaRackState, registry: &ModuleRegistry) {
    match validate_preset_state(state, registry) {
        Ok(()) => println!("Basic preset validation passed successfully."),
        Err(err) => panic!("EurorackVibes failed basic validation: {err}"),
    }

    let has_visualizer = state
        .nodes
        .values()
        .any(|node| node.state.module_name() == "Visualizer");
    let has_output = state
        .nodes
        .values()
        .any(|node| node.state.module_name() == "Output");

    assert!(
        has_visualizer,
        "EurorackVibes preset is missing a 'Visualizer' node"
    );
    assert!(
        has_output,
        "EurorackVibes preset is missing an 'Output' node"
    );
}

fn validate_graph_connectivity(state: &TonaRackState) {
    let mut adj = HashMap::new();
    let mut rev_adj = HashMap::new();

    for wire in &state.wires {
        adj.entry(wire.source_node)
            .or_insert_with(Vec::new)
            .push(wire.dest_node);
        rev_adj
            .entry(wire.dest_node)
            .or_insert_with(Vec::new)
            .push(wire.source_node);
    }

    let output_node_ids: Vec<_> = state
        .nodes
        .iter()
        .filter(|(_, node)| node.state.module_name() == "Output")
        .map(|(id, _)| *id)
        .collect();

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
        if module_name == "SamplingRecorder" || module_name == "DiskWriter" {
            continue;
        }

        assert!(
            reachable_to_output.contains(id),
            "EurorackVibes has an isolated node: {module_name} (ID: {id}). All nodes must connect to Output."
        );

        let mut wire_count = 0;
        for wire in &state.wires {
            if wire.source_node == *id || wire.dest_node == *id {
                wire_count += 1;
            }
        }
        assert!(
            wire_count != 0,
            "EurorackVibes has a completely unconnected node: {module_name} (ID: {id})."
        );
    }

    // Check that Output is preceded by Visualizer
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

        assert!(
            found_viz,
            "EurorackVibes Output node is not preceded by a Visualizer"
        );
    }
}

fn validate_audio_fidelity(preset: Preset, registry: &ModuleRegistry) {
    let state = preset.build_state(registry);
    let mut context = OfflineRenderContext::new(SAMPLE_RATE, CHANNELS);
    context.state.transport.position = 0.0;
    context.state.transport.position_samples = 0;
    let sender = context.command_sender();

    let export_data = extract_export_data(&state, registry);
    let master_node = rehydrate_graph_from_export_data(&export_data, registry, &sender);

    sender
        .send(tonarack::audio::backend::AudioCommand::SetMasterOutput(
            master_node.map(|id| audio_engine::NodeId(id.0)),
        ))
        .expect("Failed to send SetMasterOutput command");

    for (uuid, node_data) in &state.nodes {
        macro_rules! try_send_state {
            ($t:ty) => {
                if let Some(node_state) = node_data.state.as_any().downcast_ref::<$t>() {
                    sender
                        .send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                            audio_engine::NodeId(*uuid),
                            audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                                node_state.clone(),
                            )),
                        ))
                        .expect("Failed to send custom node state");
                }
            };
        }

        try_send_state!(audio_engine::modules::mixer::MixerState);
        try_send_state!(audio_engine::data_model::SequencerState);
        try_send_state!(audio_engine::modules::drum_machine::DrumMachineState);
        try_send_state!(audio_engine::data_model::SynthState);
        try_send_state!(audio_engine::modules::WavetableState);
        try_send_state!(audio_engine::modules::poly_synth::PolySynthState);
        try_send_state!(audio_engine::modules::sampler::SamplerState);
        try_send_state!(audio_engine::modules::live_looper::LiveLooperState);
    }

    let mut midi_input_node = None;
    for node in &export_data.nodes {
        if node.module_name == "Midi Input" || node.module_name == "Keyboard Input" {
            midi_input_node = Some(audio_engine::NodeId(node.uuid));
            break;
        }
    }

    if midi_input_node.is_none() {
        for node in &export_data.nodes {
            if matches!(
                node.module_name.as_str(),
                "Poly Synth" | "Synth" | "Sampler" | "Drum Machine"
            ) {
                midi_input_node = Some(audio_engine::NodeId(node.uuid));
                break;
            }
        }
    }

    context.render(RENDER_TIME_WARMUP, |_| {});

    context.state.transport.playing = true;

    if let Some(midi_id) = midi_input_node {
        let note_on = audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOn {
                channel: MIDI_CHANNEL,
                note: MIDI_NOTE_C3,
                velocity: MIDI_VELOCITY,
            },
        };
        sender
            .send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                midi_id,
                audio_engine::graph::GraphMessage::MidiEvent(vec![note_on]),
            ))
            .expect("Failed to send NoteOn MIDI event");
    }

    let playback_samples = context.render(RENDER_TIME_PLAYBACK, |_| {});

    let mut max_playback_val = 0.0f32;
    for &sample in &playback_samples {
        assert!(
            sample.is_finite(),
            "NaN or Infinity found during playback test of EurorackVibes"
        );
        max_playback_val = max_playback_val.max(sample.abs());
    }

    assert!(
        max_playback_val < CLIPPING_THRESHOLD,
        "EurorackVibes is clipping excessively! Max val: {max_playback_val}"
    );

    assert!(
        max_playback_val > PLAYBACK_THRESHOLD,
        "EurorackVibes did not produce sufficient audio during playback! Max val: {max_playback_val}"
    );

    println!("EurorackVibes audio fidelity validation passed. Max amplitude: {max_playback_val}");
}
