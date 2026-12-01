use tonband::{
    commands::{AudioCommand, RenderWire},
    data_model::{CompLane, CompZone, NoteEvent, SequencerData, TakeRegion, TrackCompingState},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId, Transport},
    modules::{sampler::SamplerNode, sequencer::SequencerNode},
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_sequencer_triggers_sampler() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("send command");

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
                    source: sequencer_id,
                    source_port: 48,
                    target: sampler_id,
                    target_port: 5,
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
        .expect("send command");

    let sample_data: Vec<f32> = (0..44100).map(|i| (i as f32 * 0.01).sin()).collect();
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
        .expect("send command");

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
        .expect("send command");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("send command");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("send command");

    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("send command");

    let samples = context.render(0.1, |_| {});

    let max_sample = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_sample > 0.0,
        "Sequencer should trigger Sampler via MIDI"
    );
}

#[test]
fn test_sequencer_triggers_sampler_slices() {
    let mut context = OfflineRenderContext::new(44_100.0, 1); // Mono for simplicity
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("send command");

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
                    source: sequencer_id,
                    source_port: 48,
                    target: sampler_id,
                    target_port: 5,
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
        .expect("send command");

    // Create sample data: 1000 frames of 0.5, 1000 frames of 1.0
    let mut sample_data = vec![0.5; 1000];
    sample_data.extend(vec![1.0; 1000]);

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
        .expect("send command");

    // Set slices: Slice 0 is 0..1000, Slice 1 is 1000..2000
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetSlices {
                slices: vec![(0.0, 1000.0), (1000.0, 2000.0)],
            },
        ))
        .expect("send command");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);

    // Trigger Slice 0 (Note 36)
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 36,
        duration: 0.5,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });

    // Trigger Slice 1 (Note 37) at step 1.0
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: 37,
        duration: 0.5,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });

    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("send command");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("send command");

    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("send command");

    // Render enough to see both slices
    let samples = context.render(0.6, |_| {});

    // Check first slice
    let mut found_0_5 = false;
    for &s in &samples {
        if (s - 0.5).abs() < 0.1 {
            found_0_5 = true;
            break;
        }
    }
    assert!(found_0_5, "Should have found data from Slice 0 (0.5)");

    // Check second slice
    let mut found_1_0 = false;
    for &s in &samples {
        if (s - 0.95).abs() < 0.1 {
            // soft_clip(1.0) is 0.95 due to master soft clipping
            found_1_0 = true;
            break;
        }
    }
    assert!(found_1_0, "Should have found data from Slice 1 (1.0)");
}

#[test]
fn test_sequencer_triggers_sampler_with_fades() {
    let mut context = OfflineRenderContext::new(44_100.0, 1); // Mono for simplicity
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("send command");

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
                    source: sequencer_id,
                    source_port: 48,
                    target: sampler_id,
                    target_port: 5,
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
        .expect("send command");

    // Create sample data: 44_100 frames of 1.0 (1 second)
    let sample_data = vec![1.0; 44_100];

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
        .expect("send command");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);

    // Set up a comp zone with fades
    let take_id = "take_60".to_string();
    let mut comp_state = TrackCompingState::default();
    comp_state.lanes.push(CompLane {
        regions: vec![TakeRegion {
            id: take_id.clone().into(),
            start_beat: 0.0,
            length_beats: 1.0,
            media_offset_beats: 0.0,
            notes: Vec::new(),
        }],
        ..Default::default()
    });
    comp_state.active_zones.push(CompZone {
        take_id: take_id.into(),
        start_beat: 0.0,
        length_beats: 1.0,
        fade_in_beats: 0.5,
        fade_out_beats: 0.5,
        ..Default::default()
    });

    seq_data.tracks[0].comping = comp_state;

    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("send command");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("send command");

    let transport = Transport {
        playing: true,
        bpm: 60.0, // 60 BPM means 1 beat = 1 second!
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("send command");

    // Render 1 second (1 beat)
    let samples = context.render(1.0, |_| {});

    // Let's check that the first few samples are close to 0.
    assert!(samples[0].abs() < 0.1, "Start should be faded in");

    // Let's check that the middle samples are higher.
    let mid_idx = samples.len() / 2;
    let mid_val = samples[mid_idx].abs();
    assert!(mid_val > 0.5, "Middle should be louder, got {mid_val}");

    // Let's check that the end samples are close to 0.
    assert!(
        samples[samples.len() - 1].abs() < 0.1,
        "End should be faded out"
    );
}

