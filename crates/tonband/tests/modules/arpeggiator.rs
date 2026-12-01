use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::arpeggiator::ArpeggiatorNode,
};

use crate::harness::TestHarness;

#[test]
fn test_arpeggiator_node() {
    let mut harness = TestHarness::new();
    let mut arp = ArpeggiatorNode::default();
    harness.set_playing(true);

    // Hold a note: 60
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let inputs = vec![DataValue::Midi(midi_buf)];
    let outputs = harness.process(&mut arp, inputs, 4410); // 0.1s

    // Check MIDI output
    if let DataValue::Midi(buf) = &outputs[0] {
        let events: Vec<_> = buf.iter().collect();
        // Should have NoteOn for 60
        let has_notes = events
            .iter()
            .any(|e| matches!(e.event, MidiEvent::NoteOn { .. }));
        assert!(has_notes, "Arpeggiator should play notes");
    }
}

#[test]
fn test_arpeggiator_modes() {
    let mut harness = TestHarness::new();
    let mut arp = ArpeggiatorNode::default();
    harness.set_playing(true);

    // Set rate to 10Hz for easy calculation (100ms per step)
    arp.set_parameter("rate", DataValue::Control(10.0));

    // Send 3 notes: 60, 64, 67
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 0.8,
        },
    });
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 0.8,
        },
    });

    let inputs = vec![DataValue::Midi(midi_buf)];

    // Process 350ms in chunks (triggers 4 notes at 10Hz).

    let mut all_note_ons = Vec::new();

    // First block: send MIDI inputs
    let outputs = harness.process(&mut arp, inputs, 4410); // 100ms
    collect_note_ons(&outputs, &mut all_note_ons);

    // Subsequent blocks: send empty MIDI
    for _ in 0..3 {
        let empty_inputs = vec![DataValue::Midi(harness.pool.get_midi_buffer())];
        let outputs = harness.process(&mut arp, empty_inputs, 4410); // 100ms each
        collect_note_ons(&outputs, &mut all_note_ons);
    }

    // Default mode is Up. Should play 60, 64, 67, 60...
    assert!(
        all_note_ons.len() >= 3,
        "Should have recorded at least 3 note ons"
    );
    assert_eq!(all_note_ons[0], 60);
    assert_eq!(all_note_ons[1], 64);
    assert_eq!(all_note_ons[2], 67);
}

fn collect_note_ons(outputs: &[DataValue], all_note_ons: &mut Vec<u8>) {
    if let Some(DataValue::Midi(buf)) = outputs.first() {
        for event in buf.iter() {
            if let MidiEvent::NoteOn { note, velocity, .. } = event.event
                && velocity > 0.0
            {
                all_note_ons.push(note);
            }
        }
    }
}
