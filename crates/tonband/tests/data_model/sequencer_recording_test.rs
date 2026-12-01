#![cfg(feature = "std")]

use tonband::{
    commands::AudioCommand,
    data_model::SequencerData,
    events::{MidiEvent, TimedMidiEvent},
    graph::{GraphMessage, NodeId, Transport},
    modules::sequencer::SequencerNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_sequencer_recording() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sequencer_id = NodeId::new();
    context.midi_input_node = Some(sequencer_id);

    let sender = context.command_sender();

    // 1. Spawn Sequencer
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .unwrap();

    // 2. Set Master Output (just to have it in the graph)
    sender
        .send(AudioCommand::SetMasterOutput(Some(sequencer_id)))
        .unwrap();

    // 3. Clear Sequencer Data
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .unwrap();

    // 4. Force Rebuild
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // 5. Start Playback and Enable Recording
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .unwrap();
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::SetRecording(true),
        ))
        .unwrap();

    // 5. Send NoteOn at 10ms
    context.inject_midi_event(TimedMidiEvent {
        timing: 441,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    // Render for 100ms
    context.render(0.1, |_| {});

    // 6. Send NoteOff at 60ms.
    // If I want 60ms total from start, and I already rendered 100ms, then I'm late.

    context.inject_midi_event(TimedMidiEvent {
        timing: 2646, // 60ms into the NEXT block
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });

    // Render another 100ms
    context.render(0.1, |_| {});

    // 7. Verify Recorded Note
    let dense_id = context
        .state
        .node_id_to_dense
        .get(&sequencer_id)
        .copied()
        .unwrap();
    let sequencer = context.state.nodes[dense_id].as_mut().unwrap();
    let sequencer = sequencer.as_any().downcast_ref::<SequencerNode>().unwrap();

    let patterns = &sequencer.sequence_data.tracks[0].patterns;
    let pattern = &patterns[0];

    assert!(!pattern.notes.is_empty(), "No notes were recorded");
    let note = &pattern.notes[0];
    assert_eq!(note.note, 60);

    println!("Recorded note: {note:?}");
    assert!(
        (note.step - 0.08).abs() < 0.01,
        "Unexpected start step: {}",
        note.step
    );
    assert!(
        (note.duration - 1.2).abs() < 0.05,
        "Unexpected duration: {}",
        note.duration
    );
}

#[test]
fn test_sequencer_recording_quantized() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sequencer_id = NodeId::new();
    context.midi_input_node = Some(sequencer_id);

    let sender = context.command_sender();

    // 1. Spawn Sequencer
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .unwrap();

    // 2. Set Master Output
    sender
        .send(AudioCommand::SetMasterOutput(Some(sequencer_id)))
        .unwrap();

    // 3. Clear Sequencer Data
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .unwrap();

    // 4. Force Rebuild
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // 5. Start Playback and Enable Recording with Quantization
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .unwrap();
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::SetRecording(true),
        ))
        .unwrap();

    // Enable quantization via parameter
    sender
        .send(AudioCommand::UpdateParam(
            sequencer_id,
            "quantize".into(),
            1.0,
        ))
        .unwrap();

    // 5. Send NoteOn at 10ms
    context.inject_midi_event(TimedMidiEvent {
        timing: 441,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    // Render for 100ms
    context.render(0.1, |_| {});

    // 6. Send NoteOff at 70ms (60ms duration)
    context.inject_midi_event(TimedMidiEvent {
        timing: 2646,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });

    // Render another 100ms
    context.render(0.1, |_| {});

    // 7. Verify Recorded Note
    let dense_id = context
        .state
        .node_id_to_dense
        .get(&sequencer_id)
        .copied()
        .unwrap();
    let sequencer = context.state.nodes[dense_id].as_mut().unwrap();
    let sequencer = sequencer.as_any().downcast_ref::<SequencerNode>().unwrap();

    let patterns = &sequencer.sequence_data.tracks[0].patterns;
    let pattern = &patterns[0];

    assert!(!pattern.notes.is_empty(), "No notes were recorded");
    let note = &pattern.notes[0];
    assert_eq!(note.note, 60);

    println!("Recorded note (quantized): {note:?}");
    assert!(
        note.step == 0.0,
        "Expected start step to be quantized to 0.0, got {}",
        note.step
    );
}
