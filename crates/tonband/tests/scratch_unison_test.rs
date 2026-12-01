#![cfg(feature = "std")]
use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::poly_synth::PolySynthNode,
    offline_renderer::OfflineRenderContext,
};
#[test]
fn scratch_unison() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let synth_id = NodeId::new();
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
    context.midi_input_node = Some(synth_id);
    context.render(0.01, |_| {});
    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            })
            .unwrap();
    }
    context.render(0.1, |_| {});

    // Enable unison
    sender
        .send(AudioCommand::UpdateParam(synth_id, "unison".into(), 1.0))
        .unwrap();
    let samples_unison = context.render(0.1, |_| {});

    // Check if it's identical to another 0.1s run without doing anything!
    let samples_unison2 = context.render(0.1, |_| {});

    let mut diff = 0.0f32;
    for (s1, s2) in samples_unison.iter().zip(samples_unison2.iter()) {
        diff = diff.max((*s1 - *s2).abs());
    }
    println!("Diff between consecutive blocks: {diff}");
    assert!(diff > 0.0001);
}
