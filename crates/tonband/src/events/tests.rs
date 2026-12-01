use alloc::vec::Vec;

#[cfg(feature = "std")]
use super::retro::*;
use super::{midi::*, unified::*};

#[test]
fn test_push_and_sort() {
    let mut queue = UnifiedEventQueue::new();
    assert!(queue.push(UnifiedEvent {
        timestamp: 64,
        target_node: 0,
        note_id: WILDCARD,
        key: WILDCARD,
        channel: WILDCARD,
        kind: EventKind::ParamChange {
            param_idx: 0,
            value: 0.5,
        },
    }));
    assert!(queue.push_midi(
        0,
        0,
        MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    ));
    assert!(queue.push_param_change(32, 0, 1, 0.8));

    assert_eq!(queue.len(), 3);
    queue.sort();

    let ev0 = queue.pop_at(0).unwrap();
    assert_eq!(ev0.timestamp, 0);
    assert!(matches!(
        ev0.kind,
        EventKind::Midi(MidiEvent::NoteOn { .. })
    ));

    let ev1 = queue.pop_at(32).unwrap();
    assert_eq!(ev1.timestamp, 32);

    let ev2 = queue.pop_at(64).unwrap();
    assert_eq!(ev2.timestamp, 64);

    assert!(queue.pop_at(128).is_none());
}

#[test]
fn test_next_event_frame_pattern() {
    let mut queue = UnifiedEventQueue::new();
    queue.push_midi(
        10,
        0,
        MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    );
    queue.push_param_change(50, 0, 0, 440.0);
    queue.sort();

    let frames = 128_u32;
    let mut frame = 0_u32;
    let mut event_frames = alloc::vec::Vec::new();

    while frame < frames {
        let next = queue.next_event_frame(frames);
        frame = next;
        while let Some(ev) = queue.pop_at(frame) {
            event_frames.push(ev.timestamp);
        }
    }

    assert_eq!(event_frames, alloc::vec![10, 50]);
}

#[test]
fn test_capacity_overflow_drops() {
    let mut queue = UnifiedEventQueue::new();
    for i in 0..MAX_EVENTS_PER_BLOCK {
        assert!(queue.push_param_change(i as u32, 0, 0, 0.0));
    }
    assert!(!queue.push_param_change(999, 0, 0, 0.0));
    assert_eq!(queue.len(), MAX_EVENTS_PER_BLOCK);
}

#[test]
fn test_clear() {
    let mut queue = UnifiedEventQueue::new();
    queue.push_param_change(0, 0, 0, 1.0);
    queue.push_param_change(1, 0, 0, 2.0);
    assert_eq!(queue.len(), 2);

    queue.clear();
    assert_eq!(queue.len(), 0);
    assert_eq!(queue.len(), 0);
}

#[test]
fn test_note_id_voice_addressing() {
    let mut queue = UnifiedEventQueue::new();

    assert!(queue.push_note_expression(
        10,
        0,
        42,
        60,
        0,
        crate::graph::NoteExpression::Tuning(-0.5),
    ));

    assert!(queue.push_param_change(20, 0, 0, 0.5));

    queue.sort();

    let ev0 = queue.pop_at(10).unwrap();
    assert_eq!(ev0.note_id, 42);
    assert_eq!(ev0.key, 60);
    assert_eq!(ev0.channel, 0);
    assert!(matches!(ev0.kind, EventKind::NoteExpression(_)));

    let ev1 = queue.pop_at(20).unwrap();
    assert_eq!(ev1.note_id, WILDCARD);
    assert_eq!(ev1.key, WILDCARD);
    assert_eq!(ev1.channel, WILDCARD);
}

#[test]
fn test_note_id_event_targeting() {
    let mut queue = UnifiedEventQueue::new();

    assert!(
        queue.push_note_expression(15, 0, 1, 60, 0, crate::graph::NoteExpression::Tuning(1.0),)
    );
    assert!(
        queue.push_note_expression(15, 0, 2, 62, 0, crate::graph::NoteExpression::Tuning(2.0),)
    );

    assert!(queue.push_param_change(15, 0, 0, 0.5));

    queue.sort();

    let mut voice_1_count = 0;
    let mut voice_2_count = 0;

    while let Some(ev) = queue.pop_at(15) {
        if ev.note_id == 1 || ev.note_id == WILDCARD {
            voice_1_count += 1;
        }
        if ev.note_id == 2 || ev.note_id == WILDCARD {
            voice_2_count += 1;
        }
    }

    assert_eq!(voice_1_count, 2);
    assert_eq!(voice_2_count, 2);

    assert!(queue.pop_at(15).is_none());
}

