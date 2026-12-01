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

fn run_fx_pipeline<N: GraphNode + 'static>(fx_node: Option<N>) -> Vec<f32> {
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

    if let Some(fx) = fx_node {
        let fx_def = fx.definition();
        sender
            .send(AudioCommand::SpawnNode(fx_id, Box::new(fx)))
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
        sender
            .send(AudioCommand::SetMasterOutput(Some(fx_id)))
            .expect("master");
    } else {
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
            .expect("topology");
        sender
            .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
            .expect("master");
    }

    load_sine_and_trigger(&sender, sampler_id, sequencer_id, sample_rate);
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

fn assert_finite_and_no_nan(buf: &[f32], msg: &str) {
    for (i, &sample) in buf.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "{msg} contains non-finite sample at {i}: {sample}"
        );
        assert!(!sample.is_nan(), "{msg} contains NaN at {i}: {sample}");
    }
}

fn assert_buffers_identical(buf1: &[f32], buf2: &[f32], msg: &str) {
    assert_eq!(buf1.len(), buf2.len());
    // Skip initial smoother convergence period (~100ms at 44.1kHz)
    let skip = 4410.min(buf1.len());
    for (i, (&a, &b)) in buf1.iter().zip(buf2.iter()).enumerate().skip(skip) {
        assert!(
            (a - b).abs() < 1e-6,
            "{msg} differed at index {i}: {a} vs {b}"
        );
    }
}

// ── Distortion Node Boundary Tests ──────────────────────────────────────────

#[test]
fn test_distortion_extreme_parameters() {
    let mut targets = vec![];

    // Tanh mode (0) - drive limits
    let n = DistortionNode {
        mode: 0.0,
        drive: 0.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        mode: 0.0,
        drive: 20.0,
        ..DistortionNode::default()
    };
    targets.push(n);

    // Overdrive mode (1) - drive limits
    let n = DistortionNode {
        mode: 1.0,
        drive: 0.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        mode: 1.0,
        drive: 20.0,
        ..DistortionNode::default()
    };
    targets.push(n);

    // Wavefolder mode (2) - drive, symmetry limits
    let n = DistortionNode {
        mode: 2.0,
        drive: 0.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        mode: 2.0,
        drive: 20.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        mode: 2.0,
        symmetry: 1.0,
        ..DistortionNode::default()
    };
    targets.push(n);

    // Bitcrusher mode (3) - bits, downsample limits
    let n = DistortionNode {
        mode: 3.0,
        bits: 1.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        mode: 3.0,
        bits: 24.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        mode: 3.0,
        downsample: 32.0,
        ..DistortionNode::default()
    };
    targets.push(n);

    // Extreme mix and gain
    let n = DistortionNode {
        mix: 0.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        mix: 1.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        gain: 0.0,
        ..DistortionNode::default()
    };
    targets.push(n);
    let n = DistortionNode {
        gain: 10.0,
        ..DistortionNode::default()
    };
    targets.push(n);

    for (idx, node) in targets.into_iter().enumerate() {
        let output = run_fx_pipeline(Some(node));
        assert_finite_and_no_nan(&output, &format!("Distortion extreme case {idx}"));
    }
}

#[test]
fn test_distortion_bypass_dry_behavior() {
    // 1. Get raw input (pipeline without FX)
    let dry_expected = run_fx_pipeline::<DistortionNode>(None);

    // 2. Mix = 0.0 with oversample disabled (`0.0`) must be sample-identical to dry input (Tanh).
    let node_mix_0 = DistortionNode {
        mode: 0.0,
        mix: 0.0,
        oversample: 0.0,
        ..DistortionNode::default()
    };
    let dry_mix_0 = run_fx_pipeline(Some(node_mix_0));
    assert_buffers_identical(
        &dry_expected,
        &dry_mix_0,
        "Distortion mix=0.0 (oversample=0) output must be identical to input",
    );

    // 3. Mix = 0.0 with oversample disabled (`0.0`) must be sample-identical to dry input (Overdrive).
    let node_mix_0_od = DistortionNode {
        mode: 1.0,
        mix: 0.0,
        oversample: 0.0,
        ..DistortionNode::default()
    };
    let dry_mix_0_od = run_fx_pipeline(Some(node_mix_0_od));
    assert_buffers_identical(
        &dry_expected,
        &dry_mix_0_od,
        "Distortion Overdrive mix=0.0 (oversample=0) output must be identical to input",
    );

    // 4. Mix = 0.0 with default 2x polyphase IIR oversampling routes dry through the phase-aligned
    //    dry_oversampler (2-sample group delay for comb-free parallel mix), preserving unity RMS.
    let node_mix_0_os = DistortionNode {
        mode: 0.0,
        mix: 0.0,
        oversample: 1.0,
        ..DistortionNode::default()
    };
    let dry_mix_0_os = run_fx_pipeline(Some(node_mix_0_os));
    let skip = 4410.min(dry_expected.len());
    let rms = |buf: &[f32]| -> f64 {
        let slice = &buf[skip..];
        (slice
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / (slice.len().max(1) as f64))
            .sqrt()
    };
    let rms_expected = rms(&dry_expected);
    let rms_os = rms(&dry_mix_0_os);
    assert!(
        (rms_os - rms_expected).abs() < 1e-3,
        "Distortion oversampled dry bypass RMS mismatch: {rms_os} vs {rms_expected}"
    );
}

