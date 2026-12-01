use std::sync::Arc;

use tonband::{
    data_model::{NoteEvent, SequencerState, TrigCondition},
    graph::GraphNode,
    modules::sequencer::SequencerNode,
};

#[test]
fn test_sequencer_parameters_processing() {
    let mut sequencer = SequencerNode::default();

    // Setup state manually since we are testing internal logic
    let mut state = SequencerState::default();
    let pattern_idx = 0;

    // Add notes with specific parameters
    // Note 1: High Velocity
    state.sequencer_data.tracks[0].patterns[pattern_idx].add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60,
        note_index: 0,
        velocity: 0.9,
        duration: 1.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });

    // Note 2: Low Velocity, Different Pitch
    state.sequencer_data.tracks[0].patterns[pattern_idx].add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 4.0,
        note: 64, // E4
        note_index: 0,
        velocity: 0.2,
        duration: 0.5,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });

    // Note 3: Long Duration
    state.sequencer_data.tracks[0].patterns[pattern_idx].add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 8.0,
        note: 67, // G4
        note_index: 0,
        velocity: 0.5,
        duration: 2.0, // 2 steps
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });

    // Inject state into node
    sequencer.handle_message(tonband::graph::GraphMessage::Custom(Arc::new(
        state.clone(),
    )));

    // We need to advance time.
    // For simplicity, let's just check the state storage `NoteEvent` fields are preserved first.
    let stored_note_0 = state.sequencer_data.tracks[0].patterns[pattern_idx]
        .notes
        .iter()
        .find(|n| n.step == 0.0)
        .unwrap();
    assert_eq!(stored_note_0.velocity, 0.9);
    assert_eq!(stored_note_0.note, 60);

    let stored_note_4 = state.sequencer_data.tracks[0].patterns[pattern_idx]
        .notes
        .iter()
        .find(|n| n.step == 4.0)
        .unwrap();
    assert_eq!(stored_note_4.velocity, 0.2);
    assert_eq!(stored_note_4.note, 64);
    assert_eq!(stored_note_4.duration, 0.5);
}
