use tonband::{
    commands::{AudioCommand, RenderWire},
    data_model::{NoteEvent, SequencerData, TrigCondition},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId, Transport},
    modules::{sequencer::SequencerNode, synth::SynthNode},
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_sequencer_stops_notes_on_pause() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();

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

    // 2. Connect Sequencer (Track 0 MIDI) -> Synth (MIDI In)
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: synth_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
            ],
        })
        .unwrap();

    // 3. Set Master Output
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();

    // 4. Create infinite note at step 0
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60,
        note_index: 0,
        duration: 128.0, // Long duration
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

    sender.send(AudioCommand::ForceRebuild).unwrap();

    // 5. Start Playback
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport.clone()))
        .unwrap();

    // Render 500ms (1 beat) - should trigger note
    let samples_playing = context.render(0.5, |_| {});
    // Ignore first few samples (attack)
    let max_playing = samples_playing
        .iter()
        .skip(100)
        .fold(0.0f32, |m, &s| m.max(s.abs()));

    assert!(
        max_playing > 0.02,
        "Should be playing sound. Max: {max_playing}"
    );

    // 6. Stop Playback
    transport.playing = false;
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .unwrap();

    // Render 1.0s - should emit note off and silence synth
    let samples_stopped = context.render(1.0, |_| {});
    // Check the *end* of the buffer for silence to allow release tail to fade
    let last_samples = &samples_stopped[samples_stopped.len() - 1000..];
    let max_stopped = last_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));

    println!("Max playing: {max_playing}, Max stopped (tail): {max_stopped}");

    // If NoteOff was NOT sent, the synth (oscillator) would keep running at full volume (sustain = 1.0 usually).
    assert!(
        max_stopped < 0.01,
        "Synth should be silent (or near silent) after stop. Max: {max_stopped}"
    );
}
