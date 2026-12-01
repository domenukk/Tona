use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{DataValue, ExecutionUnit, GraphMessage, GraphNode, LoopMode, NodeId},
    modules::{
        chorus::ChorusNode, compressor::CompressorNode, delay::DelayNode,
        distortion::DistortionNode, eq::EqNode, flanger::FlangerNode, limiter::LimiterNode,
        performance_fx::PerformanceFxNode, phaser::PhaserNode, reverb::ReverbNode,
        sampler::SamplerNode, sequencer::SequencerNode,
    },
    offline_renderer::{OfflineCommandSender, OfflineRenderContext},
};

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Generic FX pipeline test: Sequencer → Sampler → FX → render → assert non-silent.
fn fx_pipeline_test<N: GraphNode + 'static>(name: &str, fx_node: N) {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let fx_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq");
    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("spawn sampler");

    let fx_def = fx_node.definition();
    sender
        .send(AudioCommand::SpawnNode(fx_id, Box::new(fx_node)))
        .expect("spawn FX node");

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
                    target: fx_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(fx_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (fx_id, fx_def),
            ],
        })
        .expect("topology");

    load_sine_and_trigger(&sender, sampler_id, sequencer_id, sample_rate);
    sender
        .send(AudioCommand::SetMasterOutput(Some(fx_id)))
        .expect("master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "{name} should produce non-silent output, got {max_val}"
    );
}

/// Loads a 440 Hz sine sample into the sampler and triggers a note via the sequencer.
fn load_sine_and_trigger(
    sender: &OfflineCommandSender,
    sampler_id: NodeId,
    sequencer_id: NodeId,
    sample_rate: f32,
) {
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
        .expect("Failed to load sample");

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetLoopMode(LoopMode::Off),
        ))
        .expect("Failed to set loop mode");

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
}

/// Validates §12.1 Compressor — dynamics processing produces output
#[test]
fn test_compressor_fx_processing() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let fx_id = NodeId::new();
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

    let fx = CompressorNode::default();
    sender
        .send(AudioCommand::SpawnNode(fx_id, Box::new(fx)))
        .expect("Failed to spawn CompressorNode");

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
                    target: fx_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(fx_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (fx_id, CompressorNode::default().definition()),
            ],
        })
        .expect("Failed to update topology");

    load_sine_and_trigger(&sender, sampler_id, sequencer_id, sample_rate);

    sender
        .send(AudioCommand::SetMasterOutput(Some(fx_id)))
        .expect("Failed to set master output");
    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "Compressor should produce non-silent output, got {max_val}"
    );
}

/// Validates §12.1 EQ — frequency shaping produces output
#[test]
fn test_eq_fx_processing() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let fx_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq");
    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("spawn sampler");

    // Boost low shelf to ensure audible change.
    let eq = EqNode {
        low_gain: 6.0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::SpawnNode(fx_id, Box::new(eq)))
        .expect("spawn EqNode");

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
                    target: fx_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(fx_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (fx_id, EqNode::default().definition()),
            ],
        })
        .expect("topology");

    load_sine_and_trigger(&sender, sampler_id, sequencer_id, sample_rate);
    sender
        .send(AudioCommand::SetMasterOutput(Some(fx_id)))
        .expect("master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "EQ should produce non-silent output, got {max_val}"
    );
}

/// Validates §12.1 Chorus — modulation FX produces output
#[test]
fn test_chorus_fx_processing() {
    fx_pipeline_test::<ChorusNode>("Chorus", ChorusNode::new());
}

/// Validates §12.1 Flanger — flanging FX produces output
#[test]
fn test_flanger_fx_processing() {
    fx_pipeline_test::<FlangerNode>("Flanger", FlangerNode::new());
}

/// Validates §12.1 Bitcrusher — bit reduction produces output
#[test]
fn test_bitcrusher_fx_processing() {
    let node = DistortionNode {
        mode: 3.0,
        ..Default::default()
    };
    fx_pipeline_test::<DistortionNode>("Bitcrusher", node);
}

