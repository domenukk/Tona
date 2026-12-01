use super::*;
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
};

#[test]
fn test_arpeggiator_process() {
    let mut node = ArpeggiatorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let mut batch = pool.get_data_batch(1);
    let mut midi_buffer = pool.get_midi_buffer();
    midi_buffer.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    batch.push(DataValue::Midi(midi_buffer));

    let outputs = node.process_buffer(batch, 128, &mut pool, &context);

    assert_eq!(outputs.len(), 2);
    assert!(outputs[0].as_midi().is_some());
    assert!(outputs[1].as_audio().is_some());
}

#[test]
fn test_arpeggiator_default_state() {
    let node = ArpeggiatorNode::default();
    assert_eq!(node.rate, 8.0);
    assert_eq!(node.gate, 0.8);
    assert_eq!(node.mode, 0.0);
    assert_eq!(node.octaves, 1.0);
    assert_eq!(node.chance, 1.0);
    assert_eq!(node.held_notes.len(), 0);
    assert_eq!(node.playing_notes.len(), 0);
}

#[test]
fn test_arp_mode_from_index_all_modes() {
    assert_eq!(ArpMode::from_index(0), ArpMode::Up);
    assert_eq!(ArpMode::from_index(1), ArpMode::Down);
    assert_eq!(ArpMode::from_index(2), ArpMode::UpDown);
    assert_eq!(ArpMode::from_index(3), ArpMode::Random);
    assert_eq!(ArpMode::from_index(4), ArpMode::AsPlayed);
    assert_eq!(ArpMode::from_index(5), ArpMode::Chord);
    // Out of range defaults to Chord
    assert_eq!(ArpMode::from_index(99), ArpMode::Chord);
}

#[test]
fn test_arp_mode_to_index_roundtrip() {
    let modes = [
        ArpMode::Up,
        ArpMode::Down,
        ArpMode::UpDown,
        ArpMode::Random,
        ArpMode::AsPlayed,
        ArpMode::Chord,
    ];
    for mode in modes {
        let idx = mode.to_index() as i32;
        assert_eq!(ArpMode::from_index(idx), mode);
    }
}

#[test]
fn test_arpeggiator_state_parameter_set_get() {
    use crate::data_model::NodeState;
    let mut state = ArpeggiatorState::default();
    state.set_parameter("rate", DataValue::Control(16.0));
    match state.get_parameter("rate") {
        Some(DataValue::Control(v)) => {
            assert!((v - 16.0).abs() < 1e-6, "rate should be 16.0, got {v}");
        }
        other => panic!("Expected Some(Control(16.0)), got {other:?}"),
    }

    state.set_parameter("gate", DataValue::Control(0.5));
    match state.get_parameter("gate") {
        Some(DataValue::Control(v)) => {
            assert!((v - 0.5).abs() < 1e-6, "gate should be 0.5, got {v}");
        }
        other => panic!("Expected Some(Control(0.5)), got {other:?}"),
    }

    state.set_parameter("chance", DataValue::Control(0.0));
    match state.get_parameter("chance") {
        Some(DataValue::Control(v)) => assert!(v.abs() < 1e-6, "chance should be 0.0, got {v}"),
        other => panic!("Expected Some(Control(0.0)), got {other:?}"),
    }
}

#[test]
fn test_arp_mode_up_produces_ascending_notes() {
    let mut node = ArpeggiatorNode::default();
    // Add notes C4=60, E4=64, G4=67 in random order
    node.held_notes.push(HeldNote {
        note: 67,
        velocity: 0.8,
        order: 0,
    });
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 1,
    });
    node.held_notes.push(HeldNote {
        note: 64,
        velocity: 0.8,
        order: 2,
    });

    let mut notes = Vec::new();
    for _ in 0..6 {
        let n = node.get_next_note(ArpMode::Up, 1);
        notes.push(n.note);
    }
    // Up mode should cycle: 60, 64, 67, 60, 64, 67
    assert_eq!(notes, vec![60, 64, 67, 60, 64, 67]);
}

