use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphNode, NodeDefinition, NodeId, ProcessContext,
    },
    modules::{amplifier::AmplifierNode, poly_synth::node::PolySynthNode},
    offline_renderer::OfflineRenderContext,
    persistence::{SerializedWire, compile_topology},
};

/// A mock modular MIDI sequencer node that generates scheduled MIDI events.
#[derive(Debug)]
struct MockSequencerNode {
    notes_to_emit: Vec<TimedMidiEvent>,
}

impl MockSequencerNode {
    const fn new(notes: Vec<TimedMidiEvent>) -> Self {
        Self {
            notes_to_emit: notes,
        }
    }
}

impl GraphNode for MockSequencerNode {
    tonband::impl_graph_node_as_any!();

    fn is_generator(&self) -> bool {
        true
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MockSequencer".into(),
            inputs: vec![],
            outputs: vec![tonband::graph::PortDefinition::new(
                "midi_out",
                vec![tonband::graph::DataType::Midi],
                tonband::graph::PortType::Mandatory,
                "Sequenced MIDI Output",
            )],
        }
    }

    fn parameters(&self) -> Vec<tonband::graph::ParameterDefinition> {
        vec![]
    }

    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        let mut midi_buf = pool.get_midi_buffer();
        for ev in &self.notes_to_emit {
            midi_buf.as_vec_mut().push(*ev);
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Midi(midi_buf));
        batch
    }
}

#[test]
fn test_direct_midi_injection_to_standalone_synth() {
    let mut ctx = OfflineRenderContext::new(44100.0, 2);
    let synth_id = NodeId::new();
    let master_id = NodeId::new();

    let synth = Box::new(PolySynthNode::new(8));
    let master = Box::new(AmplifierNode::default());

    ctx.command_sender()
        .send(AudioCommand::SpawnNode(synth_id, synth))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(master_id, master))
        .unwrap();

    let defs = vec![
        (synth_id, PolySynthNode::new(8).definition()),
        (master_id, AmplifierNode::default().definition()),
    ];
    let wires = vec![SerializedWire {
        source_node: synth_id,
        source_port: "out".into(),
        target_node: master_id,
        target_port: "in_signal".into(),
    }];
    let (compiled_wires, exec_order) =
        compile_topology(&[synth_id, master_id], &wires, &defs).unwrap();

    ctx.command_sender()
        .send(AudioCommand::UpdateTopology {
            wires: compiled_wires,
            execution_order: exec_order,
            definitions: defs,
            modulations: vec![],
        })
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SetMasterOutput(Some(master_id)))
        .unwrap();

    // Inject live MIDI note on standalone synth without graph MIDI input wires
    let midi_event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    };
    ctx.command_sender()
        .send(AudioCommand::InjectMidi(synth_id, vec![midi_event]))
        .unwrap();

    let mut buf = vec![0.0_f32; 512];
    let rx = ctx.command_sender().receiver();
    ctx.state.process(&mut buf, None, &rx);

    let max_amp = buf.iter().fold(0.0_f32, |m, &x| m.max(x.abs()));
    assert!(
        max_amp > 0.05,
        "Direct MIDI injection should produce sound on standalone synth (got {max_amp})"
    );
}

#[test]
fn test_modular_graph_wired_midi_flow() {
    let mut ctx = OfflineRenderContext::new(44100.0, 2);
    let seq_id = NodeId::new();
    let synth_id = NodeId::new();
    let master_id = NodeId::new();

    let seq_events = vec![TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 0.85,
        },
    }];
    let seq = Box::new(MockSequencerNode::new(seq_events));
    let synth = Box::new(PolySynthNode::new(8));
    let master = Box::new(AmplifierNode::default());

    ctx.command_sender()
        .send(AudioCommand::SpawnNode(seq_id, seq))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(synth_id, synth))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(master_id, master))
        .unwrap();

    let defs = vec![
        (seq_id, MockSequencerNode::new(vec![]).definition()),
        (synth_id, PolySynthNode::new(8).definition()),
        (master_id, AmplifierNode::default().definition()),
    ];
    let wires = vec![
        SerializedWire {
            source_node: seq_id,
            source_port: "midi_out".into(),
            target_node: synth_id,
            target_port: "in".into(),
        },
        SerializedWire {
            source_node: synth_id,
            source_port: "out".into(),
            target_node: master_id,
            target_port: "in_signal".into(),
        },
    ];
    let (compiled_wires, exec_order) =
        compile_topology(&[seq_id, synth_id, master_id], &wires, &defs).unwrap();

    ctx.command_sender()
        .send(AudioCommand::UpdateTopology {
            wires: compiled_wires,
            execution_order: exec_order,
            definitions: defs,
            modulations: vec![],
        })
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SetMasterOutput(Some(master_id)))
        .unwrap();

    let mut buf = vec![0.0_f32; 512];
    let rx = ctx.command_sender().receiver();
    ctx.state.process(&mut buf, None, &rx);

    let max_amp = buf.iter().fold(0.0_f32, |m, &x| m.max(x.abs()));
    assert!(
        max_amp > 0.05,
        "Modular wired sequencer should drive synth to produce sound (got {max_amp})"
    );
}

