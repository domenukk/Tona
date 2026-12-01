use audio_engine::{
    graph::ExecutionUnit,
    modules::{
        ladder_filter::LadderFilterNode as FilterNode, midi_utilities::NoteToFrequencyNode,
        output::OutputNode, visualizer::VisualizerNode,
    },
};
use tonarack::{
    audio::{
        backend::{AudioCommand, AudioThreadState, RenderWire},
        graph::{GraphNode, NodeId},
    },
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::{
        amplifier::AmplifierNode, envelope::EnvelopeNode, midi_input::MidiInputNode,
        oscillator::OscillatorNode,
    },
};

#[test]
fn verify_audio_signal_chain() {
    let (mon_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(mon_tx);
    let (tx, rx) = crossbeam_channel::unbounded();
    let (vis_tx, _vis_rx) = rtrb::RingBuffer::new(2048);

    // 1. Spawn Nodes
    let id_midi = NodeId::default();
    let id_n2f = NodeId::default();
    let id_env = NodeId::default();
    let id_osc = NodeId::default();
    let id_filter = NodeId::default();
    let id_gain = NodeId::default();
    let id_vis = NodeId::default();
    let id_out = NodeId::default();

    // 1. Setup Nodes and Definitions
    let node_midi = MidiInputNode::default();
    let node_n2f = NoteToFrequencyNode::default();
    let node_env = EnvelopeNode::default();
    let node_osc = OscillatorNode::default();
    let node_filter = FilterNode::default();
    let node_gain = AmplifierNode::default();
    let node_vis = VisualizerNode::new(Some(vis_tx));
    let node_out = OutputNode::default();

    let definitions = vec![
        (id_midi.into(), node_midi.definition()),
        (id_n2f.into(), node_n2f.definition()),
        (id_env.into(), node_env.definition()),
        (id_osc.into(), node_osc.definition()),
        (id_filter.into(), node_filter.definition()),
        (id_gain.into(), node_gain.definition()),
        (id_vis.into(), node_vis.definition()),
        (id_out.into(), node_out.definition()),
    ];

    // 1b. Spawn Nodes
    let cmds = vec![
        AudioCommand::SpawnNode(id_midi.into(), Box::new(node_midi)),
        AudioCommand::SpawnNode(id_n2f.into(), Box::new(node_n2f)),
        AudioCommand::SpawnNode(id_env.into(), Box::new(node_env)),
        AudioCommand::SpawnNode(id_osc.into(), Box::new(node_osc)),
        AudioCommand::SpawnNode(id_filter.into(), Box::new(node_filter)),
        AudioCommand::SpawnNode(id_gain.into(), Box::new(node_gain)),
        AudioCommand::SpawnNode(id_vis.into(), Box::new(node_vis)),
        AudioCommand::SpawnNode(id_out.into(), Box::new(node_out)),
    ];

    for cmd in cmds {
        tx.send(cmd).unwrap();
    }

    // 2. Setup Wires (Topology)
    // Gain -> Vis directly (Skip Reverb)
    let wires = vec![
        RenderWire {
            source: id_midi.into(),
            source_port: 1,
            target: id_n2f.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_midi.into(),
            source_port: 1,
            target: id_env.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_n2f.into(),
            source_port: 0,
            target: id_osc.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_osc.into(),
            source_port: 0,
            target: id_filter.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_filter.into(),
            source_port: 0,
            target: id_gain.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_env.into(),
            source_port: 0,
            target: id_gain.into(),
            target_port: 1,
            feedback: false,
        },
        RenderWire {
            source: id_gain.into(),
            source_port: 0,
            target: id_vis.into(), // Connected directly to Vis
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_vis.into(),
            source_port: 0,
            target: id_out.into(),
            target_port: 0,
            feedback: false,
        },
    ];

    // Execution Order: Midi -> N2F -> Env -> Osc -> Filter -> Gain -> Vis -> Output
    let execution_order = vec![
        vec![ExecutionUnit::Node(id_midi.into())],
        vec![ExecutionUnit::Node(id_n2f.into())],
        vec![ExecutionUnit::Node(id_env.into())],
        vec![ExecutionUnit::Node(id_osc.into())],
        vec![ExecutionUnit::Node(id_filter.into())],
        vec![ExecutionUnit::Node(id_gain.into())],
        // vec![id_reverb],
        vec![ExecutionUnit::Node(id_vis.into())],
        vec![ExecutionUnit::Node(id_out.into())],
    ];

    tx.send(AudioCommand::UpdateTopology {
        wires,
        execution_order,
        definitions,
        modulations: std::vec::Vec::new(),
    })
    .unwrap();

    tx.send(AudioCommand::SetMasterOutput(Some(id_gain.into())))
        .unwrap();

    // 3. Process Initial Frame (Setup)
    let buffer_size = 128;
    let mut output: Vec<f32> = vec![0.0; buffer_size];

    // Warm up to let gain smoother settle (starts at 1.0, ramps to 0.0 due to Env)
    for _ in 0..50 {
        state.process(&mut output, None, &rx);
    }
    // Final check buffer
    state.process(&mut output, None, &rx);

    let max_val = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_val < 0.0001,
        "Should be silent initially, got {max_val}"
    );

    // 4. Inject NoteOn
    let events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 1.0,
        }, // A4
    }];
    tx.send(AudioCommand::InjectMidi(id_midi.into(), events))
        .unwrap();

    // 5. Process Frame with NoteOn
    state.process(&mut output, None, &rx);
    // Process one more frame to allow Block-Rate Gain modulation to catch up (it samples index 0)
    state.process(&mut output, None, &rx);

    let max_val = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    println!("Max val: {max_val}");
    assert!(
        max_val > 0.001,
        "Should have signal after NoteOn, got {max_val}"
    );
}