#[test]
fn test_note_expression_event() {
    use crate::graph::NoteExpression;

    let mut queue = UnifiedEventQueue::new();

    let expressions = [
        NoteExpression::Volume(0.8),
        NoteExpression::Pan(0.5),
        NoteExpression::Tuning(2.0),
        NoteExpression::Vibrato(0.3),
        NoteExpression::Expression(0.9),
        NoteExpression::Brightness(0.6),
        NoteExpression::Pressure(0.7),
    ];

    for (i, expr) in expressions.iter().enumerate() {
        assert!(queue.push_note_expression(i as u32, 0, i as i16, 60, 0, *expr,));
    }

    assert_eq!(queue.len(), 7);
    queue.sort();

    for (i, expected_expr) in expressions.iter().enumerate() {
        let ev = queue.pop_at(i as u32).unwrap();
        assert_eq!(ev.note_id, i as i16);
        match ev.kind {
            EventKind::NoteExpression(expr) => {
                assert_eq!(expr.clap_id(), expected_expr.clap_id());
            }
            _ => panic!("Expected NoteExpression, got {:?}", ev.kind),
        }
    }
}

#[test]
fn test_events_for_node() {
    let mut queue = UnifiedEventQueue::new();
    queue.push_param_change(0, 0, 0, 1.0);
    queue.push_param_change(10, 1, 0, 2.0);
    queue.push_param_change(20, 0, 1, 3.0);
    queue.push_midi(
        30,
        1,
        MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    );
    queue.push_param_change(40, 0, 0, 4.0);
    queue.sort();

    let node0_events: Vec<_> = queue.events_for_node(0).collect();
    assert_eq!(node0_events.len(), 3, "Node 0 should have 3 events");
    assert_eq!(node0_events[0].timestamp, 0);
    assert_eq!(node0_events[1].timestamp, 20);
    assert_eq!(node0_events[2].timestamp, 40);

    assert_eq!(
        queue.events_for_node(1).count(),
        2,
        "Node 1 should have 2 events"
    );
}

#[test]
fn test_param_changes_for_node() {
    let mut queue = UnifiedEventQueue::new();
    queue.push_param_change(0, 0, 0, 1.0);
    queue.push_midi(
        5,
        0,
        MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    );
    queue.push_param_change(10, 0, 1, 2.0);
    queue.push_param_change(20, 0, 0, 3.0);
    queue.sort();

    let (changes, count) = queue.param_changes_for_node::<16>(0);
    assert_eq!(count, 3, "Should find 3 param changes (MIDI filtered out)");
    assert_eq!(
        changes[0],
        (0, 0, 1.0),
        "First change: param 0 = 1.0 at t=0"
    );
    assert_eq!(
        changes[1],
        (10, 1, 2.0),
        "Second change: param 1 = 2.0 at t=10"
    );
    assert_eq!(
        changes[2],
        (20, 0, 3.0),
        "Third change: param 0 = 3.0 at t=20"
    );
}

#[test]
fn test_param_changes_overflow() {
    let mut queue = UnifiedEventQueue::new();
    for i in 0..10 {
        queue.push_param_change(i as u32, 0, 0, i as f32);
    }
    queue.sort();

    let (changes, count) = queue.param_changes_for_node::<4>(0);
    assert_eq!(count, 4);
    assert_eq!(changes[0].2, 0.0);
    assert_eq!(changes[3].2, 3.0);
}

#[cfg(feature = "std")]
#[test]
fn test_retrospective_midi_buffer() {
    let buffer = get_retro_midi_buffer();

    let event1 = CapturedMidiEvent {
        raw: [0x90, 60, 127],
        system_timestamp_micros: 1000,
        known_transport_beat: 1.0,
        bpm_at_time: 120.0,
    };

    let event2 = CapturedMidiEvent {
        raw: [0x80, 60, 0],
        system_timestamp_micros: 2000,
        known_transport_beat: 1.5,
        bpm_at_time: 120.0,
    };

    buffer.events.push(event1).unwrap();
    buffer.events.push(event2).unwrap();

    let ev1 = buffer.events.pop().unwrap();
    assert_eq!(ev1.raw, [0x90, 60, 127]);
    assert_eq!(ev1.known_transport_beat, 1.0);

    let ev2 = buffer.events.pop().unwrap();
    assert_eq!(ev2.raw, [0x80, 60, 0]);
    assert_eq!(ev2.known_transport_beat, 1.5);
}