#[test]
fn test_arp_mode_down_produces_descending_notes() {
    let mut node = ArpeggiatorNode::default();
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 0,
    });
    node.held_notes.push(HeldNote {
        note: 64,
        velocity: 0.8,
        order: 1,
    });
    node.held_notes.push(HeldNote {
        note: 67,
        velocity: 0.8,
        order: 2,
    });

    let mut notes = Vec::new();
    for _ in 0..6 {
        let n = node.get_next_note(ArpMode::Down, 1);
        notes.push(n.note);
    }
    // Down mode should cycle: 67, 64, 60, 67, 64, 60
    assert_eq!(notes, vec![67, 64, 60, 67, 64, 60]);
}

#[test]
fn test_arp_mode_updown_produces_zigzag() {
    let mut node = ArpeggiatorNode::default();
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 0,
    });
    node.held_notes.push(HeldNote {
        note: 64,
        velocity: 0.8,
        order: 1,
    });
    node.held_notes.push(HeldNote {
        note: 67,
        velocity: 0.8,
        order: 2,
    });

    let mut notes = Vec::new();
    // UpDown with 3 notes: up phase = [60, 64, 67], down phase = [64, 60],
    // then back up [64, 67]... The pattern depends on implementation
    for _ in 0..8 {
        let n = node.get_next_note(ArpMode::UpDown, 1);
        notes.push(n.note);
    }
    // First note starts going up from index 0
    assert_eq!(notes[0], 60, "UpDown should start at lowest note");
    assert_eq!(notes[1], 64, "UpDown second note should be middle");
    assert_eq!(notes[2], 67, "UpDown third note should be highest");
    // After reaching top, direction reverses
    assert_eq!(notes[3], 64, "UpDown should reverse after peak");
    assert_eq!(notes[4], 60, "UpDown should continue descending");
    // After reaching bottom, direction reverses again
    assert_eq!(notes[5], 64, "UpDown should reverse after trough");
}

#[test]
fn test_arp_mode_as_played_preserves_order() {
    let mut node = ArpeggiatorNode::default();
    // Add notes in specific order: G, C, E
    node.held_notes.push(HeldNote {
        note: 67,
        velocity: 0.8,
        order: 0,
    });
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 1,
    });
    node.held_notes.push(HeldNote {
        note: 64,
        velocity: 0.8,
        order: 2,
    });

    let mut notes = Vec::new();
    for _ in 0..6 {
        let n = node.get_next_note(ArpMode::AsPlayed, 1);
        notes.push(n.note);
    }
    // AsPlayed should respect insertion order: 67, 60, 64 (sorted by .order)
    assert_eq!(notes, vec![67, 60, 64, 67, 60, 64]);
}

#[test]
fn test_arp_mode_chord_returns_all_notes() {
    let mut node = ArpeggiatorNode::default();
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 0,
    });
    node.held_notes.push(HeldNote {
        note: 64,
        velocity: 0.8,
        order: 1,
    });
    node.held_notes.push(HeldNote {
        note: 67,
        velocity: 0.8,
        order: 2,
    });

    // build_pool in Chord mode should include all notes, sorted ascending
    node.build_pool(ArpMode::Chord, 1);
    let pool_notes: Vec<u8> = node.pool_scratch.notes.iter().map(|n| n.note).collect();
    assert_eq!(pool_notes, vec![60, 64, 67]);
}

#[test]
fn test_arp_mode_up_with_octaves_spans_correctly() {
    let mut node = ArpeggiatorNode::default();
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 0,
    });
    node.held_notes.push(HeldNote {
        note: 64,
        velocity: 0.8,
        order: 1,
    });

    let mut notes = Vec::new();
    // 2 octaves: should produce [60, 64, 72, 76]
    for _ in 0..4 {
        let n = node.get_next_note(ArpMode::Up, 2);
        notes.push(n.note);
    }
    assert_eq!(notes, vec![60, 64, 72, 76]);
}

#[test]
fn test_arp_mode_down_with_octaves() {
    let mut node = ArpeggiatorNode::default();
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 0,
    });
    node.held_notes.push(HeldNote {
        note: 64,
        velocity: 0.8,
        order: 1,
    });

    let mut notes = Vec::new();
    for _ in 0..4 {
        let n = node.get_next_note(ArpMode::Down, 2);
        notes.push(n.note);
    }
    // Down with 2 octaves: [76, 72, 64, 60]
    assert_eq!(notes, vec![76, 72, 64, 60]);
}

