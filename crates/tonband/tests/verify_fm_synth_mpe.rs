#![cfg(feature = "std")]
#![cfg(feature = "all_modules")]

use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::fm::FmSynthNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_fm_mpe_release() {
    let mut context = OfflineRenderContext::new(44_100.0, 1); // Mono
    let synth_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(FmSynthNode::new(16)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();

    // Set ADSR to constant sustain for testing
    for op_idx in 1..=4 {
        sender
            .send(AudioCommand::UpdateParam(
                synth_id,
                format!("op{op_idx}_attack").into(),
                0.0,
            ))
            .unwrap();
        sender
            .send(AudioCommand::UpdateParam(
                synth_id,
                format!("op{op_idx}_decay").into(),
                0.0,
            ))
            .unwrap();
        sender
            .send(AudioCommand::UpdateParam(
                synth_id,
                format!("op{op_idx}_sustain").into(),
                1.0,
            ))
            .unwrap();
    }

    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.midi_input_node = Some(synth_id);
    let midi_tx = context.midi_input.clone().unwrap();

    // Trigger note 60 on channel 1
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

    // Trigger note 60 on channel 2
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

    let samples_first = context.render(0.1, |_| {});
    let rms_first = calculate_rms(&samples_first);
    println!("RMS FIRST: {rms_first}");

    println!("STARTING SECOND RENDER");
    let samples_both_on = context.render(0.1, |_| {});
    let rms_both_on = calculate_rms(&samples_both_on);
    println!("RMS BOTH ON: {rms_both_on}");
    println!("SAMPLES BOTH ON: {:?}", &samples_both_on[..20]);

    // Release note 60 on channel 1
    midi_tx
        .send(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 1,
                note: 60,
                velocity: 0.0,
            },
        })
        .unwrap();

    let samples_one_off = context.render(0.1, |_| {});
    let rms_one_off = calculate_rms(&samples_one_off);
    println!("RMS ONE OFF: {rms_one_off}");

    // Verify that audio is still playing
    assert!(
        rms_one_off > 0.01,
        "Audio should still be playing after releasing one MPE channel. RMS: {rms_one_off}"
    );

    assert!(
        rms_one_off < rms_both_on * 0.9,
        "Audio level should decrease after releasing one channel. RMS: {rms_both_on} -> {rms_one_off}"
    );
}

fn calculate_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|&s| s * s).sum();
    (sum / f32::from(u16::try_from(samples.len()).unwrap())).sqrt()
}
