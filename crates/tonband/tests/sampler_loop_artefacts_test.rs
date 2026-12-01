#![cfg(feature = "super-nodes")]

use std::f32::consts::PI;

use tonband::{
    commands::{AudioCommand, RenderWire},
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, LoopMode, NodeId, Transport},
    modules::{sampler::SamplerNode, sequencer::SequencerNode},
    offline_renderer::OfflineRenderContext,
};

const LOWPASS_ATTENUATION_CUTOFF: f32 = 0.005;

/// Helper to generate a smooth sine wave sample that loops perfectly at `44_100` frames (1 second)
fn generate_smooth_loop(freq: f32, sample_rate: f32) -> Vec<f32> {
    let num_samples = sample_rate as usize;
    (0..num_samples)
        .map(|i| {
            let t = i as f32 / sample_rate;
            (2.0 * PI * freq * t).sin()
        })
        .collect()
}

#[test]
fn test_sampler_loop_artefacts_and_filters() {
    let sample_rate = 44_100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1); // Mono for clear analysis
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("Failed to spawn SequencerNode");

    let mut sampler = SamplerNode::new(8);
    // Configure default smooth envelope
    sampler.attack = 0.01;
    sampler.decay = 0.1;
    sampler.sustain = 1.0;
    sampler.release = 0.05;
    sampler.cutoff = 1.0;
    sampler.resonance = 0.0;
    sampler.filter_type = 0.0; // Lowpass

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: sampler_id,
                    target_port: 0, // MIDI
                    feedback: false,
                },
                RenderWire {
                    source: sequencer_id,
                    source_port: 48,
                    target: sampler_id,
                    target_port: 5, // Volume envelope
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
            ],
        })
        .expect("Failed to update topology");

    // Generate a 440Hz sine wave (exactly 440 cycles in 44_100 samples, so it loops perfectly at the boundary)
    let sample_data = generate_smooth_loop(440.0, sample_rate);

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data.into(),
                sample_rate: Some(sample_rate),
                channels: Some(1),
                note_range: Some((0, 127)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("Failed to load sample");

    // Set LoopMode::Forward and enable crossfading to ensure smooth looping
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetLoopMode(LoopMode::Forward),
        ))
        .expect("Failed to set loop mode");

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetSampleBounds {
                note: 60,
                loop_start: 0.0,
                loop_end: 1.0,
            },
        ))
        .expect("Failed to set sample bounds");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("Failed to set master output");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    let mut transport = Transport {
        playing: true,
        bpm: 120.0, // 120 BPM = 0.5s per beat
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport.clone()))
        .expect("Failed to update transport");

    // PHASE 1: Silence Check (Pre-Trigger)
    println!("Phase 1: Verifying silence when no pads are playing...");
    let silent_samples = context.render(0.5, |_| {});
    let max_silent = silent_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_silent < 1e-5,
        "Expected perfect silence before triggering pads, but got max amplitude {max_silent}"
    );
    println!("-> Silence check passed.");

    // PHASE 2: Loop Playback & Artefact/Pop Check
    println!("Phase 2: Verifying loop playback has no popping sounds or artefacts...");

    transport.position = 0.0;
    transport.position_samples = 0;
    sender
        .send(AudioCommand::UpdateTransport(transport.clone()))
        .expect("Failed to update transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    // Add a note at step 0, lasting 4 beats (2.0 seconds), so it loops around multiple times
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 32.0, // 32 beats to stay sustained across all filter tests
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });

    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // Render 1.5 seconds of active looping playback
    let active_samples = context.render(1.5, |_| {});

    // Verify sound is produced
    let max_active = active_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_active > 0.5,
        "Expected strong audio output during pad playback, got max amplitude {max_active}"
    );

    // Detect pops/clicks via sample-to-sample delta (expected max ~0.063 for 440 Hz sine).
    let mut max_delta = 0.0f32;
    for i in 1..active_samples.len() {
        let delta = (active_samples[i] - active_samples[i - 1]).abs();
        if delta > max_delta {
            max_delta = delta;
        }
    }
    println!("Max sample-to-sample delta during loop playback: {max_delta}");
    assert!(
        max_delta < 0.15,
        "Detected popping sound or artefact! Max sample delta was {max_delta}, expected < 0.15"
    );
    println!("-> Loop playback artefact and pop check passed.");

    // PHASE 3: Filter Verification
    println!("Phase 3: Verifying all filters work correctly...");

    // Test Lowpass Filter attenuation
    println!("Testing Lowpass filter...");
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "filter_type".into(),
            0.0,
        ))
        .expect("Failed to set filter_type"); // Lowpass
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "cutoff".into(),
            LOWPASS_ATTENUATION_CUTOFF,
        ))
        .expect("Failed to set cutoff"); // ~90 Hz base (~180 Hz with +12 st vel_to_cutoff), well below 440 Hz
    let lowpass_samples = context.render(0.25, |_| {});
    let lowpass_snippet = &lowpass_samples[lowpass_samples.len() - 2000..];
    let max_lowpass = lowpass_snippet.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_lowpass < max_active * 0.5,
        "Lowpass filter did not attenuate signal! Max lowpass: {max_lowpass}, Max active: {max_active}"
    );

    // Test Highpass Filter
    println!("Testing Highpass filter...");
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "filter_type".into(),
            1.0,
        ))
        .expect("Failed to set filter_type"); // Highpass
    sender
        .send(AudioCommand::UpdateParam(sampler_id, "cutoff".into(), 0.8))
        .expect("Failed to set cutoff"); // High cutoff
    let highpass_samples = context.render(0.25, |_| {});
    let highpass_snippet = &highpass_samples[highpass_samples.len() - 2000..];
    let max_highpass = highpass_snippet.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(max_highpass > 0.0, "Highpass filter produced no audio!");

    // Test Bandpass Filter
    println!("Testing Bandpass filter...");
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "filter_type".into(),
            2.0,
        ))
        .expect("Failed to set filter_type"); // Bandpass
    sender
        .send(AudioCommand::UpdateParam(sampler_id, "cutoff".into(), 0.5))
        .expect("Failed to set cutoff");
    let bandpass_samples = context.render(0.25, |_| {});
    let bandpass_snippet = &bandpass_samples[bandpass_samples.len() - 2000..];
    let max_bandpass = bandpass_snippet.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(max_bandpass > 0.0, "Bandpass filter produced no audio!");

    // Test Ladder Filter
    println!("Testing Ladder filter...");
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "filter_type".into(),
            4.0,
        ))
        .expect("Failed to set filter_type"); // Ladder
    sender
        .send(AudioCommand::UpdateParam(sampler_id, "cutoff".into(), 0.5))
        .expect("Failed to set cutoff");
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "resonance".into(),
            0.5,
        ))
        .expect("Failed to set resonance");
    let ladder_samples = context.render(0.25, |_| {});
    let ladder_snippet = &ladder_samples[ladder_samples.len() - 2000..];
    let max_ladder = ladder_snippet.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(max_ladder > 0.0, "Ladder filter produced no audio!");
    println!("-> All filters verified successfully.");

    // PHASE 4: Sequencer NoteOff & Post-Release Silence Verification
    println!("Phase 4: Verifying sequencer release and return to silence...");
    // Restore filter to clean pass-through
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "filter_type".into(),
            0.0,
        ))
        .expect("Failed to set filter_type");
    sender
        .send(AudioCommand::UpdateParam(sampler_id, "cutoff".into(), 1.0))
        .expect("Failed to set cutoff");
    sender
        .send(AudioCommand::UpdateParam(
            sampler_id,
            "resonance".into(),
            0.0,
        ))
        .expect("Failed to set resonance");

    // Stop transport to trigger NoteOff and let release tail decay

    transport.playing = false;
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

    // Render 1.0 second to allow the 0.05s release tail to fully decay to zero
    let release_samples = context.render(1.0, |_| {});

    // The end of the release period should be perfectly silent with no residual artefacts
    let tail_snippet = &release_samples[release_samples.len() - 2000..];
    let max_tail = tail_snippet.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_tail < 1e-4,
        "Expected perfect silence after sequencer NoteOff and release tail, but got max amplitude {max_tail}"
    );
    println!("-> Sequencer release and silence check passed.");
}