#[test]
fn test_sequencer_triggers_sampler_with_offset() {
    let mut context = OfflineRenderContext::new(44_100.0, 1); // Mono for simplicity
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("send command");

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
                    source: sequencer_id,
                    source_port: 48,
                    target: sampler_id,
                    target_port: 5,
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
        .expect("send command");

    // Create sample data: 22_050 frames of 0.0, then 22_050 frames of 1.0 (Total 1 second)
    let mut sample_data = vec![0.0; 22_050];
    sample_data.extend(vec![1.0; 22_050]);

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
        .expect("send command");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);

    // Set up a comp zone with offset
    let take_id = "take_60".to_string();
    let mut comp_state = TrackCompingState::default();
    comp_state.lanes.push(CompLane {
        regions: vec![TakeRegion {
            id: take_id.clone().into(),
            start_beat: 0.0,
            length_beats: 1.0,
            media_offset_beats: 0.5, // Offset by 0.5 beats (0.5 seconds)
            notes: Vec::new(),
        }],
        ..Default::default()
    });
    comp_state.active_zones.push(CompZone {
        take_id: take_id.into(),
        start_beat: 0.0,
        length_beats: 0.5, // Play for 0.5 beats
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        ..Default::default()
    });

    seq_data.tracks[0].comping = comp_state;

    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("send command");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("send command");

    let transport = Transport {
        playing: true,
        bpm: 60.0, // 60 BPM means 1 beat = 1 second!
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("send command");

    // Render 0.5 seconds (0.5 beats)
    let samples = context.render(0.5, |_| {});

    // Verify that it started playing from the offset (where values are 1.0).
    // We check the first sample. It should be close to 1.0.
    assert!(
        (samples[0] - 1.0).abs() < 0.1,
        "Should have started playing from offset (expected ~1.0, got {})",
        samples[0]
    );
}

#[test]
fn test_sequencer_triggers_sampler_multi_take() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut context = OfflineRenderContext::new(44_100.0, 1); // Mono for simplicity
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SpawnNode(
            sampler_id,
            Box::new(SamplerNode::new(8)),
        ))
        .expect("send command");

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
                    source: sequencer_id,
                    source_port: 48,
                    target: sampler_id,
                    target_port: 5,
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
        .expect("send command");

    // Create sample data 1: 44_100 frames of 1.0 (1 second)
    let sample_data_1 = vec![1.0; 44_100];
    // Create sample data 2: 44_100 frames of 2.0 (1 second)
    let sample_data_2 = vec![2.0; 44_100];

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data_1.into(),
                sample_rate: Some(44_100.0),
                channels: Some(1),
                note_range: Some((60, 60)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 61,
                data: sample_data_2.into(),
                sample_rate: Some(44_100.0),
                channels: Some(1),
                note_range: Some((61, 61)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("send command");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);

    // Set up two comp zones from different takes
    let take_1_id = "take_60".to_string();
    let take_2_id = "take_61".to_string();

    let mut comp_state = TrackCompingState::default();
    comp_state.lanes.push(CompLane {
        regions: vec![
            TakeRegion {
                id: take_1_id.clone().into(),
                start_beat: 0.0,
                length_beats: 1.0,
                media_offset_beats: 0.0,
                notes: Vec::new(),
            },
            TakeRegion {
                id: take_2_id.clone().into(),
                start_beat: 1.0,
                length_beats: 1.0,
                media_offset_beats: 0.0,
                notes: Vec::new(),
            },
        ],
        ..Default::default()
    });

    comp_state.active_zones.push(CompZone {
        take_id: take_1_id.into(),
        start_beat: 0.0,
        length_beats: 1.0,
        fade_in_beats: 0.0,
        fade_out_beats: 0.2,
        ..Default::default()
    });

    comp_state.active_zones.push(CompZone {
        take_id: take_2_id.into(),
        start_beat: 1.0,
        length_beats: 1.0,
        fade_in_beats: 0.2,
        fade_out_beats: 0.0,
        ..Default::default()
    });

    seq_data.tracks[0].comping = comp_state;

    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("send command");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("send command");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("send command");

    // Dummy render to process commands
    context.render(0.01, |_| {});

    let transport = Transport {
        playing: true,
        bpm: 60.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("send command");

    // Render 2 seconds (2 beats)
    let samples = context.render(2.0, |_| {});

    // Verify that it switched takes!
    let val_1 = samples[44_100 / 2].abs();
    assert!(
        val_1 > 0.5 && val_1 < 1.5,
        "First second (mid) should be around 1.0, got {val_1}"
    );

    let val_2 = samples[44_100 + 44_100 / 2].abs();
    assert!(
        (val_2 - 0.964).abs() < 0.05,
        "Second second (mid) should be close to 0.964 (fast_tanh(2.0)), got {val_2}"
    );

    // Verify fades!
    // Zone 1 fade out starts at 0.8s. At 0.9s it should be around 0.5.
    let val_fade_out = samples[(44_100.0 * 0.9) as usize].abs();
    assert!(
        (val_fade_out - 0.5).abs() < 0.1,
        "Should be fading out at 0.9s (expected ~0.5), got {val_fade_out}"
    );

    // Zone 2 fade in ends at 1.2s. At 1.1s it should be around equal-power fade (~0.71).
    let val_fade_in = samples[(44_100.0 * 1.1) as usize].abs();
    assert!(
        (val_fade_in - 0.71).abs() < 0.1,
        "Should be fading in at 1.1s (expected ~0.71), got {val_fade_in}"
    );

    // Reset global flag
    tonband::buffer_pool::set_allow_pool_expansion(false);
}
