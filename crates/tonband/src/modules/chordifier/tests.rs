use alloc::{collections::BTreeSet, vec::Vec};

use super::*;
use crate::{
    data_model::NodeState,
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
};

#[test]
fn test_chordifier_struct_size_under_1kb() {
    assert!(
        core::mem::size_of::<ChordifierNode>() <= 1024,
        "ChordifierNode exceeded 1024 B budget: {}",
        core::mem::size_of::<ChordifierNode>()
    );
}

#[test]
fn test_chordifier_jump_flush_regression() {
    let mut chordifier = ChordifierNode::default();
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 1000,
        ..Default::default()
    };
    let mut pool = AudioBufferPool::new();

    if let Err(dropped) = chordifier.pending_events.push(PendingEvent {
        abs_timing: 2000,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    }) {
        panic!("unexpected pending_events overflow: {dropped:?}");
    }
    chordifier.current_abs_sample = 1000;

    transport.position_samples = 1002;
    let context2 = ProcessContext {
        transport: &transport,
        ..ProcessContext::default()
    };
    let batch = DataBatch::new(alloc::vec![]);
    let out = chordifier.process_buffer(batch, 128, &mut pool, &context2);
    assert_eq!(out.len(), 1);
    assert_eq!(chordifier.pending_events.len(), 1);

    transport.position_samples = 2000;
    let context3 = ProcessContext {
        transport: &transport,
        ..ProcessContext::default()
    };
    let batch2 = DataBatch::new(alloc::vec![]);
    let out2 = chordifier.process_buffer(batch2, 128, &mut pool, &context3);
    assert_eq!(out2.len(), 1);
    assert_eq!(
        chordifier.pending_events.len(),
        0,
        "ChordifierNode failed to flush pending events on significant jump!"
    );
}

#[test]
fn test_chordifier_process() {
    let mut node = ChordifierNode::default();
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
    assert_eq!(outputs.len(), 1);
    let Some(out_midi) = outputs[0].as_midi() else {
        panic!("expected MIDI output");
    };
    assert_eq!(out_midi.as_vec().len(), 3);
}

#[test]
fn test_chord_scheme_intervals_and_roundtrip() {
    assert_eq!(ChordScheme::Major.get_intervals(), &[0, 4, 7]);
    assert_eq!(ChordScheme::Minor.get_intervals(), &[0, 3, 7]);
    assert_eq!(ChordScheme::Maj7.get_intervals(), &[0, 4, 7, 11]);
    assert_eq!(ChordScheme::Min7.get_intervals(), &[0, 3, 7, 10]);
    assert_eq!(ChordScheme::Sus4.get_intervals(), &[0, 5, 7]);
    assert_eq!(ChordScheme::Power.get_intervals(), &[0, 7, 12]);
    assert_eq!(ChordScheme::Octave.get_intervals(), &[0, 12]);
    assert_eq!(ChordScheme::Dim.get_intervals(), &[0, 3, 6]);
    assert_eq!(ChordScheme::Aug.get_intervals(), &[0, 4, 8]);

    for idx in 0..=8 {
        let s = ChordScheme::from_index(idx);
        assert_eq!(s.to_index() as i32, idx);
    }
    assert_eq!(ChordScheme::from_index(99), ChordScheme::Major);
}

#[test]
fn test_chordifier_state_parameter_roundtrip_and_nan_guard() {
    let mut state = ChordifierState::default();
    state.set_parameter(PARAM_SCHEME, DataValue::Control(1.0));
    assert_eq!(state.scheme, ChordScheme::Minor);
    state.set_parameter(PARAM_VOICING, DataValue::Control(0.45));
    assert!((state.voicing - 0.45).abs() < 1e-6);
    state.set_parameter(PARAM_VOICING, DataValue::Control(f32::NAN));
    assert!((state.voicing - 0.45).abs() < 1e-6);
    state.set_parameter(PARAM_SLOP, DataValue::Control(25.0));
    assert!((state.slop_ms - 25.0).abs() < 1e-6);
    state.set_parameter(PARAM_BASS_SPLIT, DataValue::Control(1.0));
    assert!(state.bass_split);
    state.set_parameter(PARAM_BASS_VOICING, DataValue::Control(-2.0));
    assert!((state.bass_voicing - (-2.0)).abs() < 1e-6);
    state.set_parameter(PARAM_STRUM_OCTAVES, DataValue::Control(3.0));
    assert_eq!(state.strum_octaves, 3);
    assert!(state.get_parameter("nonexistent").is_none());
}

