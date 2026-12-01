use tonband::{
    AudioBufferPool, MidiEvent, TimedMidiEvent,
    graph::{DataValue, GraphNode},
    modules::midi_output::MidiOutputNode,
};

use crate::harness::TestHarness;

/// Tests that the `MidiOutputNode` collects MIDI events from its input.
#[test]
fn test_midi_output_process() {
    let mut harness = TestHarness::new();
    let mut node = MidiOutputNode::default();

    let event = TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    };

    let midi_buf = AudioBufferPool::midi_from(vec![event]);
    let inputs = vec![DataValue::Midi(midi_buf)];

    let outputs = harness.process(&mut node, inputs, 100);
    // MidiOutputNode returns an empty batch
    assert_eq!(outputs.len(), 0);

    let collected = node.get_midi_output();
    assert!(collected.is_some());
    let events = collected.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].timing, 10);
    assert_eq!(events[0].event, event.event);

    // Second call should be None as it clears the events
    assert!(node.get_midi_output().is_none());
}

/// Tests that the `MidiOutputNode` returns `None` when no events have been processed.
#[test]
fn test_midi_output_empty() {
    let mut node = MidiOutputNode::default();
    assert!(node.get_midi_output().is_none());
}
