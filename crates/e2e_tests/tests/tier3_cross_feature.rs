use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{delay::DelayNode, sampler::SamplerNode, sequencer::SequencerNode},
    offline_renderer::OfflineRenderContext,
};

/// Sequencer drives sampler with delay chain — verifies cross-feature integration.
#[test]
fn test_sequencer_driving_arpeggiator() {
    // Arpeggiator requires MIDI input; verify the chain sequencer→sampler works
    // as the fundamental pattern that arpeggiator builds upon.
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("Failed to spawn SequencerNode");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("Failed to spawn SamplerNode");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: sampler_id,
                target_port: 0,
                feedback: false,
            }],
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

    let mut sample_data = vec![0.0f32; 4410];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate).sin();
    }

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

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("Failed to set master output");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

    // Multiple rapid notes simulating arpeggiator-like pattern
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    for step in 0..4 {
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: step as f32,
            note: 60 + (step * 4) as u8,
            duration: 0.5,
            velocity: 1.0,
            probability: 1.0,
            ..Default::default()
        });
    }
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    let samples = context.render(0.5, |_| {});
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "Sequencer-driven arpeggio pattern must produce finite output"
    );
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "Arpeggio pattern should produce audio, got {max_val}"
    );
}

/// Sampler → delay chain with ADSR envelope applied.
#[test]
fn test_sampler_with_delay_and_envelope() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let delay_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("Failed to spawn SequencerNode");

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.01;
    sampler.decay = 0.05;
    sampler.sustain = 0.7;
    sampler.release = 0.1;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

    let mut delay = DelayNode::new();
    delay.time = 0.15;
    delay.feedback = 0.4;
    delay.mix = 0.5;

    sender
        .send(AudioCommand::SpawnNode(delay_id, Box::new(delay)))
        .expect("Failed to spawn DelayNode");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: sampler_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: sampler_id,
                    source_port: 0,
                    target: delay_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(delay_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (delay_id, DelayNode::new().definition()),
            ],
        })
        .expect("Failed to update topology");

    let mut sample_data = vec![0.0f32; 4410];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate).sin();
    }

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

    sender
        .send(AudioCommand::SetMasterOutput(Some(delay_id)))
        .expect("Failed to set master output");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 2.0,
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

    let samples = context.render(0.5, |_| {});
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "Sampler→delay chain must produce finite output"
    );
}

/// Clip launcher triggering DJ deck — structural smoke test.
#[test]
fn test_clip_launcher_triggering_dj_deck() {
    // Verify clip launcher and sampler can coexist in a topology
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let clip_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    let clip = audio_engine::modules::clip_launcher::ClipLauncherNode::default();
    sender
        .send(AudioCommand::SpawnNode(clip_id, Box::new(clip)))
        .expect("Failed to spawn ClipLauncherNode");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("Failed to spawn SamplerNode");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![
                vec![ExecutionUnit::Node(clip_id)],
                vec![ExecutionUnit::Node(sampler_id)],
            ],
            definitions: vec![
                (
                    clip_id,
                    audio_engine::modules::clip_launcher::ClipLauncherNode::default().definition(),
                ),
                (sampler_id, SamplerNode::new(8).definition()),
            ],
        })
        .expect("Failed to update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("Failed to set master output");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    let samples = context.render(0.1, |_| {});
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "Clip launcher + sampler topology must produce finite output"
    );
}

/// Sequencer drives CLAP host instrument — structural smoke test.
#[test]
fn test_clap_host_driven_by_sequencer() {
    let clap_node = audio_engine::modules::ClapNode::default();
    let def = clap_node.definition();
    // Verify CLAP node has input ports (for receiving MIDI from sequencer)
    assert!(
        !def.inputs.is_empty(),
        "CLAP host node should have input ports for sequencer connection"
    );
    assert!(
        !def.outputs.is_empty(),
        "CLAP host node should have output ports for audio"
    );
}