#[test]
fn test_continuous_voicing_rotates_one_note_at_a_time_and_preserves_common_tones() {
    let mut notes = [60, 64, 67];
    apply_continuous_chord_voicing(&mut notes, 1.0 / 9.0, DEFAULT_VOICING_OCTAVE_SPAN);
    assert_eq!(notes, [64, 67, 72]);

    let mut node = ChordifierNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let mut batch = pool.get_data_batch(1);
    let mut midi = pool.get_midi_buffer();
    midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.85,
        },
    });
    batch.push(DataValue::Midi(midi));
    let out1 = node.process_buffer(batch, 64, &mut pool, &context);
    assert_eq!(out1.len(), 1);

    node.set_parameter_impl(PARAM_VOICING, DataValue::Control(1.0 / 9.0));
    let out2 = node.process_buffer(pool.get_data_batch(1), 64, &mut pool, &context);
    let Some(glide_events) = out2[0].as_midi() else {
        panic!("expected MIDI output on voicing glide");
    };
    let mut offs = Vec::new();
    let mut ons = Vec::new();
    for ev in glide_events.as_vec() {
        match ev.event {
            MidiEvent::NoteOff { note, .. } => offs.push(note),
            MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => ons.push(note),
            _ => {}
        }
    }
    assert_eq!(offs, alloc::vec![60], "only departed C4 should release");
    assert_eq!(ons, alloc::vec![72], "only new C5 should attack");
}

#[test]
fn test_bass_split_key_lock_extensions_and_multi_octave_harp() {
    let (snapped, quality) = snap_root_and_quality_to_key(62, 0, ChordKeyScale::Major);
    assert_eq!(snapped, 62);
    assert_eq!(quality, ChordType::Minor);

    let (snapped_acc, quality_acc) = snap_root_and_quality_to_key(61, 0, ChordKeyScale::Major);
    assert!(matches!(snapped_acc, 60 | 62));
    assert!(matches!(quality_acc, ChordType::Major | ChordType::Minor));

    let mut base = [0_i32; MAX_BASE_CHORD_NOTES];
    let len = build_base_chord_notes(60, ChordType::Minor, ChordExtension::Ninth, &mut base);
    assert_eq!(&base[..len], &[60, 63, 67, 70, 74]);

    let bass = compute_bass_split_note(60, &base[..len], -1.0);
    assert_eq!(bass, Some(48));

    let mut harp = [0_i32; MAX_CHORD_NOTES];
    let harp_len = expand_multi_octave_notes(&[60, 64, 67], 2, StrumDirection::UpDown, &mut harp);
    assert_eq!(&harp[..harp_len], &[60, 64, 67, 72, 76, 79, 76, 72, 67, 64]);
}

#[test]
fn test_slop_unordered_timing_is_bounded_and_deterministic() {
    let mut a = ChordifierNode::default();
    a.state.slop_ms = 30.0;
    let mut b = ChordifierNode::default();
    b.state.slop_ms = 30.0;

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let make_in = |p: &mut AudioBufferPool| {
        let mut batch = p.get_data_batch(1);
        let mut midi = p.get_midi_buffer();
        midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.9,
            },
        });
        batch.push(DataValue::Midi(midi));
        batch
    };
    let in_a = make_in(&mut pool);
    let in_b = make_in(&mut pool);
    let out_a = a.process_buffer(in_a, 2048, &mut pool, &context);
    let out_b = b.process_buffer(in_b, 2048, &mut pool, &context);
    let Some(ev_a) = out_a[0].as_midi() else {
        panic!("expected MIDI out A");
    };
    let Some(ev_b) = out_b[0].as_midi() else {
        panic!("expected MIDI out B");
    };
    assert_eq!(ev_a.as_vec(), ev_b.as_vec());
    assert_eq!(ev_a.as_vec().len(), 3);
    assert!(ev_a.as_vec().iter().any(|e| e.timing == 0));
    assert!(ev_a.as_vec().iter().any(|e| e.timing > 0));
}

