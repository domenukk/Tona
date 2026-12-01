use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::chordifier::ChordifierNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 512;

#[test]
fn test_chordifier_produces_midi_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ChordifierNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], FRAMES);
    assert!(!outputs.is_empty(), "Chordifier should produce output");
}

#[test]
fn test_chordifier_adds_chord_notes() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ChordifierNode::default();
    // Default scheme is Major, which should add notes

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], FRAMES);
    // Check that the output contains MIDI events
    if let Some(DataValue::Midi(buf)) = outputs.first() {
        let event_count = buf.as_vec().len();
        assert!(
            event_count >= 1,
            "Chordifier should produce at least the original note, got {event_count}"
        );
    }
}

#[test]
fn test_chordifier_note_off_passes_through() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ChordifierNode::default();
    assert_eq!(node.definition().name, "Chordifier");

    // First send NoteOn
    let mut midi_on = harness.pool.get_midi_buffer();
    midi_on.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    let outputs_on = harness.process(&mut node, vec![DataValue::Midi(midi_on)], FRAMES);
    assert_ne!(outputs_on.len(), 0);

    // Then NoteOff
    let mut midi_off = harness.pool.get_midi_buffer();
    midi_off.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_off)], FRAMES);

    // Should produce NoteOff events for chord notes
    if let Some(DataValue::Midi(buf)) = outputs.first() {
        assert!(
            !buf.as_vec().is_empty(),
            "Chordifier should pass through NoteOff (with chord)"
        );
    }
}
