use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
    modules::tuning_node::TuningNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 256;

#[test]
fn test_tuning_node_default_creates() {
    let node = TuningNode::default();
    // Just verify it constructs without panic
    assert!(
        node.state.pitch_bend_range_semitones > 0.0,
        "Default pitch bend range should be positive"
    );
}

#[test]
fn test_tuning_node_passes_midi() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TuningNode::default();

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
    assert!(!outputs.is_empty(), "TuningNode should produce output");

    // Without a tuning loaded, notes should pass through
    if let Some(DataValue::Midi(buf)) = outputs.first() {
        assert!(
            !buf.as_vec().is_empty(),
            "TuningNode should pass through MIDI events"
        );
    }
}
