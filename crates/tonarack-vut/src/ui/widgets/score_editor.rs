use bevy::prelude::*;
use tonarack::core::{
    data_model::{NoteEvent, SequencerState},
    state::TonaRackState,
};
use vut_audio::widgets::score_editor::{ScoreEditorState, ScoreNote};

/// Tracks the last notes snapshot synchronized with `SequencerState`.
///
/// Prevents pulling sequencer notes into `ScoreEditorState` from immediately
/// bouncing back into `push_score_editor_to_sequencer` and overwriting `NoteEvent` metadata.
#[derive(Resource, Default, Debug, Clone)]
pub struct ScoreEditorSyncState {
    /// Snapshot of `ScoreEditorState::notes` produced by the last pull or push.
    pub last_pulled_notes: Option<Vec<ScoreNote>>,
}

/// Plugin to integrate the `ScoreEditor` VUT widget with the central `TonaRackState` MIDI sequencer.
#[derive(Debug)]
pub struct ScoreEditorPlugin;

impl Plugin for ScoreEditorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScoreEditorSyncState>().add_systems(
            Update,
            (
                pull_sequencer_to_score_editor,
                push_score_editor_to_sequencer,
            )
                .chain(),
        );
    }
}

/// Pulls the active pattern's notes from `SequencerState` into the `ScoreEditorState`
/// whenever the user switches tracks or patterns.
pub fn pull_sequencer_to_score_editor(
    state: Res<TonaRackState>,
    mut score_editor_q: Query<&mut ScoreEditorState>,
    mut sync_state: Option<ResMut<ScoreEditorSyncState>>,
    mut last_indices: Local<(usize, usize, bool)>,
) {
    let Some(sequencer_state) = state.get_global::<SequencerState>() else {
        return;
    };
    let Some(mut score_state) = score_editor_q.iter_mut().next() else {
        return;
    };

    let track_idx = sequencer_state.active_track_index;
    let pattern_idx = sequencer_state.current_pattern_index;

    // We use a boolean flag in Local to also force a pull on the first frame an editor exists.
    let is_first_run = !last_indices.2;

    if (is_first_run || last_indices.0 != track_idx || last_indices.1 != pattern_idx)
        && let Some(track_data) = sequencer_state.sequencer_data.tracks.get(track_idx)
        && let Some(pattern) = track_data.patterns.get(pattern_idx)
    {
        *last_indices = (track_idx, pattern_idx, true);

        score_state.notes.clear();
        for note in pattern.active_notes() {
            score_state.notes.push(ScoreNote {
                pitch: note.note,
                start_beat: f64::from(note.step),
                duration_beats: f64::from(note.duration),
                velocity: note.velocity,
                is_rest: false,
            });
        }

        if let Some(sync) = sync_state.as_deref_mut() {
            sync.last_pulled_notes = Some(score_state.notes.clone());
        }
    }
}