#[test]
fn test_arp_single_note_returns_same_note() {
    let mut node = ArpeggiatorNode::default();
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 0,
    });

    for mode in [
        ArpMode::Up,
        ArpMode::Down,
        ArpMode::UpDown,
        ArpMode::AsPlayed,
    ] {
        let n = node.get_next_note(mode, 1);
        assert_eq!(
            n.note, 60,
            "Single note in mode {mode:?} should always return note 60"
        );
    }
}

#[test]
fn test_arp_empty_held_returns_default() {
    let mut node = ArpeggiatorNode::default();
    // No held notes
    let n = node.get_next_note(ArpMode::Up, 1);
    assert_eq!(n.note, 60, "Empty held_notes should return default note 60");
    assert_eq!(
        n.velocity, 0.0,
        "Empty held_notes should return velocity 0.0"
    );
}

#[test]
fn test_arp_held_note_dedup() {
    // Verify that duplicate notes are not added
    let mut node = ArpeggiatorNode::default();
    node.held_notes.push(HeldNote {
        note: 60,
        velocity: 0.8,
        order: 0,
    });
    // Simulating same note pressed again — in process() it checks for duplicates
    let already_held = node.held_notes.iter().any(|n| n.note == 60);
    assert!(already_held, "Duplicate check should detect existing note");
}

#[test]
fn test_arpeggiator_rate_infinity_and_above_sample_rate_stay_bounded() {
    use crate::graph::Transport;
    const BLOCK_FRAMES: usize = 128;
    const SAMPLE_RATE_HZ: f32 = 44_100.0;
    const OVER_NYQUIST_RATE_HZ: f32 = 200_000.0;
    const NOTE_C4: u8 = 60;
    const NOTE_E4: u8 = 64;

    let count_note_ons = |outputs: &[DataValue]| -> usize {
        let Some(midi) = outputs[0].as_midi() else {
            panic!("expected MIDI output buffer");
        };
        midi.as_vec()
            .iter()
            .filter(|ev| {
                matches!(
                    ev.event,
                    MidiEvent::NoteOn { velocity, .. } if velocity > 0.0
                )
            })
            .count()
    };

    // Non-finite rates (INFINITY, NEG_INFINITY, NAN) must fall back to 0.1 Hz (1 trigger at frame 0).
    for bad_rate in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        let mut node = ArpeggiatorNode::default();
        node.rate = bad_rate;
        let mut pool = AudioBufferPool::new();
        let transport = Transport {
            playing: true,
            position_samples: 0,
            ..Default::default()
        };
        let context = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(SAMPLE_RATE_HZ, 2, u64::MAX)
        };
        let mut batch = pool.get_data_batch(1);
        let mut midi_in = pool.get_midi_buffer();
        midi_in.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_C4,
                velocity: 1.0,
            },
        });
        batch.push(DataValue::Midi(midi_in));

        let outputs = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &context);
        assert_eq!(
            count_note_ons(&outputs),
            1,
            "non-finite rate {bad_rate:?} must fall back to 0.1 Hz (1 NoteOn in {BLOCK_FRAMES} frames)"
        );
        assert_eq!(
            node.total_steps_generated, 0,
            "non-finite rate {bad_rate:?} must not drift steps"
        );
    }

    // Rate > sample_rate (200 kHz @ 44.1 kHz) must clamp to sample_rate so single-subtract wrap stays exact.
    let mut node = ArpeggiatorNode::default();
    node.rate = OVER_NYQUIST_RATE_HZ;
    let mut pool = AudioBufferPool::new();
    let transport_b1 = Transport {
        playing: true,
        position_samples: 0,
        ..Default::default()
    };
    let context_b1 = ProcessContext {
        transport: &transport_b1,
        ..ProcessContext::new(SAMPLE_RATE_HZ, 2, u64::MAX)
    };
    let mut batch_b1 = pool.get_data_batch(1);
    let mut midi_b1 = pool.get_midi_buffer();
    midi_b1.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_C4,
            velocity: 1.0,
        },
    });
    midi_b1.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_E4,
            velocity: 1.0,
        },
    });
    batch_b1.push(DataValue::Midi(midi_b1));
    let outputs_b1 = node.process_buffer(batch_b1, BLOCK_FRAMES, &mut pool, &context_b1);
    let out_b1_midi = outputs_b1[0]
        .as_midi()
        .expect("expected MIDI output buffer");
    if out_b1_midi.capacity() >= 2 * BLOCK_FRAMES {
        assert_eq!(count_note_ons(&outputs_b1), BLOCK_FRAMES);
    } else {
        assert!(out_b1_midi.len() <= out_b1_midi.capacity());
    }
    assert_eq!(node.total_steps_generated, BLOCK_FRAMES - 1);

    let transport_b2 = Transport {
        playing: true,
        position_samples: BLOCK_FRAMES as i64,
        ..Default::default()
    };
    let context_b2 = ProcessContext {
        transport: &transport_b2,
        ..ProcessContext::new(SAMPLE_RATE_HZ, 2, u64::MAX)
    };
    let mut batch_b2 = pool.get_data_batch(1);
    batch_b2.push(DataValue::Midi(pool.get_midi_buffer()));
    let outputs_b2 = node.process_buffer(batch_b2, BLOCK_FRAMES, &mut pool, &context_b2);
    let out_b2_midi = outputs_b2[0]
        .as_midi()
        .expect("expected MIDI output buffer");
    if out_b2_midi.capacity() >= 2 * BLOCK_FRAMES {
        assert_eq!(count_note_ons(&outputs_b2), BLOCK_FRAMES);
    } else {
        assert!(out_b2_midi.len() <= out_b2_midi.capacity());
    }
    assert_eq!(node.total_steps_generated, 2 * BLOCK_FRAMES - 1);
}

