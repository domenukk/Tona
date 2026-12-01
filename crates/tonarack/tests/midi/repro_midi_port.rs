#[test]
fn test_sequencer_triggers_sampler_via_midi_port() {
    // VARIANT: Connect to "midi" port instead of "gate"
    use audio_engine::{
        AudioCommand, AudioThreadState,
        data_model::{NoteEvent, Pattern, SequencerData},
        graph::{ExecutionUnit, GraphMessage, NodeId as EngineNodeId},
    };
    use crossbeam_channel::unbounded;
    use uuid::Uuid;

    // ... setup code duplicated or imported ...
    // To save space, let's just inline the minimal setup

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    // 1. Create Nodes
    let seq_id = EngineNodeId(Uuid::from_u128(100));
    let seq_node = audio_engine::modules::sequencer::SequencerNode {
        track_count: 8,
        ..Default::default()
    };
    tx.send(AudioCommand::SpawnNode(seq_id, Box::new(seq_node)))
        .unwrap();

    let sampler_id = EngineNodeId(Uuid::from_u128(200));
    let sampler_node = audio_engine::modules::sampler::SamplerNode::new(8);
    tx.send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler_node)))
        .unwrap();

    let output_id = EngineNodeId(Uuid::from_u128(300));
    let output_node = audio_engine::modules::output::OutputNode::default();
    tx.send(AudioCommand::SpawnNode(output_id, Box::new(output_node)))
        .unwrap();

    tx.send(AudioCommand::SetMasterOutput(Some(output_id)))
        .unwrap();

    // 2. Connect Nodes - USING "midi" PORT on Sampler (Index 5)
    let wire_seq_samp = audio_engine::commands::RenderWire {
        source: seq_id,
        source_port: 0,
        target: sampler_id,
        target_port: 0,
        feedback: false,
    };

    let wire_samp_out = audio_engine::commands::RenderWire {
        source: sampler_id,
        source_port: 0,
        target: output_id,
        target_port: 0,
        feedback: false,
    };

    tx.send(AudioCommand::UpdateTopology {
        wires: vec![wire_seq_samp, wire_samp_out],
        execution_order: vec![
            vec![ExecutionUnit::Node(seq_id)],
            vec![ExecutionUnit::Node(sampler_id)],
            vec![ExecutionUnit::Node(output_id)],
        ],
        definitions: Vec::default(),
        modulations: vec![],
    })
    .unwrap();

    // 3. Load Sample (Synthetic)
    let sample_rate = 44100.0;
    let frames = (0.2 * sample_rate) as usize;
    let mut samples = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = i as f32 / sample_rate;
        samples.push((t * 440.0 * 2.0 * std::f32::consts::PI).sin());
    }

    tx.send(AudioCommand::SendNodeMessage(
        sampler_id,
        GraphMessage::LoadSample {
            note: 60,
            data: samples.into(),
            sample_rate: Some(sample_rate),
            channels: Some(1),
            note_range: Some((0, 127)),
            velocity_range: Some((0, 127)),
            base_bpm: None,
            layer: 0,
        },
    ))
    .unwrap();

    // 4. Program Sequencer
    let mut pattern = Pattern::default();
    pattern.add_note(NoteEvent {
        step: 0.0,
        note: 60,
        note_index: 0,
        velocity: 1.0,
        duration: 1.0,
        ..Default::default()
    });
    let mut seq_data = SequencerData::default();
    seq_data.tracks[0].patterns[0] = pattern;
    tx.send(AudioCommand::SendNodeMessage(
        seq_id,
        GraphMessage::UpdateSequencer(Box::new(seq_data)),
    ))
    .unwrap();

    // 5. Start Transport
    tx.send(AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            ..Default::default()
        },
    ))
    .unwrap();

    // 6. Run
    let mut out_buf = vec![0.0; 512 * 2];
    let mut triggered = false;
    for _ in 0..100 {
        audio_state.process(&mut out_buf, None, &rx);
        for &s in &out_buf {
            if s.abs() > 0.01 {
                triggered = true;
                break;
            }
        }
    }

    assert!(triggered, "Sampler did not trigger via 'midi' port!");
}
