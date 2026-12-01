use std::path::PathBuf;

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{ExecutionUnit, GraphMessage, LoopMode, NodeId as EngineNodeId},
};
use crossbeam_channel::{Receiver, Sender, unbounded};
use tonarack::audio::decoder::decode_audio_file;
use uuid::Uuid;

fn setup_sampler_test(
    audio_file: &str,
) -> (
    AudioThreadState,
    Sender<AudioCommand>,
    Receiver<AudioCommand>,
    EngineNodeId,
    usize, // total frames
) {
    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if !path.join("assets/audio").exists() {
        path.pop();
        path.pop();
    }
    path.push(audio_file);

    assert!(path.exists(), "Audio file not found at: {}", path.display());

    let decoded = decode_audio_file(&path).unwrap();
    let total_frames = decoded.samples.len() / decoded.channels.max(1) as usize;

    // Use deterministic Uuids
    let sampler_id = EngineNodeId(Uuid::from_u128(1));
    let sampler_node = audio_engine::modules::sampler::SamplerNode::new(8);
    tx.send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler_node)))
        .unwrap();

    let output_id = EngineNodeId(Uuid::from_u128(2));
    let output_node = audio_engine::modules::output::OutputNode::default();
    tx.send(AudioCommand::SpawnNode(output_id, Box::new(output_node)))
        .unwrap();

    tx.send(AudioCommand::SetMasterOutput(Some(output_id)))
        .unwrap();

    let wire = audio_engine::commands::RenderWire {
        source: sampler_id,
        source_port: 0,
        target: output_id,
        target_port: 0,
        feedback: false,
    };

    tx.send(AudioCommand::UpdateTopology {
        wires: vec![wire],
        execution_order: vec![
            vec![ExecutionUnit::Node(sampler_id)],
            vec![ExecutionUnit::Node(output_id)],
        ],
        definitions: Vec::default(),
        modulations: std::vec::Vec::new(),
    })
    .unwrap();

    // Load Sample Data
    tx.send(AudioCommand::SendNodeMessage(
        sampler_id,
        GraphMessage::LoadSample {
            note: 60, // Root note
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

    // Warm up
    let mut out_buf = vec![0.0; 1024];
    for _ in 0..10 {
        audio_state.process(&mut out_buf, None, &rx);
    }

    (audio_state, tx, rx, sampler_id, total_frames)
}

#[test]
fn test_sampler_basic_playback() {
    let (mut audio_state, tx, rx, sampler_id, _) = setup_sampler_test("assets/audio/test_beep.wav");

    let note_on = audio_engine::events::TimedMidiEvent {
        timing: 0,
        event: audio_engine::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };
    tx.send(AudioCommand::InjectMidi(sampler_id, vec![note_on]))
        .unwrap();

    let mut out_buf = vec![0.0; 512 * 2];
    let mut max_amp: f32 = 0.0;

    for _ in 0..50 {
        audio_state.process(&mut out_buf, None, &rx);
        for &s in &out_buf {
            max_amp = max_amp.max(s.abs());
        }
    }

    println!("Max Amplitude: {max_amp}");
    assert!(max_amp > 0.01, "Sampler should produce audio after trigger");
}

#[test]
fn test_sampler_looping_forward() {
    let (mut audio_state, tx, rx, sampler_id, total_frames) =
        setup_sampler_test("assets/audio/test_beep.wav");
    println!("Total frames: {total_frames}");

    tx.send(AudioCommand::SendNodeMessage(
        sampler_id,
        GraphMessage::SetLoopMode(LoopMode::Forward),
    ))
    .unwrap();

    tx.send(AudioCommand::InjectMidi(
        sampler_id,
        vec![audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }],
    ))
    .unwrap();

    let mut out_buf = vec![0.0; 512 * 2];
    let mut silence_count = 0;
    let mut total_blocks = 0;

    for _ in 0..200 {
        audio_state.process(&mut out_buf, None, &rx);
        let mut block_max: f32 = 0.0;
        for &s in &out_buf {
            block_max = block_max.max(s.abs());
        }
        if block_max < 0.001 {
            silence_count += 1;
        }
        total_blocks += 1;
    }

    println!("Silence blocks: {silence_count}/{total_blocks}");
    assert!(
        silence_count < total_blocks / 2,
        "Sampler should keep playing in loop mode"
    );
}

#[test]
fn test_sampler_reverse() {
    let (mut audio_state, tx, rx, sampler_id, _) = setup_sampler_test("assets/audio/test_beep.wav");

    tx.send(AudioCommand::SendNodeMessage(
        sampler_id,
        GraphMessage::SetLoopMode(LoopMode::Reverse),
    ))
    .unwrap();

    tx.send(AudioCommand::InjectMidi(
        sampler_id,
        vec![audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }],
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
    assert!(
        max_amp > 0.01,
        "Sampler should produce audio in reverse mode"
    );
}

#[test]
fn test_sampler_param_modulation() {
    let (mut audio_state, tx, rx, sampler_id, _) = setup_sampler_test("assets/audio/test_beep.wav");

    tx.send(AudioCommand::InjectMidi(
        sampler_id,
        vec![audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }],
    ))
    .unwrap();

    // Modulate Pitch
    tx.send(AudioCommand::UpdateParam(
        sampler_id,
        "pitch_semitones".to_string().into(),
        12.0,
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
    assert!(
        max_amp > 0.01,
        "Sampler should produce audio with pitch modulation"
    );
}

#[test]
fn test_sampler_slicing() {
    let (mut audio_state, tx, rx, sampler_id, total_frames) =
        setup_sampler_test("assets/audio/rock_sub_beat_120bpm.mp3");

    let quarter = total_frames / 4;
    let slices = vec![
        (0, quarter),
        (quarter, quarter * 2),
        (quarter * 2, quarter * 3),
        (quarter * 3, total_frames),
    ];

    tx.send(AudioCommand::SendNodeMessage(
        sampler_id,
        GraphMessage::SetSlices {
            slices: slices
                .into_iter()
                .map(|(a, b)| (a as f32, b as f32))
                .collect(),
        },
    ))
    .unwrap();

    println!("Triggering Slice 0 (Note 60)");
    tx.send(AudioCommand::InjectMidi(
        sampler_id,
        vec![audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }],
    ))
    .unwrap();

    let mut out_buf = vec![0.0; 512 * 2];
    let mut max_amp: f32 = 0.0;

    // Process a bit
    // Process a bit (allow for some silence at start)
    for _ in 0..200 {
        audio_state.process(&mut out_buf, None, &rx);
        let mut block_max: f32 = 0.0;
        for &s in &out_buf {
            block_max = block_max.max(s.abs());
        }
        max_amp = max_amp.max(block_max);
        if max_amp > 0.01 {
            break;
        }
    }

    assert!(max_amp > 0.01, "Slice 0 should produce audio");

    // Stop note
    tx.send(AudioCommand::InjectMidi(
        sampler_id,
        vec![audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        }],
    ))
    .unwrap();

    // Process decay
    for _ in 0..10 {
        audio_state.process(&mut out_buf, None, &rx);
    }

    // Trigger Slice 2 (Note 62)
    println!("Triggering Slice 2 (Note 62)");
    tx.send(AudioCommand::InjectMidi(
        sampler_id,
        vec![audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOn {
                channel: 0,
                note: 62,
                velocity: 1.0,
            },
        }],
    ))
    .unwrap();

    let mut max_amp_2: f32 = 0.0;
    for _ in 0..200 {
        audio_state.process(&mut out_buf, None, &rx);
        let mut block_max: f32 = 0.0;
        for &s in &out_buf {
            block_max = block_max.max(s.abs());
        }
        max_amp_2 = max_amp_2.max(block_max);
        if max_amp_2 > 0.01 {
            break;
        }
    }
    assert!(max_amp_2 > 0.01, "Slice 2 should produce audio");
}