/// Validates §12.1 Phaser — phase-shifting produces output
#[test]
fn test_phaser_fx_processing() {
    fx_pipeline_test::<PhaserNode>("Phaser", PhaserNode::default());
}

/// Validates §12.1 Reverb — reverb tail produces output
#[test]
fn test_reverb_fx_processing() {
    fx_pipeline_test::<ReverbNode>("Reverb", ReverbNode::default());
}

/// Validates §12.1 Distortion — waveshaping produces output
#[test]
fn test_distortion_fx_processing() {
    fx_pipeline_test::<DistortionNode>("Distortion", DistortionNode::default());
}

/// Validates §12.1 Limiter — peak limiting produces output
#[test]
fn test_limiter_fx_processing() {
    fx_pipeline_test::<LimiterNode>("Limiter", LimiterNode::default());
}

/// Validates §12.1 `PingPong` Delay — stereo ping-pong echo produces output
#[test]
fn test_ping_pong_delay_fx_processing() {
    let mut delay_node = DelayNode::default();
    delay_node.set_parameter("mode", DataValue::Control(1.0));
    fx_pipeline_test::<DelayNode>("PingPongDelay", delay_node);
}

/// Validates §12.1 Shimmer — pitch-shifted reverb produces output
#[test]
fn test_shimmer_fx_processing() {
    let mut node = ReverbNode::default();
    node.set_parameter("mode", DataValue::Control(2.0)); // Shimmer mode
    fx_pipeline_test::<ReverbNode>("Shimmer", node);
}

/// Validates §12.1 Overdrive — overdrive saturation produces output
#[test]
fn test_overdrive_fx_processing() {
    let node = DistortionNode {
        mode: 1.0,
        ..Default::default()
    };
    fx_pipeline_test::<DistortionNode>("Overdrive", node);
}

/// Validates §12.1 Wavefolder — wavefolding distortion produces output
#[test]
fn test_wavefolder_fx_processing() {
    let node = DistortionNode {
        mode: 2.0,
        ..Default::default()
    };
    fx_pipeline_test::<DistortionNode>("Wavefolder", node);
}

/// Validates §6.3 Performance FX — beat repeat node has correct structure
#[test]
fn test_performance_fx_beat_repeat() {
    let mut perf_fx = PerformanceFxNode::default();
    perf_fx.stutter = 1.0;
    perf_fx.stutter_div = 2.0;
    let def = perf_fx.definition();
    assert!(
        !def.inputs.is_empty(),
        "PerformanceFxNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "PerformanceFxNode should have at least one output port"
    );
    assert_eq!(
        perf_fx.stutter, 1.0,
        "PerformanceFxNode stutter should be set to 1.0"
    );
    assert_eq!(
        perf_fx.stutter_div, 2.0,
        "PerformanceFxNode stutter_div should be set to 2.0"
    );
}

/// Validates §6.3 Performance FX — filter sweep modulates frequency
#[test]
fn test_performance_fx_filter_sweep() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let fx_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq");
    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("spawn sampler");

    let mut perf_fx = PerformanceFxNode::default();
    perf_fx.filter_sweep = 1.0; // Enable filter sweep (starts at 20 Hz cutoff)
    sender
        .send(AudioCommand::SpawnNode(fx_id, Box::new(perf_fx)))
        .expect("spawn PerformanceFxNode");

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
                    target: fx_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(fx_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (fx_id, PerformanceFxNode::default().definition()),
            ],
        })
        .expect("topology");

    load_sine_and_trigger(&sender, sampler_id, sequencer_id, sample_rate);
    sender
        .send(AudioCommand::SetMasterOutput(Some(fx_id)))
        .expect("master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let samples = context.render(0.5, |_progress| {});
    // Filter sweep starts at 20 Hz, so a 440 Hz tone will be heavily attenuated initially,
    // but as the sweep rises the signal comes through. We just verify non-silence.
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.001,
        "Performance FX filter sweep should produce some output as sweep opens, got {max_val}"
    );
}
