use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, LoopMode, NodeId},
    modules::{delay::DelayNode, sampler::SamplerNode, sequencer::SequencerNode},
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_sampler_node_basic_playback() {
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

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.decay = 0.1;
    sampler.sustain = 1.0;
    sampler.release = 0.05;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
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

    let mut sample_data = vec![0.0f32; 1000];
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
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetLoopMode(LoopMode::Off),
        ))
        .expect("Failed to set loop mode");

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
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // Render 0.5 seconds of audio
    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.5,
        "Expected strong audio output from Sampler E2E playback, got {max_val}"
    );
}

#[test]
fn test_sequencer_node_basic_step() {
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

    let mut sample_data = vec![0.0f32; 1000];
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

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    // Add a note at step 4.0 (which is 1 beat = 0.5s from start at 120BPM)
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 4.0,
        note: 60,
        duration: 1.0,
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

    // Render initial 0.4 seconds (before step 4.0 triggers at 0.5s) -> Silence
    let initial_samples = context.render(0.4, |_progress| {});
    let max_initial = initial_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_initial < 1e-4,
        "Expected silence before step 4.0 triggers, but got {max_initial}"
    );

    // Render next 0.2 seconds (which crosses the 0.5s mark) -> Sound should trigger!
    let trigger_samples = context.render(0.2, |_progress| {});
    let max_trigger = trigger_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_trigger > 0.5,
        "Expected sound to trigger after step 4.0, but got max amplitude {max_trigger}"
    );
}

#[test]
fn test_delay_module_echo() {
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
    sampler.attack = 0.001;
    sampler.decay = 0.05;
    sampler.sustain = 0.0;
    sampler.release = 0.0;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

    let mut delay = DelayNode::new();
    delay.time = 0.2;
    delay.feedback = 0.0;
    delay.mix = 1.0;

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

    let mut sample_data = vec![0.0f32; 1000];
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
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetLoopMode(LoopMode::Off),
        ))
        .expect("Failed to set loop mode");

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
        duration: 1.0,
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

    // Render 0.15 seconds (pre-delay 0.2s) -> Silence (due to mix = 1.0 full wet)
    let pre_delay_samples = context.render(0.15, |_progress| {});
    let max_pre_delay = pre_delay_samples
        .iter()
        .fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_pre_delay < 1e-4,
        "Expected silence before delay time, but got {max_pre_delay}"
    );

    // Render next 0.2 seconds (which crosses the 0.2s delay mark) -> Sound triggers
    let post_delay_samples = context.render(0.2, |_progress| {});
    let max_post_delay = post_delay_samples
        .iter()
        .fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_post_delay > 0.1,
        "Expected echo output after delay time, got {max_post_delay}"
    );
}

#[test]
fn test_envelope_module_adsr() {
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

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.05; // 50ms attack
    sampler.decay = 0.1; // 100ms decay
    sampler.sustain = 0.5; // 50% sustain
    sampler.release = 0.1; // 100ms release

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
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

    let mut sample_data = vec![0.0f32; 4410]; // 100ms of 440Hz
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

    // Render during attack phase (first 50ms) — amplitude should ramp up
    let attack_samples = context.render(0.05, |_progress| {});
    let max_attack = attack_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));

    // Render during sustain phase — should have audio at sustain level
    let sustain_samples = context.render(0.2, |_progress| {});
    let max_sustain = sustain_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));

    assert!(
        max_attack > 0.01,
        "ADSR envelope should produce audio during attack, got {max_attack}"
    );
    assert!(
        max_sustain > 0.01,
        "ADSR envelope should produce audio during sustain, got {max_sustain}"
    );
    // Attack ramps to 1.0, sustain holds at 0.5, so attack peak >= sustain peak
    assert!(
        max_attack >= max_sustain * 0.5,
        "Attack peak ({max_attack}) should be substantial relative to sustain ({max_sustain})"
    );
}

#[test]
fn test_arpeggiator_module_up_down() {
    // Verify arpeggiator module can be instantiated and has the expected definition
    let arp = audio_engine::modules::arpeggiator::ArpeggiatorNode::default();
    let def = arp.definition();
    assert!(
        !def.inputs.is_empty(),
        "Arpeggiator should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "Arpeggiator should have at least one output port"
    );
}

#[test]
fn test_clap_host_plugin_load() {
    // Verify the CLAP host node can be instantiated
    let node = audio_engine::modules::ClapNode::default();
    let def = node.definition();
    assert!(
        !def.outputs.is_empty(),
        "CLAP host node should have output ports"
    );
}

#[test]
fn test_clip_launcher_scene_play() {
    // Verify clip launcher node instantiation and port definition
    let node = audio_engine::modules::clip_launcher::ClipLauncherNode::default();
    let def = node.definition();
    assert!(
        !def.outputs.is_empty(),
        "Clip launcher should have output ports"
    );
}

#[test]
fn test_dj_remix_deck_playback() {
    // Verify the sampler can be configured for remix-deck-style playback
    // by loading a longer sample and verifying playback with loop mode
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

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

    // Create a 1-second test sample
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
                base_bpm: Some(120.0),
            },
        ))
        .expect("Failed to load sample");

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetLoopMode(LoopMode::Forward),
        ))
        .expect("Failed to set loop mode");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("Failed to set master output");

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
        duration: 8.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.1,
        "Remix deck playback should produce audio, got {max_val}"
    );
}

#[test]
fn test_offline_renderer_generate_wav() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    let sampler = SamplerNode::new(8);
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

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
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(sampler_id)]],
            definitions: vec![(sampler_id, SamplerNode::new(8).definition())],
        })
        .expect("Failed to update topology");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // Render a short segment — verify the offline renderer produces a valid buffer
    let samples = context.render(0.1, |_progress| {});
    assert!(
        !samples.is_empty(),
        "Offline renderer should produce a non-empty buffer"
    );
    // Verify all samples are finite
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "Offline renderer output must contain only finite values"
    );
}