/// Pushes user modifications from the `ScoreEditorState` back into the `SequencerState`.
pub fn push_score_editor_to_sequencer(
    mut state: ResMut<TonaRackState>,
    score_editor_q: Query<&ScoreEditorState, Changed<ScoreEditorState>>,
    mut sync_state: Option<ResMut<ScoreEditorSyncState>>,
) {
    let Some(score_state) = score_editor_q.iter().next() else {
        return;
    };
    if let Some(sync) = sync_state.as_deref()
        && sync.last_pulled_notes.as_deref() == Some(score_state.notes.as_slice())
    {
        return;
    }

    if let Some(sequencer_state) = state.get_global_mut::<SequencerState>() {
        let track_idx = sequencer_state.active_track_index;
        let pattern_idx = sequencer_state.current_pattern_index;

        if let Some(track_data) = sequencer_state.sequencer_data.tracks.get_mut(track_idx)
            && let Some(pattern) = track_data.patterns.get_mut(pattern_idx)
        {
            pattern.active_notes_mut().clear();
            for score_note in &score_state.notes {
                if score_note.is_rest {
                    continue;
                }
                pattern.add_note(NoteEvent {
                    step: (score_note.start_beat as f32).max(0.0),
                    note: score_note.pitch.min(127),
                    duration: (score_note.duration_beats as f32).max(0.0),
                    velocity: score_note.velocity,
                    ..Default::default()
                });
            }
            if let Some(sync) = sync_state.as_deref_mut() {
                sync.last_pulled_notes = Some(score_state.notes.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::data_model::sequencer::{NoteEvent, SequencerState};
    use tonarack::core::state::TonaRackState;
    use vut_audio::widgets::score_editor::{
        NoteView, ScoreEditorState, ScoreNote, update_score_editor_elements,
    };

    use super::*;

    #[test]
    fn test_score_editor_drag_boundary_update_loop() {
        let mut app = App::new();
        app.add_systems(Update, update_score_editor_elements);

        // Simulate dragging midi notes outside the visible viewport (extreme values)
        let extreme_notes = vec![
            ScoreNote {
                pitch: 0,
                start_beat: -100.0,
                duration_beats: 1.0,
                velocity: 0.8,
                is_rest: false,
            }, // Clamped drag beyond 0
            ScoreNote {
                pitch: 255,
                start_beat: 1.0,
                duration_beats: 1.0,
                velocity: 0.8,
                is_rest: false,
            }, // Unclamped extreme pitch
            ScoreNote {
                pitch: 60,
                start_beat: f64::MAX,
                duration_beats: 1.0,
                velocity: 0.8,
                is_rest: false,
            }, // Extreme time
            ScoreNote {
                pitch: 60,
                start_beat: f64::NAN,
                duration_beats: 1.0,
                velocity: 0.8,
                is_rest: false,
            }, // Malformed time
        ];

        app.world_mut().spawn(ScoreEditorState {
            notes: extreme_notes,
            ..Default::default()
        });

        // Spawn NoteViews
        app.world_mut()
            .spawn((NoteView { index: 0 }, Node::default()));
        app.world_mut()
            .spawn((NoteView { index: 1 }, Node::default()));
        app.world_mut()
            .spawn((NoteView { index: 2 }, Node::default()));
        app.world_mut()
            .spawn((NoteView { index: 3 }, Node::default()));

        // Ensure no unhandled exceptions in the UI update loop
        app.update();

        // Assert layout parameters handled the extreme values gracefully
        let mut q = app.world_mut().query::<&Node>();
        for node in q.iter(app.world()) {
            if let Val::Px(v) = node.top {
                assert!(!v.is_nan(), "UI update loop resulted in NaN layout for top");
            }
        }
    }

    #[test]
    fn test_score_editor_push_bounds() {
        let mut app = App::new();
        app.add_systems(Update, push_score_editor_to_sequencer);

        let mut state = TonaRackState::new_default();
        if let Some(seq) = state.get_global_mut::<SequencerState>() {
            seq.active_track_index = 0;
            seq.current_pattern_index = 0;
            if seq.sequencer_data.tracks.is_empty() {
                seq.sequencer_data
                    .tracks
                    .push(audio_engine::data_model::sequencer::state::TrackData::default());
            }
        }
        app.insert_resource(state);

        let extreme_notes = vec![
            ScoreNote {
                pitch: 127,
                start_beat: -5.0,
                duration_beats: -1.0,
                velocity: 0.8,
                is_rest: false,
            },
            ScoreNote {
                pitch: 255,
                start_beat: 100_000.0,
                duration_beats: 1.0,
                velocity: 0.8,
                is_rest: false,
            },
        ];

        app.world_mut().spawn(ScoreEditorState {
            notes: extreme_notes,
            ..Default::default()
        });

        // Trigger the Changed<ScoreEditorState> logic by updating
        app.update();

        // Verify values are processed correctly and don't trigger crashes in Sequencer pushing
        let state = app.world().get_resource::<TonaRackState>().unwrap();
        let seq = state.get_global::<SequencerState>().unwrap();
        let pattern = &seq.sequencer_data.tracks[0].patterns[0];
        let notes: Vec<NoteEvent> = pattern.active_notes().clone();

        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].step, 0.0);
        assert_eq!(notes[1].note, 127);
    }

    #[test]
    fn test_score_editor_pull_does_not_clobber_metadata_and_waits_for_entity() {
        let mut app = App::new();
        app.add_plugins(ScoreEditorPlugin);

        let mut state = TonaRackState::new_default();
        if let Some(seq) = state.get_global_mut::<SequencerState>() {
            seq.active_track_index = 0;
            seq.current_pattern_index = 0;
            if seq.sequencer_data.tracks.is_empty() {
                seq.sequencer_data
                    .tracks
                    .push(audio_engine::data_model::sequencer::state::TrackData::default());
            }
            let pattern = &mut seq.sequencer_data.tracks[0].patterns[0];
            pattern.active_notes_mut().clear();
            pattern.add_note(NoteEvent {
                step: 2.0,
                note: 67,
                duration: 1.5,
                velocity: 0.9,
                probability: 0.35,
                ratchet: 3,
                nudge: 0.125,
                cv1: 0.65,
                cv2: 0.25,
                ..Default::default()
            });
        }
        app.insert_resource(state);

        // Frame 1: run before any ScoreEditorState entity exists; last_indices must NOT lock out first pull.
        app.update();

        // Frame 2: spawn ScoreEditorState and run chained pull -> push.
        let editor = app.world_mut().spawn(ScoreEditorState::default()).id();
        app.update();

        // Verify pull populated ScoreEditorState from SequencerState.
        let pulled = app.world().get::<ScoreEditorState>(editor).unwrap();
        assert_eq!(pulled.notes.len(), 1);
        assert_eq!(pulled.notes[0].pitch, 67);
        assert!((pulled.notes[0].start_beat - 2.0).abs() < 1e-5);

        // Verify pull did NOT trigger push clobbering rich NoteEvent metadata.
        {
            let tonarack_state = app.world().resource::<TonaRackState>();
            let seq = tonarack_state.get_global::<SequencerState>().unwrap();
            let notes = seq.sequencer_data.tracks[0].patterns[0].active_notes();
            assert_eq!(notes.len(), 1);
            assert!((notes[0].probability - 0.35).abs() < 1e-6);
            assert_eq!(notes[0].ratchet, 3);
            assert!((notes[0].nudge - 0.125).abs() < 1e-6);
            assert!((notes[0].cv1 - 0.65).abs() < 1e-6);
            assert!((notes[0].cv2 - 0.25).abs() < 1e-6);
        }

        // Frame 3: genuine user edit in ScoreEditorState must push back to SequencerState.
        app.world_mut()
            .get_mut::<ScoreEditorState>(editor)
            .unwrap()
            .notes
            .push(ScoreNote {
                pitch: 72,
                start_beat: 4.0,
                duration_beats: 1.0,
                velocity: 0.75,
                is_rest: false,
            });
        app.update();

        let tonarack_state = app.world().resource::<TonaRackState>();
        let seq = tonarack_state.get_global::<SequencerState>().unwrap();
        let notes = seq.sequencer_data.tracks[0].patterns[0].active_notes();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[1].note, 72);
    }
}
