use std::path::PathBuf;

use audio_engine::{
    AudioCommand, AudioThreadState,
    data_model::{NoteEvent, Pattern, SequencerData},
    graph::{ExecutionUnit, GraphMessage, NodeId as EngineNodeId},
};
use crossbeam_channel::{Receiver, Sender, unbounded};
use tonarack::audio::decoder::decode_audio_file;
use uuid::Uuid;

// --- Setup Helper ---
fn setup_integration_test(
    audio_file: &str,
) -> (
    AudioThreadState,
    Sender<AudioCommand>,
    Receiver<AudioCommand>,
    EngineNodeId, // Sequencer ID
    EngineNodeId, // Sampler ID
) {
    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if !path.join("assets/audio").exists() {
        path.pop();
        path.pop();
    }

    // We expect assets at workspace root
    // No-op if check removed

    let full_path = path.join(audio_file);
    if !full_path.exists() {
        // Fallback for different CWD
        let alt_path = PathBuf::from(".").join(audio_file);
        if alt_path.exists() {
            // use relative
        } else {
            panic!(
                "Audio file not found at: {} or {}",
                full_path.display(),
                alt_path.display()
            );
        }
    }

    let decoded = decode_audio_file(&full_path).unwrap();

    // 1. Create Nodes
    let seq_id = EngineNodeId(Uuid::from_u128(100));
    let seq_node = audio_engine::modules::sequencer::SequencerNode {
        track_count: 16, // Match SequencerData::default() to avoid disconnects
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
    // Sequencer (midi_out_0) -> Sampler (midi)
    let wire_seq_samp = audio_engine::commands::RenderWire {
        source: seq_id,
        source_port: 0,
        target: sampler_id,
        target_port: 0,
        feedback: false,
    };

    // Sampler (out) -> Output (in)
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

    // 3. Load Sample
    tx.send(AudioCommand::SendNodeMessage(
        sampler_id,
        GraphMessage::LoadSample {
            note: 60,
            data: decoded.samples.into(),
            sample_rate: Some(decoded.sample_rate as f32),
            channels: Some(decoded.channels as usize),
            note_range: Some((0, 127)),
            velocity_range: Some((0, 127)),
            base_bpm: None,
            layer: 0,
        },
    ))
    .unwrap();

    // 4. Start Transport - REMOVED (Callers must start it)
    // tx.send(AudioCommand::UpdateTransport(...)).unwrap();

    // Warm up (Audio Engine processing without transport moving if not playing)
    let mut out_buf = vec![0.0; 512];
    for _ in 0..10 {
        audio_state.process(&mut out_buf, None, &rx);
    }

    (audio_state, tx, rx, seq_id, sampler_id)
}

#[test]
fn test_sequencer_triggers_sampler() {
    // Use synthetic sample for deterministic behavior
    let sample_rate = 44100.0;
    let duration_s = 0.2;
    let frames = (duration_s * sample_rate) as usize;
    let mut samples = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = i as f32 / sample_rate;
        samples.push((t * 440.0 * 2.0 * std::f32::consts::PI).sin());
    }

    let (mut audio_state, tx, rx, seq_id, sampler_id) =
        setup_integration_test("assets/audio/test_beep.wav"); // Arg ignored effectively but needed for setup

    // Overwrite sample in Sampler
    tx.send(AudioCommand::SendNodeMessage(
        sampler_id,
        GraphMessage::LoadSample {
            note: 60,
            data: samples.clone().into(), // Clone for verify logic if needed, or just move
            sample_rate: Some(sample_rate),
            channels: Some(1),
            note_range: Some((0, 127)),
            velocity_range: Some((0, 127)),
            base_bpm: None,
            layer: 0,
        },
    ))
    .unwrap();

    // Set Fast Release on Sampler to ensure gaps
    tx.send(AudioCommand::UpdateParam(
        sampler_id,
        "release".to_string().into(),
        0.01,
    ))
    .unwrap();

    let mut pattern = Pattern::default();
    for step in (0..32).step_by(4) {
        pattern.add_note(NoteEvent {
            step: step as f32,
            note: 60,
            note_index: 0,
            velocity: 1.0,
            duration: 1.0,
            ..Default::default()
        });
    }

    // Create SequencerData
    let mut seq_data = SequencerData::default();
    seq_data.tracks[0].patterns = vec![
        pattern,
        Pattern::default(),
        Pattern::default(),
        Pattern::default(),
    ];

    // Send Update
    tx.send(AudioCommand::SendNodeMessage(
        seq_id,
        GraphMessage::UpdateSequencer(Box::new(seq_data)),
    ))
    .unwrap();

    // Start Transport
    tx.send(AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            ..Default::default()
        },
    ))
    .unwrap();

    let mut out_buf = vec![0.0; 512 * 2]; // Stereo

    // Detection logic
    let mut triggered_count = 0;
    let mut in_note = false;
    let mut silence_counter = 0;

    println!(
        "Synthetic samples: {}, Rate: {}, Channels: 1",
        samples.len(),
        sample_rate
    );
    assert!(!samples.is_empty(), "Audio samples cannot be empty");

    // Run for ~400 blocks (approx 4s) to capture multiple notes
    for i in 0..400 {
        // Clear buffer before processing
        out_buf.fill(0.0);
        audio_state.process(&mut out_buf, None, &rx);
        let mut block_max: f32 = 0.0;
        for &s in &out_buf {
            block_max = block_max.max(s.abs());
        }

        if block_max > 0.01 {
            if !in_note {
                println!("Note detected at block {i}");
                triggered_count += 1;
                in_note = true;
                silence_counter = 0;
            }
        } else {
            silence_counter += 1;
            // If silent for 10 blocks (~100ms), assume note ended
            if silence_counter > 10 {
                in_note = false;
            }
        }
    }

    println!("Total Notes Triggered: {triggered_count}");
    assert!(
        triggered_count >= 3,
        "Sequencer should have triggered multiple notes. Count: {triggered_count}"
    );
}

#[test]
fn test_sequencer_mute_silences_sampler() {
    let (mut audio_state, tx, rx, seq_id, _) = setup_integration_test("assets/audio/test_beep.wav");

    // 1. Program Sequencer Pattern
    let mut pattern = Pattern::default();
    pattern.add_note(NoteEvent {
        step: 0.0, // Every step 0 of pattern
        note: 60,
        note_index: 0,
        velocity: 1.0,
        duration: 1.0,
        ..Default::default()
    });

    let mut seq_data = SequencerData::default();
    seq_data.tracks[0].patterns = vec![
        pattern,
        Pattern::default(),
        Pattern::default(),
        Pattern::default(),
    ];
    seq_data.tracks[0].muted = true; // MUTE TRACK 0

    tx.send(AudioCommand::SendNodeMessage(
        seq_id,
        GraphMessage::UpdateSequencer(Box::new(seq_data)),
    ))
    .unwrap();

    // Start Transport
    tx.send(AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            ..Default::default()
        },
    ))
    .unwrap();

    let mut out_buf = vec![0.0; 512 * 2];
    let mut max_amp: f32 = 0.0;

    for _ in 0..50 {
        audio_state.process(&mut out_buf, None, &rx);
        for &s in &out_buf {
            max_amp = max_amp.max(s.abs());
        }
    }

    println!("Max Amplitude (Muted): {max_amp}");
    assert!(
        max_amp < 0.001,
        "Muted sequencer track should NOT trigger sampler"
    );
}
