use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
    modules::midi_utilities::NoteToFrequencyNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 256;

#[test]
fn test_note_to_freq_note_on() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = NoteToFrequencyNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    // Note 69 = A4 = 440 Hz
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 1.0,
        },
    });

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], FRAMES);
    // First output should be frequency (Control)
    if let Some(DataValue::Control(freq)) = outputs.first() {
        assert!(
            (*freq - 440.0).abs() < 1.0,
            "Note 69 should produce ~440Hz, got {freq}"
        );
    }
}

#[test]
fn test_note_to_freq_note_off_gate() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = NoteToFrequencyNode::default();

    // Send NoteOn
    let mut midi_on = harness.pool.get_midi_buffer();
    midi_on.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    let outputs_on = harness.process(&mut node, vec![DataValue::Midi(midi_on)], FRAMES);
    // Gate should be 1.0
    if let Some(DataValue::Control(gate)) = outputs_on.get(1) {
        assert!(
            (*gate - 1.0).abs() < 0.01,
            "Gate should be 1.0 after NoteOn, got {gate}"
        );
    }

    // Send NoteOff
    let mut midi_off = harness.pool.get_midi_buffer();
    midi_off.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    let outputs_off = harness.process(&mut node, vec![DataValue::Midi(midi_off)], FRAMES);
    // Gate should be 0.0
    if let Some(DataValue::Control(gate)) = outputs_off.get(1) {
        assert!(
            (*gate).abs() < 0.01,
            "Gate should be 0.0 after NoteOff, got {gate}"
        );
    }
}

#[test]
fn test_note_to_freq_different_notes() {
    let mut harness = TestHarness::new().with_channels(2);

    let freq_for_note = |harness: &mut TestHarness, note: u8| -> f32 {
        let mut node = NoteToFrequencyNode::default();
        let mut midi_buf = harness.pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 1.0,
            },
        });
        let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], FRAMES);
        match outputs.first() {
            Some(DataValue::Control(freq)) => *freq,
            _ => 0.0,
        }
    };

    let freq_c4 = freq_for_note(&mut harness, 60); // ~261.6 Hz
    let freq_a4 = freq_for_note(&mut harness, 69); // ~440 Hz

    assert!(
        freq_a4 > freq_c4,
        "A4 should be higher than C4: C4={freq_c4}, A4={freq_a4}"
    );
    assert!(
        (freq_a4 - 440.0).abs() < 1.0,
        "A4 should be ~440Hz, got {freq_a4}"
    );
}