#[test]
fn test_multiplexed_modular_and_live_midi_merging() {
    let mut ctx = OfflineRenderContext::new(44100.0, 2);
    let seq_id = NodeId::new();
    let synth_id = NodeId::new();
    let master_id = NodeId::new();

    let seq_events = vec![TimedMidiEvent {
        timing: 64,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.7,
        },
    }];
    let seq = Box::new(MockSequencerNode::new(seq_events));
    let synth = Box::new(PolySynthNode::new(8));
    let master = Box::new(AmplifierNode::default());

    ctx.command_sender()
        .send(AudioCommand::SpawnNode(seq_id, seq))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(synth_id, synth))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(master_id, master))
        .unwrap();

    let defs = vec![
        (seq_id, MockSequencerNode::new(vec![]).definition()),
        (synth_id, PolySynthNode::new(8).definition()),
        (master_id, AmplifierNode::default().definition()),
    ];
    let wires = vec![
        SerializedWire {
            source_node: seq_id,
            source_port: "midi_out".into(),
            target_node: synth_id,
            target_port: "in".into(),
        },
        SerializedWire {
            source_node: synth_id,
            source_port: "out".into(),
            target_node: master_id,
            target_port: "in_signal".into(),
        },
    ];
    let (compiled_wires, exec_order) =
        compile_topology(&[seq_id, synth_id, master_id], &wires, &defs).unwrap();

    ctx.command_sender()
        .send(AudioCommand::UpdateTopology {
            wires: compiled_wires,
            execution_order: exec_order,
            definitions: defs,
            modulations: vec![],
        })
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SetMasterOutput(Some(master_id)))
        .unwrap();

    // Simultaneously inject a live keyboard note at timing 16
    let live_event = TimedMidiEvent {
        timing: 16,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 72,
            velocity: 0.8,
        },
    };
    ctx.command_sender()
        .send(AudioCommand::InjectMidi(synth_id, vec![live_event]))
        .unwrap();

    let mut buf = vec![0.0_f32; 512];
    let rx = ctx.command_sender().receiver();
    ctx.state.process(&mut buf, None, &rx);

    let max_amp = buf.iter().fold(0.0_f32, |m, &x| m.max(x.abs()));
    assert!(
        max_amp > 0.05,
        "Multiplexed modular and live MIDI must produce output (got {max_amp})"
    );
}

