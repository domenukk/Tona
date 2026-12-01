use tonband::{
    commands::{AudioCommand, RenderWire},
    data_model::{NoteEvent, SequencerData, TrigCondition},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId, Transport},
    modules::{sequencer::SequencerNode, synth::SynthNode},
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_sequencer_produces_sound() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let dummy_id = NodeId::new();

    let sender = context.command_sender();

    // 1. Spawn Nodes
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .unwrap();

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(SynthNode::new(8)),
        ))
        .unwrap();

    sender
        .send(AudioCommand::SpawnNode(
            dummy_id,
            Box::new(SynthNode::new(8)),
        ))
        .unwrap();

    // 2. Connect Sequencer (Track 0 MIDI) -> Synth (MIDI In)
    // And Synth (Audio Out) -> Dummy (MIDI In) to force allocation
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: synth_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: dummy_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(dummy_id)],
            ], // Sequencer -> Synth -> Dummy
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
                (dummy_id, SynthNode::new(8).definition()),
            ],
        })
        .unwrap();

    // 3. Set Master Output to Synth
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();

    let mut seq_data = SequencerData::default();
    seq_data.clear(0); // Clear pattern 0
    // Add a note at step 0 for track 0
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60, // Middle C
        note_index: 0,
        duration: 4.0,
        velocity: 1.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });

    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .unwrap();

    // 5. Build Graph
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // 6. Start Playback
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .unwrap();

    let samples = context.render(0.1, |_| {});

    // 7. Verify Sound
    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    println!("Max sample value from Sequencer driven Synth: {max_sample}");

    assert!(
        max_sample > 0.0,
        "Sequencer should trigger synth to produce sound"
    );
}
