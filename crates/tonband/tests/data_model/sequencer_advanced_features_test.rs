use std::sync::Arc;

use tonband::{
    data_model::{NoteEvent, SequencerData},
    graph::{GraphMessage, GraphNode},
    modules::sequencer::{SequencerCommand, SequencerNode},
};

#[test]
fn test_sequencer_generate_euclidean() {
    let mut node = SequencerNode::default();

    // Set up euclidean parameters for track 0
    node.sequence_data.tracks[0].euclidean.hits = 4;
    node.sequence_data.tracks[0].euclidean.steps = 16;
    node.sequence_data.tracks[0].euclidean.offset = 0;
    node.sequence_data.tracks[0].euclidean.note = 60;
    node.sequence_data.tracks[0].euclidean.probability = 1.0;

    // Send GenerateEuclidean command
    let cmd = SequencerCommand::GenerateEuclidean(0);
    node.handle_message(GraphMessage::Custom(Arc::new(cmd)));

    // Verify pattern
    let pattern = &node.sequence_data.tracks[0].patterns[0];
    assert_eq!(pattern.notes.len(), 4, "Should have generated 4 notes");

    // Euclidean(4, 16) produces hits at steps where bucket >= n.
    // Let's check the steps.
    let steps: Vec<f32> = pattern.notes.iter().map(|n| n.step).collect();
    assert_eq!(steps, vec![3.0, 7.0, 11.0, 15.0]);
}

#[test]
fn test_sequencer_mutate_pattern() {
    let mut node = SequencerNode::default();

    // Add a note to track 0, pattern 0
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 1.0,
        ..Default::default()
    });
    node.sequence_data = data;

    // Send MutatePattern command (amount 1.0 to guarantee mutation)
    let cmd = SequencerCommand::MutatePattern(0, 1.0);
    node.handle_message(GraphMessage::Custom(Arc::new(cmd)));

    // Verify pattern mutated
    let pattern = &node.sequence_data.tracks[0].patterns[0];
    assert_ne!(pattern.notes.len(), 0);
    let note = &pattern.notes[0];

    // Mutation might change note index, velocity, or nudge.
    // Let's check if at least one changed.
    let note_changed = note.note_index != 0;
    let velocity_changed = (note.velocity - 1.0).abs() > 0.01;
    let nudge_changed = note.nudge != 0.0;

    assert!(
        note_changed || velocity_changed || nudge_changed,
        "Pattern should have mutated"
    );
}
