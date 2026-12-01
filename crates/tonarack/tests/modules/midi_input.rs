use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::midi_input::MidiInputNode,
};

use crate::common::{TestContextBuilder, expect_midi_output};

#[test]
fn test_midi_input_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MidiInputNode::default();
    let frames = 64;

    let inputs = vec![];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();

    // MidiInputNode should produce at least 1 output (Midi)
    assert!(
        !outputs.is_empty(),
        "MidiInput should produce at least one output"
    );
    let midi_out = expect_midi_output(&outputs, 0);
    assert!(
        midi_out.is_empty(),
        "Expected empty MIDI output with no injected events"
    );
}
