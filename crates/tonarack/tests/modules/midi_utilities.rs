use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::midi_utilities::NoteToFrequencyNode,
};

use crate::common::TestContextBuilder;

#[test]
fn test_note_to_frequency() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = NoteToFrequencyNode::default();
    let frames = 64;

    // Input 0: Note Number (Control)
    // A4 is 69 -> 440 Hz
    let inputs = vec![DataValue::Control(69.0)];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();

    // NoteToFrequencyNode outputs Control frequency
    if let DataValue::Control(freq) = outputs[0] {
        assert!((freq - 440.0).abs() < 0.1, "Expected 440Hz for Note 69");
    } else {
        panic!(
            "Expected Control output with frequency value, got {:?}",
            outputs[0]
        );
    }
}