#[test]
fn test_comp_pattern_emits_rhythmic_hits_and_leaves_zero_hung_notes() {
    let mut node = ChordifierNode::default();
    node.state.comp_pattern = CompPattern::QuarterPulse;
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        bpm: 120.0,
        ..Default::default()
    };
    let context = ProcessContext {
        sample_rate: 48_000.0,
        transport: &transport,
        ..ProcessContext::default()
    };

    let mut active = BTreeSet::new();
    let mut note_ons = 0_usize;
    for block in 0..400 {
        let mut batch = pool.get_data_batch(1);
        if block == 0 {
            let mut m = pool.get_midi_buffer();
            m.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            });
            batch.push(DataValue::Midi(m));
        } else if block == 300 {
            let mut m = pool.get_midi_buffer();
            m.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.0,
                },
            });
            batch.push(DataValue::Midi(m));
        }
        let out = node.process_buffer(batch, 128, &mut pool, &context);
        if let Some(midi_out) = out[0].as_midi() {
            for ev in midi_out.as_vec() {
                match ev.event {
                    MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                        note_ons += 1;
                        active.insert(note);
                    }
                    MidiEvent::NoteOff { note, .. }
                    | MidiEvent::NoteOn {
                        note,
                        velocity: 0.0,
                        ..
                    } => {
                        active.remove(&note);
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(
        note_ons >= 6,
        "expected >= 2 quarter-note triad re-triggers, got {note_ons}"
    );
    assert!(active.is_empty(), "hung notes after release: {active:?}");
}

#[test]
fn test_chordifier_strum_note_off_prevents_hung_notes() {
    let mut node = ChordifierNode::default();
    node.state.strum_ms = 50.0;
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let mut batch = pool.get_data_batch(1);
    let mut midi_buffer = pool.get_midi_buffer();
    midi_buffer.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    });
    midi_buffer.as_vec_mut().push(TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    batch.push(DataValue::Midi(midi_buffer));

    let mut active_notes = BTreeSet::new();
    let mut first_batch = Some(batch);
    for _block in 0..40 {
        let in_batch = first_batch.take().unwrap_or_else(|| pool.get_data_batch(1));
        let out_batch = node.process_buffer(in_batch, 128, &mut pool, &context);
        if let Some(midi_out) = out_batch[0].as_midi() {
            for ev in midi_out.as_vec() {
                match ev.event {
                    MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                        active_notes.insert(note);
                    }
                    MidiEvent::NoteOff { note, .. }
                    | MidiEvent::NoteOn {
                        note,
                        velocity: 0.0,
                        ..
                    } => {
                        active_notes.remove(&note);
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(
        active_notes.is_empty(),
        "Strummed chord followed by early NoteOff left hung notes: {active_notes:?}"
    );
}

#[test]
fn test_chordifier_reset_clears_pending_events_active_chords_and_rng() {
    const FRAMES: usize = 64;
    const ROOT_NOTE: u8 = 60;
    const STRUM_MS: f32 = 25.0;
    const VEL_SPREAD: f32 = 0.6;
    const VELOCITY: f32 = 0.85;

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Maj7;
    node.state.strum_ms = STRUM_MS;
    node.state.velocity_spread = VEL_SPREAD;

    let mut dirty_batch = pool.get_data_batch(1);
    let mut dirty_midi = pool.get_midi_buffer();
    dirty_midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: ROOT_NOTE,
            velocity: VELOCITY,
        },
    });
    dirty_batch.push(DataValue::Midi(dirty_midi));
    let dirty_out = node.process_buffer(dirty_batch, FRAMES, &mut pool, &context);
    assert_ne!(dirty_out.len(), 0);
    assert!(node.current_abs_sample > 0);
    assert!(!node.active_chords[usize::from(ROOT_NOTE)].is_empty());
    assert!(!node.pending_events.is_empty());

    node.reset();

    assert_eq!(node.current_abs_sample, 0);
    assert!(node.active_chords.iter().all(SmallVec::is_empty));
    assert!(node.pending_events.is_empty());
    assert_eq!(node.state.scheme, ChordScheme::Maj7);
    assert!((node.state.strum_ms - STRUM_MS).abs() < f32::EPSILON);
    assert!((node.state.velocity_spread - VEL_SPREAD).abs() < f32::EPSILON);

    let mut fresh = ChordifierNode::default();
    fresh.state = node.state.clone();

    let mut batch_reset = pool.get_data_batch(1);
    let mut midi_reset = pool.get_midi_buffer();
    midi_reset.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: ROOT_NOTE,
            velocity: VELOCITY,
        },
    });
    batch_reset.push(DataValue::Midi(midi_reset));

    let mut batch_fresh = pool.get_data_batch(1);
    let mut midi_fresh = pool.get_midi_buffer();
    midi_fresh.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: ROOT_NOTE,
            velocity: VELOCITY,
        },
    });
    batch_fresh.push(DataValue::Midi(midi_fresh));

    let out_reset = node.process_buffer(batch_reset, FRAMES, &mut pool, &context);
    let out_fresh = fresh.process_buffer(batch_fresh, FRAMES, &mut pool, &context);

    let Some(events_reset) = out_reset[0].as_midi() else {
        panic!("Expected MIDI output after reset");
    };
    let Some(events_fresh) = out_fresh[0].as_midi() else {
        panic!("Expected MIDI output from fresh node");
    };
    assert_eq!(events_reset.as_vec(), events_fresh.as_vec());
    assert_eq!(
        node.pending_events.as_slice(),
        fresh.pending_events.as_slice()
    );
}

