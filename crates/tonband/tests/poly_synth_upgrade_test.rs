#![cfg(feature = "std")]
use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::poly_synth::PolySynthNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_poly_synth_upgrade_parameters() {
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

    // Send a Note On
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

    // 1. Render without upgrades
    let samples_base = context.render(0.1, |_| {});
    let max_base = samples_base.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(max_base > 0.0, "Base audio should be generated");

    // 2. Enable Timbre (FM)
    sender
        .send(AudioCommand::UpdateParam(synth_id, "timbre".into(), 0.5))
        .unwrap();
    let samples_timbre = context.render(0.1, |_| {});
    let max_timbre = samples_timbre.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    println!("max_base: {max_base}, max_timbre: {max_timbre}");

    // Verify samples are different
    let mut different = false;
    for (s1, s2) in samples_base.iter().zip(samples_timbre.iter()) {
        if (s1 - s2).abs() > 0.0001 {
            different = true;
            break;
        }
    }
    assert!(different, "Timbre (FM) should change the waveform");

    // 3. Enable Unison
    sender
        .send(AudioCommand::UpdateParam(synth_id, "unison".into(), 1.0))
        .unwrap();
    let samples_unison = context.render(0.1, |_| {});
    let max_unison = samples_unison.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    println!("max_unison: {max_unison}");

    different = false;
    for (s1, s2) in samples_timbre.iter().zip(samples_unison.iter()) {
        if (s1 - s2).abs() > 0.0001 {
            different = true;
            break;
        }
    }
    assert!(different, "Unison should change the waveform");
}
