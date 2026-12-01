#![cfg(feature = "std")]

use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::poly_synth::PolySynthNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_offline_midi_input() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let synth_id = NodeId::new();

    // 1. Spawn a PolySynth node
    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(PolySynthNode::new(8)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // 2. Configure MIDI input node
    context.midi_input_node = Some(synth_id);

    // 3. Render a tiny bit to handle spawn and allocations
    context.render(0.01, |_| {});

    // 4. Send a Note On event via the new midi_input channel
    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60, // Middle C
                    velocity: 0.8,
                },
            })
            .unwrap();
    }

    // 5. Render a small block of audio (e.g. 0.1s)
    let samples = context.render(0.1, |_| {});

    // 5. Verify that we have some non-zero samples
    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    println!("Max sample value: {max_sample}");

    assert!(
        max_sample > 0.0,
        "Audio should be generated from MIDI input"
    );
}