fn push_midi_block(
    node: &mut ChordifierNode,
    pool: &mut AudioBufferPool,
    context: &ProcessContext<'_>,
    frames: usize,
    input: &[TimedMidiEvent],
) -> Vec<TimedMidiEvent> {
    let mut batch = pool.get_data_batch(1);
    let mut midi = pool.get_midi_buffer();
    for &ev in input {
        midi.as_vec_mut().push(ev);
    }
    batch.push(DataValue::Midi(midi));
    let out = node.process_buffer(batch, frames, pool, context);
    out.first()
        .and_then(DataValue::as_midi)
        .map_or_else(Vec::new, |m| m.as_vec().to_vec())
}

#[test]
fn test_chordifier_updown_emits_descending_bounce_and_releases_cleanly() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Major;
    node.state.strum_octaves = 2;
    node.state.strum_direction = StrumDirection::UpDown;
    node.state.strum_ms = 5.0;

    let mut note_ons: Vec<u8> = Vec::new();
    let mut active_counts = [0_i32; 128];
    let first = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        256,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.85,
            },
        }],
    );
    let mut all_events = first;
    for _ in 0..30 {
        all_events.extend(push_midi_block(&mut node, &mut pool, &context, 256, &[]));
    }
    for ev in &all_events {
        match ev.event {
            MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                note_ons.push(note);
                active_counts[usize::from(note)] += 1;
            }
            MidiEvent::NoteOff { note, .. }
            | MidiEvent::NoteOn {
                note,
                velocity: 0.0,
                ..
            } => {
                active_counts[usize::from(note)] -= 1;
                assert!(
                    active_counts[usize::from(note)] >= 0,
                    "underflow NoteOff for pitch {note}"
                );
            }
            _ => {}
        }
    }
    // 2-octave Major triad `[60, 64, 67, 72, 76, 79]` bounced UpDown => 10 NoteOns.
    assert_eq!(
        note_ons,
        alloc::vec![60, 64, 67, 72, 76, 79, 76, 72, 67, 64],
        "expected full ascending+descending UpDown bounce sequence"
    );
    let release = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        256,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        }],
    );
    for ev in release {
        match ev.event {
            MidiEvent::NoteOff { note, .. } => active_counts[usize::from(note)] -= 1,
            MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                active_counts[usize::from(note)] += 1;
            }
            _ => {}
        }
    }
    assert!(
        active_counts.iter().all(|&c| c == 0),
        "hung notes remain after UpDown release: {active_counts:?}"
    );
}

#[test]
fn test_chordifier_ignores_out_of_range_midi_note_without_panicking() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = ChordifierNode::default();
    let out = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 200,
                    velocity: 0.8,
                },
            },
            TimedMidiEvent {
                timing: 4,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 255,
                    velocity: 0.0,
                },
            },
        ],
    );
    assert_eq!(out.len(), 0, "unexpected MIDI output: {out:?}");
}