// ── Reverb Node Boundary Tests ──────────────────────────────────────────────

#[test]
fn test_reverb_extreme_parameters() {
    let mut targets = vec![];

    // Fdn mode (0) - decay limits
    let n = ReverbNode {
        mode: 0.0,
        decay: 0.0,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mode: 0.0,
        decay: 0.999,
        ..ReverbNode::default()
    };
    targets.push(n);

    // Spring mode (1) - decay, tension limits
    let n = ReverbNode {
        mode: 1.0,
        decay: 0.0,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mode: 1.0,
        decay: 0.999,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mode: 1.0,
        tension: 0.0,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mode: 1.0,
        tension: 1.0,
        ..ReverbNode::default()
    };
    targets.push(n);

    // Shimmer mode (2) - decay, shimmer limits
    let n = ReverbNode {
        mode: 2.0,
        decay: 0.0,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mode: 2.0,
        decay: 0.999,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mode: 2.0,
        shimmer: 0.0,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mode: 2.0,
        shimmer: 1.0,
        ..ReverbNode::default()
    };
    targets.push(n);

    // Extreme mix
    let n = ReverbNode {
        mix: 0.0,
        ..ReverbNode::default()
    };
    targets.push(n);
    let n = ReverbNode {
        mix: 1.0,
        ..ReverbNode::default()
    };
    targets.push(n);

    for (idx, node) in targets.into_iter().enumerate() {
        let output = run_fx_pipeline(Some(node));
        assert_finite_and_no_nan(&output, &format!("Reverb extreme case {idx}"));
    }
}

#[test]
fn test_reverb_bypass_dry_behavior() {
    // 1. Get raw input (pipeline without FX)
    let dry_expected = run_fx_pipeline::<ReverbNode>(None);

    // 2. Mix = 0.0 with FDN mode
    let node_mix_0 = ReverbNode {
        mode: 0.0,
        mix: 0.0,
        ..ReverbNode::default()
    };
    let dry_mix_0 = run_fx_pipeline(Some(node_mix_0));
    assert_buffers_identical(
        &dry_expected,
        &dry_mix_0,
        "Reverb mix=0.0 output must be identical to input",
    );

    // 3. Mix = 0.0 with Spring mode
    let node_mix_0_spring = ReverbNode {
        mode: 1.0,
        mix: 0.0,
        ..ReverbNode::default()
    };
    let dry_mix_0_spring = run_fx_pipeline(Some(node_mix_0_spring));
    assert_buffers_identical(
        &dry_expected,
        &dry_mix_0_spring,
        "Reverb Spring mix=0.0 output must be identical to input",
    );
}

// ── ModEffect Node Boundary Tests ──────────────────────────────────────────

#[test]
fn test_modeffect_extreme_parameters() {
    let modes = [0.0, 1.0, 2.0, 3.0, 4.0];
    let rates = [0.01, 20.0];
    let depths = [0.0, 50.0];
    let mixes = [0.0, 1.0];

    for &mode in &modes {
        for &rate in &rates {
            for &depth in &depths {
                for &mix in &mixes {
                    let mut node = ModEffectNode::default();
                    node.mode = mode;
                    node.rate = rate;
                    node.depth = depth;
                    node.mix = mix;

                    let output = run_fx_pipeline(Some(node));
                    assert_finite_and_no_nan(
                        &output,
                        &format!("ModEffect (mode={mode}, rate={rate}, depth={depth}, mix={mix})"),
                    );
                }
            }
        }
    }
}

#[test]
fn test_modeffect_bypass_dry_behavior() {
    let dry_expected = run_fx_pipeline::<ModEffectNode>(None);

    let mut node_mix_0 = ModEffectNode::default();
    node_mix_0.mix = 0.0;
    let dry_mix_0 = run_fx_pipeline(Some(node_mix_0));
    assert_buffers_identical(
        &dry_expected,
        &dry_mix_0,
        "ModEffect mix=0.0 output must be identical to input",
    );
}
