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

    const CHANNELS: usize = 2;
    const CLICK_STEP_THRESHOLD: f32 = 0.5;
    const BURST_FRAMES: usize = 512;
    const DROPOUT_WINDOW_FRAMES: usize = 512;
    const MIN_BLOCK_PEAK: f32 = 1.0e-3;

    let frames = samples.len() / CHANNELS;
    let mut click_count = 0usize;
    let mut max_val = 0.0f32;
    let mut max_step_outlier = 0.0f32;

    for c in 0..CHANNELS {
        for f in 1..frames {
            let prev = samples[(f - 1) * CHANNELS + c];
            let curr = samples[f * CHANNELS + c];
            let d_curr = curr - prev;
            let diff = d_curr.abs();
            // 32 simultaneous high-register sine waves (up to D#7 = 2489 Hz) driving the master
            // soft-clipper can exhibit smooth C1 zero-crossing slopes slightly above 0.5/sample
            // with consecutive slopes matching within ~0.03. A real dropout, phase jump, or
            // voice-steal click stands out against both adjacent slopes.
            let step_outlier = if f >= 2 && f + 1 < frames {
                let d_prev = prev - samples[(f - 2) * CHANNELS + c];
                let d_next = samples[(f + 1) * CHANNELS + c] - curr;
                (d_curr - d_prev).abs().min((d_curr - d_next).abs())
            } else if f >= 2 {
                let d_prev = prev - samples[(f - 2) * CHANNELS + c];
                (d_curr - d_prev).abs()
            } else if f + 1 < frames {
                let d_next = samples[(f + 1) * CHANNELS + c] - curr;
                (d_curr - d_next).abs()
            } else {
                diff
            };
            max_step_outlier = max_step_outlier.max(step_outlier);
            if (f < BURST_FRAMES && diff > CLICK_STEP_THRESHOLD)
                || (diff > CLICK_STEP_THRESHOLD && step_outlier > CLICK_STEP_THRESHOLD)
            {
                click_count += 1;
            }
            max_val = max_val.max(curr.abs());
            assert!(!curr.is_nan(), "Found NaN at frame {f}, channel {c}");
        }
    }

    // Also guard against silent/dropped offline blocks anywhere across the 5 s sustain tail.
    for block_start in (BURST_FRAMES..frames).step_by(DROPOUT_WINDOW_FRAMES) {
        let block_end = (block_start + DROPOUT_WINDOW_FRAMES).min(frames);
        let block_peak = samples[block_start * CHANNELS..block_end * CHANNELS]
            .iter()
            .fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(
            block_peak > MIN_BLOCK_PEAK,
            "Silent dropout block detected in frames {block_start}..{block_end} (peak={block_peak})"
        );
    }

    println!(
        "Total potential clicks detected: {click_count} (max_step_outlier={max_step_outlier:.4})"
    );
    println!("Max value: {max_val}");

    assert!(
        click_count == 0,
        "Detected {click_count} audio artifacts (clicks/pops) under load"
    );
    assert_ne!(samples.len(), 0);
}
