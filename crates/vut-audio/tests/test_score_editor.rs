use bevy::prelude::*;
use vut_audio::widgets::score_editor::{NoteView, ScoreClef, ScoreEditor, ScoreEditorState};

#[test]
fn test_score_editor_creation() {
    let mut harness = vut_audio::new_audio_test_harness();

    let score_editor = ScoreEditor::new();

    harness.spawn(score_editor);

    // Find the entity with ScoreEditorState
    let state_entities = harness.query_entities::<ScoreEditorState>();
    assert_eq!(state_entities.len(), 1);

    let state_entity = state_entities[0];
    let state = harness.get::<ScoreEditorState>(state_entity);

    assert_eq!(state.notes.len(), 5); // Default notes count in score_editor.rs is 5
    assert!((state.zoom_x - 100.0).abs() < f32::EPSILON);
    assert_eq!(state.clef, ScoreClef::Treble);
}

#[test]
fn test_score_data_model() {
    let note = vut_audio::widgets::score_editor::ScoreNote::default();
    assert_eq!(note.pitch, 60);
    assert_eq!(note.start_beat, 0.0);
    assert_eq!(note.duration_beats, 1.0);
    assert!(!note.is_rest);

    let ts = vut_audio::widgets::score_editor::TimeSignature::default();
    assert_eq!(ts.numerator, 4);
    assert_eq!(ts.denominator, 4);
}

#[test]
fn test_score_editor_note_positions() {
    let mut harness = vut_audio::new_audio_test_harness();

    let score_editor = ScoreEditor::new();

    harness.spawn(score_editor);

    let note_entities = harness.query_entities::<NoteView>();
    assert_eq!(note_entities.len(), 5);

    // Middle C (pitch 60) position check: diatonic 0, octave 4 -> Y=150.0. Top = 150.0 - 5.0 = 145.0.

    let mut found_middle_c = false;
    for entity in note_entities {
        let view = harness.get::<NoteView>(entity);
        let node = harness.get::<Node>(entity);

        if view.index == 0 {
            // First note in default state is Middle C
            if let Val::Px(top) = node.top {
                assert!(
                    (top - 145.0).abs() < f32::EPSILON,
                    "Expected top to be 145.0, got {top}"
                );
                found_middle_c = true;
            }
        }
    }
    assert!(found_middle_c, "Middle C note view not found or incorrect");
}

#[test]
fn test_sync_sequencer_to_score_editor() {
    let mut harness = vut_audio::new_audio_test_harness();

    let score_editor = ScoreEditor::new();
    let score_editor_entity = harness.spawn(score_editor);

    // Tick once to handle initial spawn and sync from defaults
    harness.tick(1);

    // Initialize SequencerState
    let mut sequencer_state = audio_engine::data_model::sequencer::state::SequencerState {
        active_track_index: 0,
        current_pattern_index: 0,
        ..Default::default()
    };

    let mut pattern = audio_engine::data_model::sequencer::pattern::Pattern::default();
    pattern.clear();
    pattern.add_note(audio_engine::data_model::sequencer::NoteEvent {
        step: 4.0,     // Beat 1
        note: 72,      // C5
        duration: 4.0, // 1 beat
        ..Default::default()
    });

    sequencer_state.sequencer_data.tracks[0].patterns[0] = pattern;

    harness.app.insert_resource(sequencer_state);

    // Add the sync system
    harness.app.add_systems(
        Update,
        vut_audio::widgets::score_editor::sync_sequencer_to_score_editor,
    );

    // Tick again to run the system
    harness.tick(1);

    // Verify that ScoreEditorState has been updated
    let state = harness.get::<ScoreEditorState>(score_editor_entity);

    // Expected exactly 1 note since the sync system clears previous notes
    assert_eq!(state.notes.len(), 1);
    assert_eq!(state.notes[0].pitch, 72);
    assert_eq!(state.notes[0].start_beat, 1.0); // 4.0 steps / 4
    assert_eq!(state.notes[0].duration_beats, 1.0); // 4.0 steps / 4
}

#[test]
fn test_sync_score_editor_to_sequencer() {
    let mut harness = vut_audio::new_audio_test_harness();

    let sequencer_state = audio_engine::data_model::sequencer::state::SequencerState::default();
    harness.app.insert_resource(sequencer_state);

    harness.app.add_systems(
        Update,
        vut_audio::widgets::score_editor::sync_score_editor_to_sequencer,
    );

    let score_editor = ScoreEditor::new();
    harness.spawn(score_editor);

    let state_entities = harness.query_entities::<ScoreEditorState>();
    let state_entity = state_entities[0];

    // Modify a note in ScoreEditorState
    let mut state = harness
        .app
        .world_mut()
        .get_mut::<ScoreEditorState>(state_entity)
        .unwrap();
    state.notes.clear();
    state
        .notes
        .push(vut_audio::widgets::score_editor::ScoreNote {
            pitch: 65,
            start_beat: 2.0,
            duration_beats: 1.5,
            is_rest: false,
            velocity: 0.8,
        });

    harness.tick(1);

    // Verify SequencerState
    let sequencer_state = harness
        .app
        .world()
        .resource::<audio_engine::data_model::sequencer::state::SequencerState>();
    let track_idx = sequencer_state.active_track_index;
    let pattern_idx = sequencer_state.current_pattern_index;
    let pattern = &sequencer_state.sequencer_data.tracks[track_idx].patterns[pattern_idx];

    let notes = pattern.active_notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note, 65);
    assert_eq!(notes[0].step, 8.0); // 2.0 beats * 4 steps
    assert_eq!(notes[0].duration, 6.0); // 1.5 beats * 4 steps
}
