#![cfg(feature = "std")]
use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::{poly_synth::PolySynthNode, synth::SynthNode},
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_synth_node_output() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let synth_id = NodeId::new();

    // 1. Spawn a SynthNode (the non-poly one)
    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(SynthNode::new(8)),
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

    // 4. Send a Note On event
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

    // 6. Verify that we have some non-zero samples
    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    println!("Max sample value from SynthNode: {max_sample}");

    assert!(
        max_sample > 0.0,
        "Audio should be generated from SynthNode via MIDI input"
    );
}

#[test]
fn test_poly_synth_node_output() {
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

    let samples = context.render(0.1, |_| {});
    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    println!("Max sample value from PolySynthNode: {max_sample}");

    assert!(
        max_sample > 0.0,
        "Audio should be generated from PolySynthNode"
    );
}

#[cfg(feature = "super-nodes")]
#[test]
fn test_sampler_node_output() {
    use tonband::{graph::GraphMessage, modules::sampler::SamplerNode};
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sampler_id = NodeId::new();

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .unwrap();

    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.midi_input_node = Some(sampler_id);
    context.render(0.01, |_| {});

    // Load a dummy sample
    let sample_data = vec![0.5; 1024];
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data.into(),
                sample_rate: Some(44_100.0),
                channels: Some(1),
                note_range: Some((0, 127)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .unwrap();

    // Render another small block to allow message processing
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

    let samples = context.render(0.1, |_| {});
    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    println!("Max sample value from SamplerNode: {max_sample}");

    assert!(
        max_sample > 0.0,
        "Audio should be generated from SamplerNode"
    );
}
#[cfg(feature = "super-nodes")]
#[test]
fn test_sampler_pitch_variation() {
    use tonband::{graph::GraphMessage, modules::sampler::SamplerNode};
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sampler_id = NodeId::new();

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .unwrap();

    sender.send(AudioCommand::ForceRebuild).unwrap();
    context.midi_input_node = Some(sampler_id);
    context.render(0.01, |_| {});

    let sample_data: Vec<f32> = (0u16..44100)
        .map(|i| (f32::from(i) / 44_100.0) * 2.0 - 1.0)
        .collect();
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data.into(),
                sample_rate: Some(44_100.0),
                channels: Some(1),
                note_range: Some((0, 127)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .unwrap();

    // Render another small block to allow message processing
    context.render(0.01, |_| {});

    // Note 1: 60 (C4)
    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            })
            .unwrap();
    }
    let samples_low = context.render(0.1, |_| {});

    // Reset and render Note 2: 72 (C5)
    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.0,
                },
            })
            .unwrap();
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 72, // Octave higher
                    velocity: 1.0,
                },
            })
            .unwrap();
    }
    let samples_high = context.render(0.1, |_| {});

    // If they are different pitches, the samples should differ (since one is twice as fast)
    let mut different = false;
    for (s1, s2) in samples_low.iter().zip(samples_high.iter()) {
        if (s1 - s2).abs() > 0.0001 {
            different = true;
            break;
        }
    }
    assert!(
        different,
        "Sampler outputs for different notes should be different"
    );
}

#[test]
fn test_synth_pitch_variation() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let synth_id = NodeId::new();

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(SynthNode::new(8)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();
    context.midi_input_node = Some(synth_id);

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
    let samples60 = context.render(0.1, |_| {});

    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.0,
                },
            })
            .unwrap();
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 61, // One semitone higher
                    velocity: 0.8,
                },
            })
            .unwrap();
    }
    let samples61 = context.render(0.1, |_| {});

    // Compare samples. They should NOT be equal if pitch varied.
    let mut different = false;
    for (s1, s2) in samples60.iter().zip(samples61.iter()) {
        if (s1 - s2).abs() > 0.0001 {
            different = true;
            break;
        }
    }

    assert!(
        different,
        "Synth outputs for different notes should be different"
    );
}