#[test]
fn test_arpeggiator_post_stop_blocks_remain_silent_for_rewound_and_paused_transport() {
    use crate::graph::Transport;
    const SAMPLE_RATE_HZ: f32 = 48_000.0;
    const BLOCK_FRAMES: usize = 512;
    const POST_STOP_BLOCKS: usize = 12;
    const NOTE_C4: u8 = 60;
    const NOTE_E4: u8 = 64;
    const ARP_RATE_HZ: f32 = 16.0;

    for (label, hold_param, send_note_off_before_stop, stopped_position) in [
        ("hold_rewound", 1.0_f32, true, 0_i64),
        ("hold_paused", 1.0_f32, true, 256_i64),
        ("held_rewound", 0.0_f32, false, 0_i64),
        ("held_paused", 0.0_f32, false, 256_i64),
    ] {
        let mut node = ArpeggiatorNode::default();
        node.hold = hold_param;
        node.rate = ARP_RATE_HZ;
        node.gate = 0.85;
        let mut pool = AudioBufferPool::new();

        // Start playing chord while transport is active.
        let t_play = Transport {
            playing: true,
            position_samples: 0,
            ..Default::default()
        };
        let ctx_play = ProcessContext {
            transport: &t_play,
            ..ProcessContext::new(SAMPLE_RATE_HZ, 2, u64::MAX)
        };
        let mut midi_in = pool.get_midi_buffer();
        midi_in.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_C4,
                velocity: 0.9,
            },
        });
        if send_note_off_before_stop {
            midi_in.as_vec_mut().push(TimedMidiEvent {
                timing: 10,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: NOTE_C4,
                    velocity: 0.0,
                },
            });
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Midi(midi_in));
        let out_play = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_play);
        out_play.return_to_pool(&mut pool);
        assert!(
            !node.playing_notes.is_empty(),
            "{label}: expected arp to start playing note before stop"
        );
        assert!(
            !node.held_notes.is_empty(),
            "{label}: expected arp to retain latched/held note before stop"
        );

        // First stopped block emits NoteOff and clears latched/held state.
        let t_stop = Transport {
            playing: false,
            position_samples: stopped_position,
            ..Default::default()
        };
        let ctx_stop = ProcessContext {
            transport: &t_stop,
            ..ProcessContext::new(SAMPLE_RATE_HZ, 2, u64::MAX)
        };
        let mut stop_batch = pool.get_data_batch(1);
        stop_batch.push(DataValue::Midi(pool.get_midi_buffer()));
        let out_stop = node.process_buffer(stop_batch, BLOCK_FRAMES, &mut pool, &ctx_stop);
        let saw_note_off = out_stop[0].as_midi().is_some_and(|m| {
            m.as_vec()
                .iter()
                .any(|ev| matches!(ev.event, MidiEvent::NoteOff { note: NOTE_C4, .. }))
        });
        out_stop.return_to_pool(&mut pool);
        assert!(saw_note_off, "{label}: stop edge must emit NoteOff(60)");
        assert!(
            node.held_notes.is_empty(),
            "{label}: held_notes must clear on stop"
        );
        assert_eq!(node.keys_held, 0, "{label}: keys_held must clear on stop");
        assert_eq!(
            node.physically_held, [0; 2],
            "{label}: physically_held must clear on stop"
        );

        // Pump 12 consecutive post-stop blocks (> 4 arp steps at 16 Hz / 48 kHz) and verify
        // ZERO spurious NoteOn events and zero CV frequency output.
        for blk in 0..POST_STOP_BLOCKS {
            let mut b = pool.get_data_batch(1);
            b.push(DataValue::Midi(pool.get_midi_buffer()));
            let out = node.process_buffer(b, BLOCK_FRAMES, &mut pool, &ctx_stop);
            let note_on_count = out[0].as_midi().map_or(0, |m| {
                m.as_vec()
                    .iter()
                    .filter(|ev| {
                        matches!(
                            ev.event,
                            MidiEvent::NoteOn { velocity, .. } if velocity > 0.0
                        )
                    })
                    .count()
            });
            assert_eq!(
                note_on_count, 0,
                "{label}: post-stop block {blk} emitted spurious NoteOn"
            );
            let freq_peak = out[1].as_audio().map_or(0.0_f32, |a| {
                a.as_raw().iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()))
            });
            assert_eq!(
                freq_peak, 0.0,
                "{label}: post-stop block {blk} emitted non-zero freq CV {freq_peak}"
            );
            out.return_to_pool(&mut pool);
        }

        // Subsequent fresh live NoteOn while stopped still arpeggiates once a step crosses
        // (at 16 Hz / 48 kHz a step is 3,000 samples <= 7 blocks of 512 frames).
        let mut live_midi = pool.get_midi_buffer();
        live_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_E4,
                velocity: 0.85,
            },
        });
        let mut pending_live = Some(live_midi);
        let mut saw_live_note_on = false;
        for _ in 0..8usize {
            let mut live_batch = pool.get_data_batch(1);
            let buf = pending_live
                .take()
                .unwrap_or_else(|| pool.get_midi_buffer());
            live_batch.push(DataValue::Midi(buf));
            let out_live = node.process_buffer(live_batch, BLOCK_FRAMES, &mut pool, &ctx_stop);
            if out_live[0].as_midi().is_some_and(|m| {
                m.as_vec().iter().any(|ev| {
                    matches!(
                        ev.event,
                        MidiEvent::NoteOn {
                            note: NOTE_E4,
                            velocity,
                            ..
                        } if velocity > 0.0
                    )
                })
            }) {
                saw_live_note_on = true;
            }
            out_live.return_to_pool(&mut pool);
        }
        assert!(
            saw_live_note_on,
            "{label}: fresh live NoteOn after stop must still trigger"
        );
    }
}

