#![cfg(feature = "std")]
use tonband::{
    commands::AudioCommand,
    engine::{AudioThreadState, CommandReceiver},
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::synth::SynthNode,
};

struct EmptyCommandReceiver;

impl CommandReceiver for EmptyCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_global_polyphony_limit_enforcement() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node1_id = NodeId::new();
    let node2_id = NodeId::new();

    tx.send(AudioCommand::SpawnNode(
        node1_id,
        Box::new(SynthNode::new(4)),
    ))
    .unwrap();
    tx.send(AudioCommand::SpawnNode(
        node2_id,
        Box::new(SynthNode::new(4)),
    ))
    .unwrap();

    tx.send(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: vec![
            vec![tonband::graph::ExecutionUnit::Node(node1_id)],
            vec![tonband::graph::ExecutionUnit::Node(node2_id)],
        ],
        definitions: vec![],
    })
    .unwrap();

    engine.process_incoming_commands(&rx);

    engine.max_global_voices = 2;

    tx.send(AudioCommand::InjectMidi(
        node1_id,
        vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 64,
                    velocity: 1.0,
                },
            },
        ],
    ))
    .unwrap();

    tx.send(AudioCommand::InjectMidi(
        node2_id,
        vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 67,
                    velocity: 1.0,
                },
            },
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 71,
                    velocity: 1.0,
                },
            },
        ],
    ))
    .unwrap();

    engine.process_incoming_commands(&rx);

    engine.realtime_safety_checks = false;

    let mut outputs = vec![0.0; 256];
    let empty_receiver = EmptyCommandReceiver;
    engine.process(&mut outputs, None, &empty_receiver);

    let mut total_voices = 0;
    for node in engine.nodes.iter().flatten() {
        total_voices += node.active_voices();
    }

    assert_eq!(total_voices, 2);
}

#[test]
fn test_full_band_polyphony_preserves_single_voice_sampler_phrase() {
    use std::sync::Arc;

    use tonband::modules::{poly_synth::PolySynthNode, sampler::SamplerNode};

    const SAMPLE_RATE_HZ: f64 = 44_100.0;
    const SAMPLER_PHRASE_NOTE: u8 = 36;
    const CHORD_PAD_COUNT: usize = 5;
    const VOICES_PER_PAD: usize = 4;
    const CONSTRAINED_GLOBAL_CAP: usize = 8;

    let spawn_band_with_vocal = |cap_override: Option<usize>| -> AudioThreadState {
        let mut engine = AudioThreadState::new(2, SAMPLE_RATE_HZ);
        engine.realtime_safety_checks = false;
        let (tx, rx) = crossbeam_channel::unbounded();

        let vocal_id = NodeId::new();
        tx.send(AudioCommand::SpawnNode(
            vocal_id,
            Box::new(SamplerNode::default()),
        ))
        .expect("spawn vocal sampler");
        let mut order = vec![vec![tonband::graph::ExecutionUnit::Node(vocal_id)]];

        let mut pad_ids = Vec::with_capacity(CHORD_PAD_COUNT);
        for _ in 0..CHORD_PAD_COUNT {
            let pid = NodeId::new();
            tx.send(AudioCommand::SpawnNode(
                pid,
                Box::new(PolySynthNode::new(8)),
            ))
            .expect("spawn chord pad");
            order.push(vec![tonband::graph::ExecutionUnit::Node(pid)]);
            pad_ids.push(pid);
        }
        tx.send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: order,
            definitions: vec![],
        })
        .expect("update topology");

        // 4-second sustained mono vocal phrase buffer on SAMPLER_PHRASE_NOTE.
        let phrase_pcm: Vec<f32> = (0..176_400)
            .map(|i| 0.4 * (std::f32::consts::TAU * 349.23 * (i as f32) / 44_100.0).sin())
            .collect();
        tx.send(AudioCommand::LoadSample {
            node_id: vocal_id,
            note: SAMPLER_PHRASE_NOTE,
            data: Arc::new(phrase_pcm),
            sample_rate: Some(SAMPLE_RATE_HZ as f32),
            channels: Some(1),
            base_bpm: None,
            layer: 0,
        })
        .expect("load vocal phrase");
        tx.send(AudioCommand::InjectMidi(
            vocal_id,
            vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 1,
                    note: SAMPLER_PHRASE_NOTE,
                    velocity: 0.85,
                },
            }],
        ))
        .expect("trigger vocal phrase");

        // Trigger 5 × 4 = 20 simultaneous chord voices alongside the 1-voice vocal phrase (21 total > 16).
        for (p_idx, &pid) in pad_ids.iter().enumerate() {
            let base = 48_u8 + (p_idx as u8) * 3;
            let notes: Vec<TimedMidiEvent> = (0..VOICES_PER_PAD)
                .map(|k| TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: base + (k as u8) * 4,
                        velocity: 0.8,
                    },
                })
                .collect();
            tx.send(AudioCommand::InjectMidi(pid, notes))
                .expect("trigger chord pad");
        }
        engine.process_incoming_commands(&rx);
        if let Some(cap) = cap_override {
            engine.max_global_voices = cap;
        }
        let mut out = vec![0.0_f32; 512];
        for _ in 0..8 {
            engine.process(&mut out, None, &EmptyCommandReceiver);
        }
        engine
    };

    let sampler_voices = |engine: &AudioThreadState| -> u32 {
        engine
            .nodes
            .iter()
            .flatten()
            .find(|n| n.as_any().is::<SamplerNode>())
            .expect("vocal sampler present")
            .active_voices()
    };

    // 1. Default studio/offline MAX_GLOBAL_VOICES keeps all 21 full-band + vocal voices alive.
    let studio_engine = spawn_band_with_vocal(None);
    let studio_total: u32 = studio_engine
        .nodes
        .iter()
        .flatten()
        .map(|n| n.active_voices())
        .sum();
    assert_eq!(
        sampler_voices(&studio_engine),
        1,
        "sustained vocal phrase must never drop out"
    );
    assert_eq!(
        studio_total,
        (CHORD_PAD_COUNT * VOICES_PER_PAD + 1) as u32,
        "desktop MAX_GLOBAL_VOICES must sustain a 21-voice full-band chorus without voice theft"
    );

    // 2. Under a tight voice cap (8), polyphonic chord pads shed surplus voices before any 1-voice track.
    let capped_engine = spawn_band_with_vocal(Some(CONSTRAINED_GLOBAL_CAP));
    let capped_total: u32 = capped_engine
        .nodes
        .iter()
        .flatten()
        .map(|n| n.active_voices())
        .sum();
    assert!(
        capped_total <= CONSTRAINED_GLOBAL_CAP as u32,
        "expected capped_total <= {CONSTRAINED_GLOBAL_CAP}, got {capped_total}"
    );
    assert_eq!(
        sampler_voices(&capped_engine),
        1,
        "global voice limiter must shed multi-voice chord pads before killing a 1-voice sustained phrase"
    );
}
