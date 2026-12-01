use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, LoopMode, NodeId},
    modules::{
        distortion::DistortionNode, reverb::ReverbNode, sampler::SamplerNode,
        sequencer::SequencerNode,
    },
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_melody_rendering_scenario() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let dist_id = NodeId::new();
    let reverb_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn nodes
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq");

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.005;
    sampler.decay = 0.1;
    sampler.sustain = 0.8;
    sampler.release = 0.1;
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("spawn sampler");

    let distortion = DistortionNode {
        mode: 1.0, // Overdrive
        drive: 4.0,
        mix: 0.4,
        gain: 0.9,
        ..DistortionNode::default()
    };
    sender
        .send(AudioCommand::SpawnNode(dist_id, Box::new(distortion)))
        .expect("spawn distortion");

    let reverb = ReverbNode {
        mode: 0.0,   // FDN
        decay: 0.85, // Long decay tail
        mix: 0.4,
        ..ReverbNode::default()
    };
    sender
        .send(AudioCommand::SpawnNode(reverb_id, Box::new(reverb)))
        .expect("spawn reverb");

    // Update topology: Sequencer -> Sampler -> Distortion -> Reverb -> Output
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
                    target: dist_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: dist_id,
                    source_port: 0,
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(dist_id)],
                vec![ExecutionUnit::Node(reverb_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (dist_id, DistortionNode::default().definition()),
                (reverb_id, ReverbNode::default().definition()),
            ],
        })
        .expect("topology");

    // Load sample into sampler mapping to all notes
    let mut sample_data = vec![0.0f32; 22050]; // 0.5s of sine wave
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate).sin() * 0.5;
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

    // Configure transport
    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0, // 1 beat = 0.5s
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

    // Melody: C4→E4→G4 at beats 0/0.5/1.0, each 0.4 beats long.
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    // C4
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 0.4,
        velocity: 0.8,
        probability: 1.0,
        ..Default::default()
    });
    // E4
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        // Steps are in 16th notes: 4 steps = 1 beat.
        // At 120BPM: step 0.0 = beat 0, step 2.0 = beat 0.5, step 4.0 = beat 1.0.
        step: 2.0,
        note: 64,
        duration: 2.0,
        velocity: 0.8,
        probability: 1.0,
        ..Default::default()
    });
    // G4
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 4.0,
        note: 67,
        duration: 2.0,
        velocity: 0.8,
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
        .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
        .expect("master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    // Render 1.5 seconds of audio
    let output = context.render(1.5, |_| {});

    // Verification
    assert!(!output.is_empty(), "Output should not be empty");

    // Ensure all samples are finite and not NaN
    for (i, &s) in output.iter().enumerate() {
        assert!(s.is_finite(), "Non-finite sample at index {i}: {s}");
        assert!(!s.is_nan(), "NaN sample at index {i}: {s}");
    }

    // Ensure overall output is non-silent
    let max_amp = output.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_amp > 0.05,
        "Rendered output is too quiet, max amplitude: {max_amp}"
    );

    // Verify the decay tail in the last 0.3 seconds (from 1.2s to 1.5s)
    // 1.2s to 1.5s is samples 1.2 * 44100 to 1.5 * 44100 = 52920 to 66150
    let tail_start_sample = (1.2 * sample_rate) as usize;
    let tail_samples = &output[tail_start_sample..];
    let tail_max_amp = tail_samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        tail_max_amp > 0.001,
        "Reverb decay tail is silent or too quiet in last 0.3s (max amplitude: {tail_max_amp})"
    );
}
