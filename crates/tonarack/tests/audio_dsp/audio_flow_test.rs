use audio_engine::graph::ExecutionUnit;
use bevy::prelude::*;
use crossbeam_channel::unbounded;
use tonarack::{
    audio::{
        backend::{AudioCommand, AudioThreadState, RenderWire},
        graph::{GraphNode, NodeId},
    },
    modules::{
        amplifier::AmplifierNode, envelope::EnvelopeNode, midi_input::MidiInputNode,
        midi_utilities::NoteToFrequencyNode, oscillator::OscillatorNode,
    },
};

#[test]
fn test_audio_signal_flow() {
    // 1. Setup Audio Thread State (Headless)
    let (mon_tx, _) = unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(mon_tx);
    let (tx, rx) = unbounded::<AudioCommand>();

    let id_midi = NodeId(uuid::Uuid::new_v4());
    let id_n2f = NodeId(uuid::Uuid::new_v4());
    let id_env = NodeId(uuid::Uuid::new_v4());
    let id_osc = NodeId(uuid::Uuid::new_v4());
    let id_gain = NodeId(uuid::Uuid::new_v4());

    // 2. Setup Nodes and Definitions
    let node_midi = MidiInputNode::default();
    let node_n2f = NoteToFrequencyNode::default();
    let node_env = EnvelopeNode::default();
    let node_osc = OscillatorNode::default();
    let node_gain = AmplifierNode::default();

    let mut definitions = audio_engine::hashbrown::HashMap::new();
    definitions.insert(id_midi.into(), node_midi.definition());
    definitions.insert(id_n2f.into(), node_n2f.definition());
    definitions.insert(id_env.into(), node_env.definition());
    definitions.insert(id_osc.into(), node_osc.definition());
    definitions.insert(id_gain.into(), node_gain.definition());

    // 2b. Spawn Nodes
    tx.send(AudioCommand::SpawnNode(id_midi.into(), Box::new(node_midi)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_n2f.into(), Box::new(node_n2f)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_env.into(), Box::new(node_env)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_osc.into(), Box::new(node_osc)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_gain.into(), Box::new(node_gain)))
        .unwrap();

    let execution_order = vec![
        vec![ExecutionUnit::Node(id_midi.into())],
        vec![ExecutionUnit::Node(id_env.into())],
        vec![ExecutionUnit::Node(id_gain.into())],
    ];

    let wires = vec![
        RenderWire {
            source: id_midi.into(),
            source_port: 1,
            target: id_env.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_env.into(),
            source_port: 0,
            target: id_gain.into(),
            target_port: 0,
            feedback: false,
        },
    ];

    tx.send(AudioCommand::UpdateTopology {
        wires,
        execution_order,
        definitions: definitions.into_iter().collect(),
        modulations: std::vec::Vec::new(),
    })
    .unwrap();

    tx.send(AudioCommand::SetMasterOutput(Some(id_gain.into())))
        .unwrap();

    // 4. Process Silence (Initial State)
    let buffer_size = 128; // Small buffer for testing
    let mut output: Vec<f32> = vec![0.0; buffer_size];

    // Process a few frames to settle
    for _ in 0..5 {
        state.process(&mut output, None, &rx);
    }

    let max_amp = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_amp < 0.0001, "Expected silence, got max amp {max_amp}");

    // 5. Inject MIDI Note On
    let note_on = tonarack::core::data_model::TimedMidiEvent {
        timing: 0,
        event: tonarack::core::data_model::MidiEvent::NoteOn {
            channel: 0,
            note: 60, // Middle C
            velocity: 1.0,
        },
    };

    tx.send(AudioCommand::InjectMidi(id_midi.into(), vec![note_on]))
        .unwrap();

    let mut signal_detected = false;
    for _ in 0..100 {
        state.process(&mut output, None, &rx);
        let max_amp = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        if max_amp > 0.01 {
            signal_detected = true;
            break;
        }
    }

    assert!(
        signal_detected,
        "Audio signal failed to start after Note On"
    );

    println!(
        "Audio signal detected! Max Amp: {}",
        output.iter().fold(0.0f32, |a, &b| a.max(b.abs()))
    );
}
