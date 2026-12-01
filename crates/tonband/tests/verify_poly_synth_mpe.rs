#![cfg(feature = "std")]
use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::poly_synth::PolySynthNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_mpe_per_note_modulation() {
    let mut context = OfflineRenderContext::new(44_100.0, 1); // Mono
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

    // Enable Pressure to Gain modulation
    sender
        .send(AudioCommand::UpdateParam(
            synth_id,
            "mpe_p_gain".into(),
            1.0,
        ))
        .unwrap();
    // Enable Pitch Bend range
    sender
        .send(AudioCommand::UpdateParam(synth_id, "mpe_bend".into(), 48.0))
        .unwrap();
    // Set ADSR to constant sustain for testing
    sender
        .send(AudioCommand::UpdateParam(synth_id, "attack".into(), 0.0))
        .unwrap();
    sender
        .send(AudioCommand::UpdateParam(synth_id, "decay".into(), 0.0))
        .unwrap();
    sender
        .send(AudioCommand::UpdateParam(synth_id, "sustain".into(), 1.0))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.midi_input_node = Some(synth_id);

    // 1. Verify Pressure-to-Gain (Per Note)
    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 1,
                    note: 60,
                    velocity: 0.5,
                },
            })
            .unwrap();
    }
    context.render(0.01, |_| {}); // stabilization

    let samples_no_press = context.render(0.1, |_| {});
    let rms_no_press = calculate_rms(&samples_no_press);

    if let Some(midi_tx) = &context.midi_input {
        // High pressure on channel 1
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ChannelPressure {
                    channel: 1,
                    pressure: 1.0,
                },
            })
            .unwrap();
    }

    let samples_press = context.render(0.1, |_| {});
    let rms_press = calculate_rms(&samples_press);

    // Original gain = 1.0. With max pressure and mpe_p_gain=1.0, it should be doubled.
    assert!(
        rms_press > rms_no_press * 1.25,
        "Pressure should increase gain. RMS: {rms_no_press} -> {rms_press}"
    );

    // 2. Verify Independent Pitch Bend
    // Trigger another note on Channel 2
    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 2,
                    note: 60,
                    velocity: 0.5,
                },
            })
            .unwrap();
    }
    context.render(0.02, |_| {});

    // apply extreme bend to Channel 2 only
    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::PitchBend {
                    channel: 2,
                    value: 1.0, // +4 octaves if range is 48
                },
            })
            .unwrap();
    }

    let samples_bent = context.render(0.05, |_| {});
    let rate_no_bend =
        count_zero_crossings(&samples_no_press) as f32 / samples_no_press.len() as f32;
    let rate_bent = count_zero_crossings(&samples_bent) as f32 / samples_bent.len() as f32;

    assert!(
        rate_bent > rate_no_bend,
        "Independent pitch bend on Ch 2 should increase average frequency. ZC Rates: {rate_no_bend} -> {rate_bent}"
    );
}

fn calculate_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|&s| s * s).sum();
    (sum / f32::from(u16::try_from(samples.len()).unwrap())).sqrt()
}

fn count_zero_crossings(samples: &[f32]) -> usize {
    let mut count = 0;
    for i in 1..samples.len() {
        if (samples[i - 1] < 0.0 && samples[i] >= 0.0)
            || (samples[i - 1] >= 0.0 && samples[i] < 0.0)
        {
            count += 1;
        }
    }
    count
}