#[test]
fn test_dynamic_hot_replugging_midi_on_the_fly() {
    let mut ctx = OfflineRenderContext::new(44100.0, 2);
    let seq_a_id = NodeId::new();
    let seq_b_id = NodeId::new();
    let synth_1_id = NodeId::new();
    let master_id = NodeId::new();

    let seq_a_events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    }];
    let seq_b_events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 72,
            velocity: 0.8,
        },
    }];

    ctx.command_sender()
        .send(AudioCommand::SpawnNode(
            seq_a_id,
            Box::new(MockSequencerNode::new(seq_a_events)),
        ))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(
            seq_b_id,
            Box::new(MockSequencerNode::new(seq_b_events)),
        ))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(
            synth_1_id,
            Box::new(PolySynthNode::new(8)),
        ))
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SpawnNode(
            master_id,
            Box::new(AmplifierNode::default()),
        ))
        .unwrap();

    let defs = vec![
        (seq_a_id, MockSequencerNode::new(vec![]).definition()),
        (seq_b_id, MockSequencerNode::new(vec![]).definition()),
        (synth_1_id, PolySynthNode::new(8).definition()),
        (master_id, AmplifierNode::default().definition()),
    ];

    // Initial topology: Seq A -> Synth 1 -> Master
    let wires_1 = vec![
        SerializedWire {
            source_node: seq_a_id,
            source_port: "midi_out".into(),
            target_node: synth_1_id,
            target_port: "in".into(),
        },
        SerializedWire {
            source_node: synth_1_id,
            source_port: "out".into(),
            target_node: master_id,
            target_port: "in_signal".into(),
        },
    ];
    let (compiled_1, order_1) = compile_topology(
        &[seq_a_id, seq_b_id, synth_1_id, master_id],
        &wires_1,
        &defs,
    )
    .unwrap();
    ctx.command_sender()
        .send(AudioCommand::UpdateTopology {
            wires: compiled_1,
            execution_order: order_1,
            definitions: defs.clone(),
            modulations: vec![],
        })
        .unwrap();
    ctx.command_sender()
        .send(AudioCommand::SetMasterOutput(Some(master_id)))
        .unwrap();

    let mut buf1 = vec![0.0_f32; 512];
    let rx = ctx.command_sender().receiver();
    ctx.state.process(&mut buf1, None, &rx);
    let max_amp1 = buf1.iter().fold(0.0_f32, |m, &x| m.max(x.abs()));
    assert!(
        max_amp1 > 0.05,
        "Block 1 with Seq A should produce audio (got {max_amp1})"
    );

    // HOT-REPLUG: Switch Seq B -> Synth 1 on the fly during playback
    let wires_2 = vec![
        SerializedWire {
            source_node: seq_b_id,
            source_port: "midi_out".into(),
            target_node: synth_1_id,
            target_port: "in".into(),
        },
        SerializedWire {
            source_node: synth_1_id,
            source_port: "out".into(),
            target_node: master_id,
            target_port: "in_signal".into(),
        },
    ];
    let (compiled_2, order_2) = compile_topology(
        &[seq_a_id, seq_b_id, synth_1_id, master_id],
        &wires_2,
        &defs,
    )
    .unwrap();
    ctx.command_sender()
        .send(AudioCommand::UpdateTopology {
            wires: compiled_2,
            execution_order: order_2,
            definitions: defs.clone(),
            modulations: vec![],
        })
        .unwrap();

    let mut buf2 = vec![0.0_f32; 512];
    ctx.state.process(&mut buf2, None, &rx);
    let max_amp2 = buf2.iter().fold(0.0_f32, |m, &x| m.max(x.abs()));
    assert!(
        max_amp2 > 0.05,
        "Block 2 after hot-replug to Seq B must produce audio seamlessly (got {max_amp2})"
    );

    // HOT-UNPLUG: Disconnect all MIDI wires from Synth 1, then play live MIDI note
    let wires_3 = vec![SerializedWire {
        source_node: synth_1_id,
        source_port: "out".into(),
        target_node: master_id,
        target_port: "in_signal".into(),
    }];
    let (compiled_3, order_3) = compile_topology(
        &[seq_a_id, seq_b_id, synth_1_id, master_id],
        &wires_3,
        &defs,
    )
    .unwrap();
    ctx.command_sender()
        .send(AudioCommand::UpdateTopology {
            wires: compiled_3,
            execution_order: order_3,
            definitions: defs,
            modulations: vec![],
        })
        .unwrap();

    let live_note = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 65,
            velocity: 0.85,
        },
    };
    ctx.command_sender()
        .send(AudioCommand::InjectMidi(synth_1_id, vec![live_note]))
        .unwrap();

    let mut buf3 = vec![0.0_f32; 512];
    ctx.state.process(&mut buf3, None, &rx);
    let max_amp3 = buf3.iter().fold(0.0_f32, |m, &x| m.max(x.abs()));
    assert!(
        max_amp3 > 0.05,
        "Block 3 after unplugging MIDI cables must allow direct live notes (got {max_amp3})"
    );
}