#[test]
fn test_chordifier_duplicate_retrigger_and_bypass_and_shared_tones_leave_zero_hung_notes() {
    fn apply_counts(active: &mut [i32; 128], evs: &[TimedMidiEvent]) {
        for ev in evs {
            match ev.event {
                MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                    active[usize::from(note)] += 1;
                }
                MidiEvent::NoteOff { note, .. } => {
                    active[usize::from(note)] -= 1;
                }
                _ => {}
            }
        }
    }

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Minor;

    // 1. Duplicate NoteOn on same key before release.
    let mut active = [0_i32; 128];
    let e1 = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        }],
    );
    apply_counts(&mut active, &e1);
    let e2 = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.9,
            },
        }],
    );
    apply_counts(&mut active, &e2);
    let e3 = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        }],
    );
    apply_counts(&mut active, &e3);
    assert!(
        active.iter().all(|&c| c == 0),
        "duplicate retrigger leaked: {active:?}"
    );

    // 2. Overlapping chords sharing pitch 67 (C minor [60, 63, 67] and G minor [67, 70, 74]).
    let e4 = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            },
            TimedMidiEvent {
                timing: 4,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 67,
                    velocity: 0.8,
                },
            },
        ],
    );
    apply_counts(&mut active, &e4);
    let rel_c = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        }],
    );
    assert!(
        !rel_c
            .iter()
            .any(|e| matches!(e.event, MidiEvent::NoteOff { note: 67, .. })),
        "shared pitch 67 must stay held while key 67 is still down: {rel_c:?}"
    );
    apply_counts(&mut active, &rel_c);
    // Flip bypass mid-chord -> must flush all remaining sounding voices (67, 70, 74).
    node.state.bypass = true;
    let bypassed = push_midi_block(&mut node, &mut pool, &context, 64, &[]);
    apply_counts(&mut active, &bypassed);
    assert!(
        active.iter().all(|&c| c == 0),
        "bypass mid-chord left hung voices: {active:?}"
    );
}

#[test]
fn test_chordifier_mid_comping_voicing_update_and_same_sample_note_off_ordering() {
    let mut pool = AudioBufferPool::new();
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Major;
    node.state.comp_pattern = CompPattern::QuarterPulse;

    let ctx0 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let _emitted = push_midi_block(
        &mut node,
        &mut pool,
        &ctx0,
        256,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.85,
            },
        }],
    );
    let initial_avg: f32 = node.active_chords[60]
        .iter()
        .map(|&n| f32::from(n))
        .sum::<f32>()
        / (node.active_chords[60].len().max(1) as f32);

    // Raise voicing mid-comping -> active_chords[60] must update immediately.
    node.state.voicing = 0.5;
    transport.position_samples = 256;
    let ctx1 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let _emitted = push_midi_block(&mut node, &mut pool, &ctx1, 256, &[]);
    let lifted_avg: f32 = node.active_chords[60]
        .iter()
        .map(|&n| f32::from(n))
        .sum::<f32>()
        / (node.active_chords[60].len().max(1) as f32);
    assert!(
        lifted_avg > initial_avg + 6.0,
        "mid-comping voicing update should lift active_chords[60]: initial={initial_avg}, lifted={lifted_avg}"
    );

    // Verify same-sample NoteOff always sorts strictly before NoteOn in output buffer.
    let mut order_node = ChordifierNode::default();
    order_node.push_pending(PendingEvent {
        abs_timing: 10,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    order_node.push_pending(PendingEvent {
        abs_timing: 10,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    let default_ctx = ProcessContext::default();
    let ordered = push_midi_block(&mut order_node, &mut pool, &default_ctx, 64, &[]);
    assert_eq!(ordered.len(), 2);
    assert!(matches!(
        ordered[0].event,
        MidiEvent::NoteOff { note: 60, .. }
    ));
    assert!(matches!(
        ordered[1].event,
        MidiEvent::NoteOn { note: 60, .. }
    ));
}

#[test]
fn test_chordifier_pending_overflow_evicts_future_note_on_never_note_off() {
    let mut node = ChordifierNode::default();
    for i in 0..MAX_PENDING_EVENTS {
        node.push_pending(PendingEvent {
            abs_timing: 100 + (i as u64),
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });
    }
    assert_eq!(node.pending_events.len(), MAX_PENDING_EVENTS);
    node.push_pending(PendingEvent {
        abs_timing: 500,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 64,
            velocity: 0.0,
        },
    });
    assert!(
        node.pending_events
            .iter()
            .any(|pe| matches!(pe.event, MidiEvent::NoteOff { note: 64, .. })),
        "NoteOff must never be dropped on pending_events overflow"
    );
}

#[test]
fn test_chordifier_updown_zero_strum_coalesces_simultaneous_duplicates() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Major;
    node.state.strum_octaves = 2;
    node.state.strum_direction = StrumDirection::UpDown;
    node.state.strum_ms = 0.0;

    let out = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.85,
            },
        }],
    );
    assert!(
        out.iter()
            .all(|e| matches!(e.event, MidiEvent::NoteOn { .. })),
        "zero-strum UpDown must not emit stray leading NoteOffs: {out:?}"
    );
    assert_eq!(out.len(), 6, "expected 6 unique simultaneous NoteOns");
    for &p in &[60_usize, 64, 67, 72, 76, 79] {
        assert_eq!(node.sounding_counts[0][p], 1);
    }
    let rel = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        }],
    );
    assert_eq!(rel.len(), 6);
    assert!(node.sounding_counts[0].iter().all(|&c| c == 0));
}

