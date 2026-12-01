#![cfg(feature = "std")]

use std::time::Instant;

use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::poly_synth::PolySynthNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_audio_engine_no_dropouts_under_load() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let synth_id = NodeId::new();

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(PolySynthNode::new(128)), // high voice count
        ))
        .unwrap();
    sender
        .send(AudioCommand::UpdateParam(
            synth_id,
            "waveform".into(),
            3.0, // Sine waveform for dropout/continuity verification
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.midi_input_node = Some(synth_id);
    context.render(0.01, |_| {});

    // Inject massive amounts of notes to simulate heavy load
    if let Some(midi_tx) = &context.midi_input {
        for i in 0..1000 {
            midi_tx
                .send(TimedMidiEvent {
                    timing: i * 2, // Very fast succession
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: u8::try_from(20 + (i % 80)).unwrap(),
                        velocity: 0.5,
                    },
                })
                .unwrap();
        }
    }

    let start = Instant::now();

    // Render 5 seconds of audio
    let samples = context.render(5.0, |_| {});

    let elapsed = start.elapsed();
    println!("Rendered 5.0 seconds in {elapsed:?}");

    // In an offline render, dropouts would manifest as discontinuities or NaNs if the engine's internal buffer logic failed, or if we were real-time, it would be a processing deadline miss. Here we check for per-channel continuity and valid values.

    let channels = 2;
    let frames = samples.len() / channels;
    let mut click_count = 0;
    let threshold = 0.5;
    let mut max_val = 0.0f32;

    for c in 0..channels {
        for f in 1..frames {
            let prev = samples[(f - 1) * channels + c];
            let curr = samples[f * channels + c];
            let diff = (curr - prev).abs();
            if diff > threshold {
                click_count += 1;
            }
            max_val = max_val.max(curr.abs());
            assert!(!curr.is_nan(), "Found NaN at frame {f}, channel {c}");
        }
    }

    println!("Total potential clicks detected: {click_count}");
    println!("Max value: {max_val}");

    assert!(
        click_count == 0,
        "Detected {click_count} audio artifacts (clicks/pops) under load"
    );
    assert_ne!(samples.len(), 0);
}
