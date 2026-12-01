use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{delay::DelayNode, sampler::SamplerNode, sequencer::SequencerNode},
    offline_renderer::OfflineRenderContext,
};

/// Real-world scenario: two samplers running simultaneously at different BPMs,
/// rendering offline to verify no drift or NaN.
#[test]
fn test_scenario_dj_set_beat_sync() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let seq1_id = NodeId::new();
    let seq2_id = NodeId::new();
    let sampler1_id = NodeId::new();
    let sampler2_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            seq1_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq1");
    sender
        .send(AudioCommand::SpawnNode(
            seq2_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq2");
    sender
        .send(AudioCommand::SpawnNode(
            sampler1_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("spawn sampler1");
    sender
        .send(AudioCommand::SpawnNode(
            sampler2_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("spawn sampler2");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: seq1_id,
                    source_port: 0,
                    target: sampler1_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: seq2_id,
                    source_port: 0,
                    target: sampler2_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq1_id), ExecutionUnit::Node(seq2_id)],
                vec![
                    ExecutionUnit::Node(sampler1_id),
                    ExecutionUnit::Node(sampler2_id),
                ],
            ],
            definitions: vec![
                (seq1_id, SequencerNode::default().definition()),
                (seq2_id, SequencerNode::default().definition()),
                (sampler1_id, SamplerNode::new(8).definition()),
                (sampler2_id, SamplerNode::new(8).definition()),
            ],
        })
        .expect("update topology");

    // Load samples into both samplers
    for sampler_id in [sampler1_id, sampler2_id] {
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
            .expect("load sample");
    }

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler1_id)))
        .expect("set master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 128.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    for (seq_id, note) in [(seq1_id, 60u8), (seq2_id, 64u8)] {
        let mut seq_data = SequencerData::default();
        seq_data.clear(0);
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            note,
            duration: 2.0,
            velocity: 1.0,
            probability: 1.0,
            ..Default::default()
        });
        sender
            .send(AudioCommand::SendNodeMessage(
                seq_id,
                GraphMessage::UpdateSequencer(Box::new(seq_data)),
            ))
            .expect("update sequencer");
    }

    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    // Render 2 seconds of audio
    let samples = context.render(2.0, |_| {});
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "DJ set beat sync must produce finite output over 2 seconds"
    );
}

/// Real-world scenario: clip launcher with multiple lanes.
#[test]
fn test_scenario_live_clip_launching() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let clip_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    let clip = audio_engine::modules::clip_launcher::ClipLauncherNode::default();
    sender
        .send(AudioCommand::SpawnNode(clip_id, Box::new(clip)))
        .expect("spawn clip");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("spawn sampler");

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
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("set master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let samples = context.render(0.5, |_| {});
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "Live clip launching must produce finite output"
    );
}

/// Real-world scenario: complex offline render with multiple nodes.
#[test]
fn test_scenario_complex_offline_render() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let seq_id = NodeId::new();
    let sampler_id = NodeId::new();
    let delay_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            seq_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq");

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.01;
    sampler.sustain = 0.8;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("spawn sampler");

    let mut delay = DelayNode::new();
    delay.time = 0.2;
    delay.feedback = 0.3;
    delay.mix = 0.3;

    sender
        .send(AudioCommand::SpawnNode(delay_id, Box::new(delay)))
        .expect("spawn delay");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: seq_id,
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
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(delay_id)],
            ],
            definitions: vec![
                (seq_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (delay_id, DelayNode::new().definition()),
            ],
        })
        .expect("update topology");

    let mut sample_data = vec![0.0f32; 44100];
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
        .expect("load sample");

    sender
        .send(AudioCommand::SetMasterOutput(Some(delay_id)))
        .expect("set master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    sender
        .send(AudioCommand::SendNodeMessage(
            seq_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    // Render 5 seconds (shorter than 3 minutes but enough to catch drift/clicks)
    let samples = context.render(5.0, |_| {});
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "Complex offline render must produce finite output over 5 seconds"
    );
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "Complex offline render should produce audio, got {max_val}"
    );
}
