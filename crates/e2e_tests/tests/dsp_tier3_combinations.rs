use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, LoopMode, NodeId},
    modules::{
        distortion::DistortionNode, mod_effect::ModEffectNode, reverb::ReverbNode,
        sampler::SamplerNode, sequencer::SequencerNode,
    },
    offline_renderer::{OfflineCommandSender, OfflineRenderContext},
};

fn run_combo_pipeline<N1: GraphNode + 'static, N2: GraphNode + 'static>(
    fx1: N1,
    fx2: N2,
) -> Vec<f32> {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let fx1_id = NodeId::new();
    let fx2_id = NodeId::new();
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

    let fx1_def = fx1.definition();
    sender
        .send(AudioCommand::SpawnNode(fx1_id, Box::new(fx1)))
        .expect("spawn FX1");

    let fx2_def = fx2.definition();
    sender
        .send(AudioCommand::SpawnNode(fx2_id, Box::new(fx2)))
        .expect("spawn FX2");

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
                    target: fx1_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: fx1_id,
                    source_port: 0,
                    target: fx2_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(fx1_id)],
                vec![ExecutionUnit::Node(fx2_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (fx1_id, fx1_def),
                (fx2_id, fx2_def),
            ],
        })
        .expect("topology");

    load_sine_and_trigger(&sender, sampler_id, sequencer_id, sample_rate);
    sender
        .send(AudioCommand::SetMasterOutput(Some(fx2_id)))
        .expect("master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    context.render(0.5, |_| {})
}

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

fn assert_valid_active_signal(buf: &[f32], msg: &str) {
    let mut max_val = 0.0f32;
    for (i, &sample) in buf.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "{msg} contains non-finite sample at {i}: {sample}"
        );
        assert!(!sample.is_nan(), "{msg} contains NaN at {i}: {sample}");
        max_val = max_val.max(sample.abs());
    }
    assert!(max_val > 0.01, "{msg} is silent (max amplitude: {max_val})");
}

#[test]
fn test_combination_distortion_then_reverb() {
    let distortion = DistortionNode {
        mode: 1.0, // Overdrive mode
        drive: 5.0,
        mix: 0.8,
        ..DistortionNode::default()
    };

    let reverb = ReverbNode {
        mode: 0.0, // FDN mode
        decay: 0.8,
        mix: 0.5,
        ..ReverbNode::default()
    };

    let output = run_combo_pipeline(distortion, reverb);
    assert_valid_active_signal(&output, "Distortion -> Reverb combination");
}

#[test]
fn test_combination_reverb_then_distortion() {
    let reverb = ReverbNode {
        mode: 1.0, // Spring mode
        decay: 0.6,
        mix: 0.5,
        ..ReverbNode::default()
    };

    let distortion = DistortionNode {
        mode: 2.0, // Wavefolder mode
        drive: 3.0,
        mix: 0.7,
        ..DistortionNode::default()
    };

    let output = run_combo_pipeline(reverb, distortion);
    assert_valid_active_signal(&output, "Reverb -> Distortion combination");
}

// ── ModEffect combinations ─────────────────────────────────────────────────

#[test]
fn test_combination_distortion_then_modeffect() {
    let distortion = DistortionNode {
        mode: 1.0, // Overdrive
        drive: 4.0,
        mix: 0.8,
        ..DistortionNode::default()
    };

    let mut mod_effect = ModEffectNode::default();
    mod_effect.mode = 2.0; // Vibrato
    mod_effect.rate = 2.0;
    mod_effect.depth = 5.0;
    mod_effect.mix = 0.5;

    let output = run_combo_pipeline(distortion, mod_effect);
    assert_valid_active_signal(&output, "Distortion -> ModEffect combination");
}

#[test]
fn test_combination_modeffect_then_reverb() {
    let mut mod_effect = ModEffectNode::default();
    mod_effect.mode = 3.0; // Tremolo
    mod_effect.rate = 4.0;
    mod_effect.depth = 8.0;
    mod_effect.mix = 0.8;

    let reverb = ReverbNode {
        mode: 2.0,
        decay: 0.7,
        mix: 0.4,
        ..ReverbNode::default()
    }; // Shimmer

    let output = run_combo_pipeline(mod_effect, reverb);
    assert_valid_active_signal(&output, "ModEffect -> Reverb combination");
}