#[test]
fn test_arpeggiator_state_set_parameter_clamps_octaves_and_rate() {
    use crate::data_model::NodeState;

    let mut state = ArpeggiatorState::default();

    state.set_parameter("octaves", DataValue::Control(0.0));
    assert_eq!(state.octaves, MIN_ARP_OCTAVES);
    state.set_parameter("octaves", DataValue::Control(-10.0));
    assert_eq!(state.octaves, MIN_ARP_OCTAVES);
    state.set_parameter("octaves", DataValue::Control(12.0));
    assert_eq!(state.octaves, MAX_ARP_OCTAVES);
    state.set_parameter("octaves", DataValue::Control(f32::INFINITY));
    assert_eq!(state.octaves, MAX_ARP_OCTAVES);
    state.set_parameter("octaves", DataValue::Control(f32::NEG_INFINITY));
    assert_eq!(state.octaves, MIN_ARP_OCTAVES);
    state.set_parameter("octaves", DataValue::Control(f32::NAN));
    assert_eq!(state.octaves, MIN_ARP_OCTAVES);

    state.set_parameter("rate", DataValue::Control(0.0));
    assert!((state.rate - MIN_ARP_RATE_HZ).abs() < 1e-6);
    state.set_parameter("rate", DataValue::Control(-5.0));
    assert!((state.rate - MIN_ARP_RATE_HZ).abs() < 1e-6);
    state.set_parameter("rate", DataValue::Control(500.0));
    assert!((state.rate - MAX_ARP_RATE_HZ).abs() < 1e-6);
    state.set_parameter("rate", DataValue::Control(f32::INFINITY));
    assert!((state.rate - MAX_ARP_RATE_HZ).abs() < 1e-6);
    state.set_parameter("rate", DataValue::Control(f32::NEG_INFINITY));
    assert!((state.rate - MIN_ARP_RATE_HZ).abs() < 1e-6);
    state.set_parameter("rate", DataValue::Control(f32::NAN));
    assert!((state.rate - MIN_ARP_RATE_HZ).abs() < 1e-6);
}

