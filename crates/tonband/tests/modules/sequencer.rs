use tonband::{
    data_model::{SequencerData, TrigCondition},
    events::MidiEvent,
    graph::DataValue,
    modules::sequencer::SequencerNode,
};

use crate::harness::TestHarness;

#[test]
fn test_sequencer_node() {
    let mut harness = TestHarness::new();
    let mut seq = SequencerNode::default();
    harness.set_playing(true);

    // Setup sequence: Track 0, Step 0, Note 60
    let mut data = SequencerData::default();
    // data.tracks[track].patterns[pattern]
    data.tracks[0].patterns[0].add_note(tonband::data_model::NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        ..Default::default()
    });

    // Send update message (simulated via handle_message or direct set if pub)
    // SequencerNode fields are public
    seq.sequence_data = data;

    let inputs = vec![];
    let outputs = harness.process(&mut seq, inputs, 100);

    assert_ne!(outputs.len(), 0);
    // MIDI output
    if let DataValue::Midi(buf) = &outputs[0] {
        assert!(!buf.is_empty(), "Sequencer should produce MIDI events");
        let events: Vec<_> = buf.iter().collect();
        let has_note_on = events
            .iter()
            .any(|e| matches!(e.event, MidiEvent::NoteOn { note: 60, .. }));
        assert!(has_note_on, "Sequencer should trigger Note 60");
    } else {
        panic!("Sequencer output 0 should be MIDI");
    }
}
