#[test]
fn test_ghost_sound_and_midi() {
    use audio_engine::graph::ExecutionUnit;
    use tonarack::{
        audio::{
            backend::{AudioCommand, AudioThreadState, RenderWire},
            graph::{GraphNode, NodeId, ParameterSmoother},
        },
        core::data_model::{MidiEvent, TimedMidiEvent},
        modules::{midi_input::MidiInputNode, oscillator::OscillatorNode},
    };
    use uuid::Uuid; // Needed for NodeId

    let (cmd_sender, cmd_receiver) = crossbeam_channel::unbounded();
    // AudioThreadState::new(channels, sample_rate)
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    // 1. Setup Nodes and Definitions
    let id1 = NodeId(Uuid::new_v4());
    let id2 = NodeId(Uuid::new_v4());
    let id3 = NodeId(Uuid::new_v4());
    let osc = OscillatorNode {
        freq: 0.0,
        freq_smoother: ParameterSmoother::new(0.0),
        ..Default::default()
    };
    let master = tonarack::modules::amplifier::AmplifierNode::default();
    let midi_node = MidiInputNode::default();

    let mut definitions = audio_engine::hashbrown::HashMap::new();
    definitions.insert(id1.into(), osc.definition());
    definitions.insert(id2.into(), master.definition());
    definitions.insert(id3.into(), midi_node.definition());

    cmd_sender
        .send(AudioCommand::SpawnNode(id1.into(), Box::new(osc)))
        .unwrap();
    cmd_sender
        .send(AudioCommand::SpawnNode(id2.into(), Box::new(master)))
        .unwrap();

    cmd_sender
        .send(AudioCommand::SetMasterOutput(Some(id2.into())))
        .unwrap();

    let wires = vec![RenderWire {
        source: id1.into(),
        source_port: 0,
        target: id2.into(),
        target_port: 0,
        feedback: false,
    }];
    let execution_order = vec![
        vec![ExecutionUnit::Node(id1.into())],
        vec![ExecutionUnit::Node(id2.into())],
    ];
    cmd_sender
        .send(AudioCommand::UpdateTopology {
            wires,
            execution_order,
            definitions: definitions.into_iter().collect(),
            modulations: std::vec::Vec::new(),
        })
        .unwrap();

    // Process a block
    let mut output = vec![0.0f32; 256]; // 128 frames * 2 channels
    // process() consumes commands
    state.process(&mut output, None, &cmd_receiver);

    // Check if output is non-zero (Oscillator default 440Hz -> 0.0Hz)
    let mut has_signal = false;
    for s in &output {
        if (*s).abs() > 0.001 {
            has_signal = true;
            break;
        }
    }
    // We expect NO signal now!
    assert!(
        !has_signal,
        "Oscillator should be silent by default (0.0 Hz) when unconnected"
    );

    cmd_sender
        .send(AudioCommand::SpawnNode(id3.into(), Box::new(midi_node)))
        .unwrap();

    // Inject MIDI
    let events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];
    cmd_sender
        .send(AudioCommand::InjectMidi(id3.into(), events))
        .unwrap();
}