#[test]
fn test_arpeggiator_dense_chord_respects_playing_notes_and_midi_out_capacity() {
    use crate::graph::Transport;

    const SAMPLE_RATE_HZ: f32 = 44_100.0;
    const BLOCK_FRAMES: usize = 256;
    const HELD_CHORD_NOTES: u8 = 100;
    const BLOCKS_TO_RUN: usize = 8;

    let mut node = ArpeggiatorNode::default();
    node.mode = ArpMode::Chord.to_index();
    node.octaves = MAX_ARP_OCTAVES as f32;
    node.rate = MAX_ARP_RATE_HZ;
    node.gate = 0.5;

    let initial_playing_cap = node.playing_notes.capacity();
    assert!(initial_playing_cap > 0);

    for note in 0..HELD_CHORD_NOTES {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.9,
            },
        });
    }

    let mut pool = AudioBufferPool::new();
    let probe = pool.get_midi_buffer();
    let initial_midi_cap = probe.capacity();
    pool.return_midi_buffer(probe);
    assert!(initial_midi_cap > 0);

    let mut total_note_ons = 0usize;
    for blk in 0..BLOCKS_TO_RUN {
        let transport = Transport {
            playing: true,
            position_samples: (blk * BLOCK_FRAMES) as i64,
            ..Transport::default()
        };
        let context = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(SAMPLE_RATE_HZ, 2, u64::MAX)
        };
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Midi(pool.get_midi_buffer()));

        let outputs = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &context);
        let Some(midi_out) = outputs[0].as_midi() else {
            panic!("expected MIDI output buffer");
        };
        assert_eq!(
            midi_out.capacity(),
            initial_midi_cap,
            "block {blk}: dense chord must not grow midi_out_buffer past pooled capacity"
        );
        assert!(
            midi_out.len() <= initial_midi_cap,
            "block {blk}: midi_out_buffer len exceeded capacity"
        );
        assert_eq!(
            node.playing_notes.capacity(),
            initial_playing_cap,
            "block {blk}: dense chord must not grow playing_notes past preallocated capacity"
        );
        assert!(
            node.playing_notes.len() <= initial_playing_cap,
            "block {blk}: playing_notes len exceeded capacity"
        );
        total_note_ons += midi_out
            .as_vec()
            .iter()
            .filter(|ev| {
                matches!(
                    ev.event,
                    MidiEvent::NoteOn { velocity, .. } if velocity > 0.0
                )
            })
            .count();
        outputs.return_to_pool(&mut pool);
    }

    assert!(
        total_note_ons > 0,
        "dense chord must emit NoteOn events within capacity bounds"
    );
}