#[test]
fn test_chordifier_comp_to_off_clears_stale_gate_note_offs() {
    let mut pool = AudioBufferPool::new();
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Major;
    node.state.comp_pattern = CompPattern::QuarterPulse;

    let ctx0 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let _emitted = push_midi_block(
        &mut node,
        &mut pool,
        &ctx0,
        256,
        &[TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.85,
            },
        }],
    );

    // Switch comping -> Off while key 60 remains held; advance well past original gate time.
    node.state.comp_pattern = CompPattern::Off;
    for block in 1_i64..40 {
        transport.position_samples = block * 256;
        let ctx = ProcessContext {
            transport: &transport,
            sample_rate: 48_000.0,
            ..ProcessContext::default()
        };
        let _emitted = push_midi_block(&mut node, &mut pool, &ctx, 256, &[]);
    }
    for &p in &[60_usize, 64, 67] {
        assert_eq!(
            node.sounding_counts[0][p], 1,
            "stale comp gate NoteOff silenced sustained pitch {p}"
        );
    }
}

#[test]
fn test_chordifier_live_voicing_glide_onto_other_held_key_pitch_does_not_leak_count() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Major;

    // Hold disjoint C major (60 -> [60, 64, 67]) and F major (65 -> [65, 69, 72]).
    let _emitted = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            },
            TimedMidiEvent {
                timing: 4,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 65,
                    velocity: 0.8,
                },
            },
        ],
    );
    // Glide voicing upward: key 60 rotates [60,64,67] -> [64,67,72] onto pitch 72 held by key 65.
    node.state.voicing = 1.0 / 9.0;
    let _emitted = push_midi_block(&mut node, &mut pool, &context, 64, &[]);
    assert_eq!(
        node.sounding_counts[0][72], 1,
        "pitch 72 already held by key 65 must not double-trigger"
    );
    node.state.voicing = 2.0 / 9.0;
    let _emitted = push_midi_block(&mut node, &mut pool, &context, 64, &[]);
    // Release both keys -> every sounding_count must return strictly to 0.
    let _emitted = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.0,
                },
            },
            TimedMidiEvent {
                timing: 4,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 65,
                    velocity: 0.0,
                },
            },
        ],
    );
    assert!(
        node.sounding_counts[0].iter().all(|&c| c == 0),
        "live voicing glide leaked sounding_counts: {:?}",
        node.sounding_counts[0]
    );
}

fn mk_on(timing: u32, channel: u8, note: u8, velocity: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel,
            note,
            velocity,
        },
    }
}

fn mk_off(timing: u32, channel: u8, note: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOff {
            channel,
            note,
            velocity: 0.0,
        },
    }
}

