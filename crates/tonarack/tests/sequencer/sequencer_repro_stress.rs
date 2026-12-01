use audio_engine::{
    AudioCommand, AudioThreadState,
    data_model::{NoteEvent, Pattern, SequencerData},
    graph::{ExecutionUnit, GraphMessage, NodeId as EngineNodeId},
};
use crossbeam_channel::unbounded;
use uuid::Uuid;

#[test]
fn test_sequencer_stress_repro() {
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

    // 2. Connect Nodes
    // Connect Sequencer Track 0 -> Sampler Gate (or Midi)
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

    // 3. Load Sample (Short click for clear transient)
    let sample_rate = 44100.0;
    let frames = (0.05 * sample_rate) as usize; // 50ms
    let mut samples = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = i as f32 / sample_rate;
        // High freq beep
        samples.push((t * 880.0 * 2.0 * std::f32::consts::PI).sin());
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

    // 4. Program Sequencer (High Density)
    // 16th notes everywhere
    let mut pattern = Pattern::default();
    for i in 0..16 {
        pattern.add_note(NoteEvent {
            step: i as f32 * 2.0, // Every 2 steps (8th notes)
            note: 60,
            note_index: 0,
            duration: 0.5, // Short
            velocity: 1.0,
            ..Default::default()
        });
    }
    // Add some rapid fire notes
    pattern.add_note(NoteEvent {
        step: 30.0,
        note: 60,
        note_index: 0,
        duration: 0.25,
        velocity: 1.0,
        ..Default::default()
    });
    pattern.add_note(NoteEvent {
        step: 30.5,
        note: 60,
        note_index: 0,
        duration: 0.25,
        velocity: 1.0,
        ..Default::default()
    });
    pattern.add_note(NoteEvent {
        step: 31.0,
        note: 60,
        note_index: 0,
        duration: 0.25,
        velocity: 1.0,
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
            bpm: 180.0, // Fast
            ..Default::default()
        },
    ))
    .unwrap();

    // 6. Run and Analyze
    let mut out_buf = vec![0.0; 128 * 2]; // Use 128 to match SamplerNode limit
    let mut triggers_detected = 0;
    let mut was_silent = true;
    let threshold = 0.05;

    // Run for 4 seconds (approx 1400 blocks at 128 frames @ 44.1k)
    for _ in 0..1600 {
        out_buf.fill(0.0);
        audio_state.process(&mut out_buf, None, &rx);

        // Simple peak detection
        let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

        if max > threshold {
            if was_silent {
                triggers_detected += 1;
                was_silent = false;
            }
        } else {
            was_silent = true;
        }
    }

    println!("Detected {triggers_detected} triggers");

    assert!(
        triggers_detected > 25,
        "Too few triggers detected! Potential MIDI loss. Got {triggers_detected}"
    );
}
