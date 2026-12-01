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

fn run_fx_pipeline<N: GraphNode + 'static>(fx_node: N) -> Vec<f32> {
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

fn assert_buffers_differ(buf1: &[f32], buf2: &[f32], msg: &str) {
    assert_eq!(buf1.len(), buf2.len());
    let mut max_diff = 0.0f32;
    for (a, b) in buf1.iter().zip(buf2.iter()) {
        max_diff = max_diff.max((a - b).abs());
    }
    assert!(max_diff > 1e-4, "{msg} (max diff: {max_diff})");
}

// ── Distortion Node Tests ───────────────────────────────────────────────────

#[test]
fn test_distortion_tanh_mode() {
    let node = DistortionNode {
        mode: 0.0, // Tanh mode
        drive: 0.5,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };

    let output = run_fx_pipeline(node);
    let max_val = output.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(max_val > 0.01, "Tanh mode should produce active output");
}

#[test]
fn test_distortion_overdrive_mode() {
    // Overdrive mode uses: mode, drive, tone, mix, gain
    let base = DistortionNode {
        mode: 1.0,
        drive: 5.0,
        tone: 0.5,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let base_out = run_fx_pipeline(base);

    // Verify drive
    let d = DistortionNode {
        mode: 1.0,
        drive: 15.0,
        tone: 0.5,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_drive = run_fx_pipeline(d);
    assert_buffers_differ(
        &base_out,
        &out_drive,
        "Overdrive changing drive should affect output",
    );

    // Verify tone
    let t = DistortionNode {
        mode: 1.0,
        drive: 5.0,
        tone: 0.1,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_tone = run_fx_pipeline(t);
    assert_buffers_differ(
        &base_out,
        &out_tone,
        "Overdrive changing tone should affect output",
    );

    // Verify mix
    let m = DistortionNode {
        mode: 1.0,
        drive: 5.0,
        tone: 0.5,
        mix: 0.5,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_mix = run_fx_pipeline(m);
    assert_buffers_differ(
        &base_out,
        &out_mix,
        "Overdrive changing mix should affect output",
    );

    // Verify gain
    let g = DistortionNode {
        mode: 1.0,
        drive: 5.0,
        tone: 0.5,
        mix: 1.0,
        gain: 2.0,
        ..DistortionNode::default()
    };
    let out_gain = run_fx_pipeline(g);
    assert_buffers_differ(
        &base_out,
        &out_gain,
        "Overdrive changing gain should affect output",
    );
}

#[test]
fn test_distortion_wavefolder_mode() {
    // Wavefolder mode uses: mode, drive (folds), symmetry, mix
    let base = DistortionNode {
        mode: 2.0,
        drive: 4.0,
        symmetry: 0.0,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let base_out = run_fx_pipeline(base);

    // Verify drive
    let d = DistortionNode {
        mode: 2.0,
        drive: 8.0,
        symmetry: 0.0,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_drive = run_fx_pipeline(d);
    assert_buffers_differ(
        &base_out,
        &out_drive,
        "Wavefolder changing drive should affect output",
    );

    // Verify symmetry
    let s = DistortionNode {
        mode: 2.0,
        drive: 4.0,
        symmetry: 0.5,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_sym = run_fx_pipeline(s);
    assert_buffers_differ(
        &base_out,
        &out_sym,
        "Wavefolder changing symmetry should affect output",
    );

    // Verify mix
    let m = DistortionNode {
        mode: 2.0,
        drive: 4.0,
        symmetry: 0.0,
        mix: 0.5,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_mix = run_fx_pipeline(m);
    assert_buffers_differ(
        &base_out,
        &out_mix,
        "Wavefolder changing mix should affect output",
    );
}

#[test]
fn test_distortion_bitcrusher_mode() {
    // Bitcrusher mode uses: mode, bits, downsample, mix
    let base = DistortionNode {
        mode: 3.0,
        bits: 8.0,
        downsample: 1.0,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let base_out = run_fx_pipeline(base);

    // Verify bits
    let b = DistortionNode {
        mode: 3.0,
        bits: 4.0,
        downsample: 1.0,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_bits = run_fx_pipeline(b);
    assert_buffers_differ(
        &base_out,
        &out_bits,
        "Bitcrusher changing bits should affect output",
    );

    // Verify downsample
    let d = DistortionNode {
        mode: 3.0,
        bits: 8.0,
        downsample: 4.0,
        mix: 1.0,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_ds = run_fx_pipeline(d);
    assert_buffers_differ(
        &base_out,
        &out_ds,
        "Bitcrusher changing downsample should affect output",
    );

    // Verify mix
    let m = DistortionNode {
        mode: 3.0,
        bits: 8.0,
        downsample: 1.0,
        mix: 0.5,
        gain: 1.0,
        ..DistortionNode::default()
    };
    let out_mix = run_fx_pipeline(m);
    assert_buffers_differ(
        &base_out,
        &out_mix,
        "Bitcrusher changing mix should affect output",
    );
}

// ── Reverb Node Tests ────────────────────────────────────────────────────────

#[test]
fn test_reverb_fdn_mode() {
    let node = ReverbNode {
        mode: 0.0,
        mix: 0.5,
        decay: 0.5,
        ..ReverbNode::default()
    }; // Fdn mode

    let output = run_fx_pipeline(node);
    let max_val = output.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(max_val > 0.01, "FDN reverb should produce active output");
}

#[test]
fn test_reverb_spring_mode() {
    // Spring mode uses: mode, tension, decay, damping
    let base = ReverbNode {
        mode: 1.0,
        tension: 0.5,
        decay: 0.5,
        damping: 0.5,
        mix: 0.5,
        ..ReverbNode::default()
    };
    let base_out = run_fx_pipeline(base);

    // Verify tension
    let t = ReverbNode {
        mode: 1.0,
        tension: 0.9,
        decay: 0.5,
        damping: 0.5,
        mix: 0.5,
        ..ReverbNode::default()
    };
    let out_tension = run_fx_pipeline(t);
    assert_buffers_differ(
        &base_out,
        &out_tension,
        "Spring reverb changing tension should affect output",
    );

    // Verify damping
    let dp = ReverbNode {
        mode: 1.0,
        tension: 0.5,
        decay: 0.5,
        damping: 0.9,
        mix: 0.5,
        ..ReverbNode::default()
    };
    let out_damping = run_fx_pipeline(dp);
    assert_buffers_differ(
        &base_out,
        &out_damping,
        "Spring reverb changing damping should affect output",
    );
}

#[test]
fn test_reverb_shimmer_mode() {
    // Shimmer mode uses: mode, shimmer, decay, damping
    let base = ReverbNode {
        mode: 2.0,
        shimmer: 0.5,
        decay: 0.5,
        damping: 0.5,
        mix: 0.5,
        ..ReverbNode::default()
    };
    let base_out = run_fx_pipeline(base);

    // Verify shimmer
    let s = ReverbNode {
        mode: 2.0,
        shimmer: 0.9,
        decay: 0.5,
        damping: 0.5,
        mix: 0.5,
        ..ReverbNode::default()
    };
    let out_shimmer = run_fx_pipeline(s);
    assert_buffers_differ(
        &base_out,
        &out_shimmer,
        "Shimmer reverb changing shimmer should affect output",
    );

    // Verify decay
    let d = ReverbNode {
        mode: 2.0,
        shimmer: 0.5,
        decay: 0.9,
        damping: 0.5,
        mix: 0.5,
        ..ReverbNode::default()
    };
    let out_decay = run_fx_pipeline(d);
    assert_buffers_differ(
        &base_out,
        &out_decay,
        "Shimmer reverb changing decay should affect output",
    );
}

// ── ModEffect Node Tests ────────────────────────────────────────────────────

#[test]
fn test_modeffect_vibrato_mode() {
    // Vibrato mode (mode = 2.0, rate, depth, mix)
    let mut base = ModEffectNode::default();
    base.mode = 2.0;
    base.rate = 1.0;
    base.depth = 2.0;
    base.mix = 0.5;
    let base_out = run_fx_pipeline(base);

    let mut r = ModEffectNode::default();
    r.mode = 2.0;
    r.rate = 5.0;
    r.depth = 2.0;
    r.mix = 0.5;
    let out_rate = run_fx_pipeline(r);
    assert_buffers_differ(
        &base_out,
        &out_rate,
        "Vibrato changing rate should affect output",
    );

    let mut d = ModEffectNode::default();
    d.mode = 2.0;
    d.rate = 1.0;
    d.depth = 10.0;
    d.mix = 0.5;
    let out_depth = run_fx_pipeline(d);
    assert_buffers_differ(
        &base_out,
        &out_depth,
        "Vibrato changing depth should affect output",
    );

    let mut m = ModEffectNode::default();
    m.mode = 2.0;
    m.rate = 1.0;
    m.depth = 2.0;
    m.mix = 1.0;
    let out_mix = run_fx_pipeline(m);
    assert_buffers_differ(
        &base_out,
        &out_mix,
        "Vibrato changing mix should affect output",
    );
}

#[test]
fn test_modeffect_tremolo_mode() {
    // Tremolo mode (mode = 3.0, rate, depth, mix)
    let mut base = ModEffectNode::default();
    base.mode = 3.0;
    base.rate = 1.0;
    base.depth = 2.0;
    base.mix = 0.5;
    let base_out = run_fx_pipeline(base);

    let mut r = ModEffectNode::default();
    r.mode = 3.0;
    r.rate = 5.0;
    r.depth = 2.0;
    r.mix = 0.5;
    let out_rate = run_fx_pipeline(r);
    assert_buffers_differ(
        &base_out,
        &out_rate,
        "Tremolo changing rate should affect output",
    );

    let mut d = ModEffectNode::default();
    d.mode = 3.0;
    d.rate = 1.0;
    d.depth = 10.0;
    d.mix = 0.5;
    let out_depth = run_fx_pipeline(d);
    assert_buffers_differ(
        &base_out,
        &out_depth,
        "Tremolo changing depth should affect output",
    );

    let mut m = ModEffectNode::default();
    m.mode = 3.0;
    m.rate = 1.0;
    m.depth = 2.0;
    m.mix = 1.0;
    let out_mix = run_fx_pipeline(m);
    assert_buffers_differ(
        &base_out,
        &out_mix,
        "Tremolo changing mix should affect output",
    );
}

#[test]
fn test_modeffect_autopan_mode() {
    // Auto-Pan mode (mode = 4.0, rate, depth, mix)
    let mut base = ModEffectNode::default();
    base.mode = 4.0;
    base.rate = 1.0;
    base.depth = 2.0;
    base.mix = 0.5;
    let base_out = run_fx_pipeline(base);

    let mut r = ModEffectNode::default();
    r.mode = 4.0;
    r.rate = 5.0;
    r.depth = 2.0;
    r.mix = 0.5;
    let out_rate = run_fx_pipeline(r);
    assert_buffers_differ(
        &base_out,
        &out_rate,
        "Auto-Pan changing rate should affect output",
    );

    let mut d = ModEffectNode::default();
    d.mode = 4.0;
    d.rate = 1.0;
    d.depth = 10.0;
    d.mix = 0.5;
    let out_depth = run_fx_pipeline(d);
    assert_buffers_differ(
        &base_out,
        &out_depth,
        "Auto-Pan changing depth should affect output",
    );

    let mut m = ModEffectNode::default();
    m.mode = 4.0;
    m.rate = 1.0;
    m.depth = 2.0;
    m.mix = 1.0;
    let out_mix = run_fx_pipeline(m);
    assert_buffers_differ(
        &base_out,
        &out_mix,
        "Auto-Pan changing mix should affect output",
    );
}