#[test]
fn test_chordifier_overlapping_strummed_keys_and_comp_gates_never_leak_counts() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Major;
    node.state.strum_ms = 50.0; // 2,400 samples @ 48 kHz

    // Key 60@0 queues NoteOn(64)@2400; Key 64@64 fires NoteOn(64)@64 strictly earlier.
    let mut strum_events =
        push_midi_block(&mut node, &mut pool, &context, 64, &[mk_on(0, 0, 60, 0.8)]);
    strum_events.extend(push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[mk_on(0, 0, 64, 0.8)],
    ));
    for _ in 0..90 {
        strum_events.extend(push_midi_block(&mut node, &mut pool, &context, 64, &[]));
    }
    assert!(
        !strum_events.is_empty(),
        "strummed overlapping keys should emit MIDI NoteOn events"
    );
    assert_eq!(
        node.sounding_counts[0][64], 1,
        "pitch 64 must not double-count"
    );
    let release_events = push_midi_block(
        &mut node,
        &mut pool,
        &context,
        64,
        &[mk_off(0, 0, 60), mk_off(4, 0, 64)],
    );
    assert!(
        !release_events.is_empty(),
        "releasing overlapping keys should emit MIDI NoteOff events"
    );
    assert!(
        node.sounding_counts[0].iter().all(|&c| c == 0),
        "overlapping strummed keys leaked sounding_counts: {:?}",
        node.sounding_counts[0]
    );

    // Interleaved comping gates (300 BPM: gate = 1920 < strum = 2400) keep later gate NoteOff.
    let mut comp_node = ChordifierNode::default();
    comp_node.state.scheme = ChordScheme::Major;
    comp_node.state.comp_pattern = CompPattern::QuarterPulse;
    comp_node.state.strum_ms = 50.0;
    let mut transport = Transport {
        playing: true,
        bpm: 300.0,
        position_samples: 0,
        ..Default::default()
    };
    let ctx0 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let mut comp_events = push_midi_block(
        &mut comp_node,
        &mut pool,
        &ctx0,
        64,
        &[mk_on(0, 0, 60, 0.8), mk_on(0, 0, 64, 0.8)],
    );
    for blk in 1_i64..140 {
        transport.position_samples = blk * 64;
        let ctx = ProcessContext {
            transport: &transport,
            sample_rate: 48_000.0,
            ..ProcessContext::default()
        };
        comp_events.extend(push_midi_block(&mut comp_node, &mut pool, &ctx, 64, &[]));
    }
    assert!(
        !comp_events.is_empty(),
        "interleaved comping gate run should emit MIDI events"
    );
    assert!(
        comp_node.sounding_counts[0][64] <= 1,
        "interleaved comping gate leaked pitch 64: {}",
        comp_node.sounding_counts[0][64]
    );
}

#[test]
fn test_chordifier_simultaneous_comp_to_off_and_voicing_change_no_double_trigger() {
    let mut pool = AudioBufferPool::new();
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };
    let mut node = ChordifierNode::default();
    node.state.scheme = ChordScheme::Major;
    node.state.comp_pattern = CompPattern::QuarterPulse;

    let ctx0 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let initial_events = push_midi_block(&mut node, &mut pool, &ctx0, 64, &[mk_on(0, 0, 60, 0.85)]);
    assert!(
        !initial_events.is_empty(),
        "initial chord NoteOn should emit MIDI events"
    );

    // Simultaneously change comp_pattern -> Off AND voicing -> 1/9 in the same block.
    node.state.comp_pattern = CompPattern::Off;
    node.state.voicing = 1.0 / 9.0;
    transport.position_samples = 64;
    let ctx1 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let transition_events = push_midi_block(&mut node, &mut pool, &ctx1, 64, &[]);
    assert!(
        transition_events.len() <= 16,
        "unexpected transition event burst: {}",
        transition_events.len()
    );
    for &p in &[64_usize, 67, 72] {
        assert_eq!(node.sounding_counts[0][p], 1, "double NoteOn on pitch {p}");
    }
    // Stray NoteOff on channel 1 must NOT release channel 0's held chord.
    transport.position_samples = 128;
    let ctx2 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let stray_off_events = push_midi_block(&mut node, &mut pool, &ctx2, 64, &[mk_off(0, 1, 60)]);
    assert!(
        stray_off_events
            .iter()
            .all(|ev| !matches!(ev.event, MidiEvent::NoteOff { channel: 0, .. })),
        "stray channel-1 NoteOff must not emit channel-0 NoteOff: {stray_off_events:?}"
    );
    assert_eq!(node.sounding_counts[0][72], 1);
    // Real NoteOff on channel 0 releases cleanly to zero.
    transport.position_samples = 192;
    let ctx3 = ProcessContext {
        transport: &transport,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    let final_off_events = push_midi_block(&mut node, &mut pool, &ctx3, 64, &[mk_off(0, 0, 60)]);
    assert!(
        !final_off_events.is_empty(),
        "real channel-0 NoteOff should emit release events"
    );
    assert!(
        node.sounding_counts[0].iter().all(|&c| c == 0),
        "simultaneous comp->Off + voicing change leaked counts: {:?}",
        node.sounding_counts[0]
    );
}
