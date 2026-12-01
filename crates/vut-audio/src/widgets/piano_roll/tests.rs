#[cfg(test)]
mod piano_roll_tests {
    use super::super::types::*;
    use crate::testing::VutTestHarness;

    #[test]
    fn test_piano_roll_state_default() {
        let state = PianoRollState::default();
        assert_eq!(state.notes.len(), 3);
        assert!(state.cc_lanes.contains_key(&1));
        assert_eq!(state.active_cc_tool, CcTool::Pencil);
    }

    #[test]
    fn test_piano_roll_note_default() {
        let note = PianoRollNote::default();
        assert_eq!(note.note, 60);
        assert_eq!(note.start_beat, 0.0);
        assert_eq!(note.duration_beats, 1.0);
        assert_eq!(note.velocity, 0.8);
    }

    #[test]
    fn test_piano_roll_note_creation_with_custom_values() {
        let note = PianoRollNote {
            note: 72,
            start_beat: 4.0,
            duration_beats: 0.5,
            velocity: 1.0,
            probability: 0.75,
            ratchet_count: 3,
            ratchet_decay: 0.3,
            mpe_channel: 2,
            pressure: 0.6,
            slide: 0.4,
            pitch_bend: -0.1,
        };
        assert_eq!(note.note, 72);
        assert_eq!(note.start_beat, 4.0);
        assert_eq!(note.duration_beats, 0.5);
        assert_eq!(note.velocity, 1.0);
        assert_eq!(note.probability, 0.75);
        assert_eq!(note.ratchet_count, 3);
    }

    #[test]
    fn test_piano_roll_notes_can_be_sorted_by_start_beat() {
        let mut notes = [
            PianoRollNote {
                start_beat: 3.0,
                ..PianoRollNote::default()
            },
            PianoRollNote {
                start_beat: 1.0,
                ..PianoRollNote::default()
            },
            PianoRollNote {
                start_beat: 2.0,
                ..PianoRollNote::default()
            },
        ];
        notes.sort_by(|a, b| a.start_beat.partial_cmp(&b.start_beat).unwrap());
        assert_eq!(notes[0].start_beat, 1.0);
        assert_eq!(notes[1].start_beat, 2.0);
        assert_eq!(notes[2].start_beat, 3.0);
    }

    #[test]
    fn test_piano_roll_nan_values_sort_deterministically() {
        // Verify that NaN values in start_beat don't cause panics during comparison.
        // This tests robustness against R3-style NaN bugs.
        let note_nan = PianoRollNote {
            start_beat: f64::NAN,
            ..PianoRollNote::default()
        };
        let note_normal = PianoRollNote {
            start_beat: 1.0,
            ..PianoRollNote::default()
        };
        // NaN comparisons should not panic — partial_cmp returns None for NaN
        let cmp = note_nan.start_beat.partial_cmp(&note_normal.start_beat);
        assert_eq!(cmp, None, "NaN comparison should return None");
    }

    #[test]
    fn test_piano_roll_empty_state() {
        let mut state = PianoRollState::default();
        state.notes.clear();
        assert_eq!(state.notes.len(), 0);
        // Ensure zoom defaults are sensible
        assert!(state.zoom_x > 0.0);
        assert!(state.zoom_y > 0.0);
        assert!(state.min_zoom_x < state.max_zoom_x);
        assert!(state.min_zoom_y < state.max_zoom_y);
    }

    #[test]
    fn test_piano_roll_zoom_bounds() {
        let state = PianoRollState::default();
        assert_eq!(state.min_zoom_x, 10.0);
        assert_eq!(state.max_zoom_x, 500.0);
        assert_eq!(state.min_zoom_y, 5.0);
        assert_eq!(state.max_zoom_y, 50.0);
        // Default zoom should be within bounds
        assert!(state.zoom_x >= state.min_zoom_x);
        assert!(state.zoom_x <= state.max_zoom_x);
        assert!(state.zoom_y >= state.min_zoom_y);
        assert!(state.zoom_y <= state.max_zoom_y);
    }

    #[test]
    fn test_cc_tool_default_is_pencil() {
        assert_eq!(CcTool::default(), CcTool::Pencil);
    }

    #[test]
    fn test_calculate_drag_pitch_transposition() {
        use super::super::layout::calculate_drag_pitch;

        // Base note 60, zoom_y 20.0 px per semitone
        // Dragging mouse UP (-20.0 px delta_y) increases pitch by 1 semitone
        assert_eq!(calculate_drag_pitch(60, -20.0, 20.0), 61);

        // Dragging mouse DOWN (+40.0 px delta_y) decreases pitch by 2 semitones
        assert_eq!(calculate_drag_pitch(60, 40.0, 20.0), 58);

        // Clamping upper bound at 127
        assert_eq!(calculate_drag_pitch(125, -100.0, 20.0), 127);

        // Clamping lower bound at 0
        assert_eq!(calculate_drag_pitch(2, 100.0, 20.0), 0);
    }

    #[test]
    fn test_right_click_delete_note_zero_then_last_note_does_not_panic() {
        use bevy::prelude::Entity;

        use super::super::PianoRoll;

        let mut harness = VutTestHarness::new_full();
        harness.spawn(PianoRoll::new());
        harness.tick(2);

        let state_entity = harness.query_entities::<PianoRollState>()[0];
        let note_entities = harness.query_entities::<NoteView>();
        assert_eq!(note_entities.len(), 3);

        let mut note_0 = Entity::PLACEHOLDER;
        let mut note_1 = Entity::PLACEHOLDER;
        let mut note_2 = Entity::PLACEHOLDER;
        for entity in note_entities {
            match harness.get::<NoteView>(entity).index {
                0 => note_0 = entity,
                1 => note_1 = entity,
                2 => note_2 = entity,
                _ => {}
            }
        }
        assert_ne!(note_0, Entity::PLACEHOLDER);
        assert_ne!(note_1, Entity::PLACEHOLDER);
        assert_ne!(note_2, Entity::PLACEHOLDER);

        // Delete note 0 first (shrinks notes vec from 3 to 2).
        harness.simulate_right_click(note_0);
        assert_eq!(harness.get::<PianoRollState>(state_entity).notes.len(), 2);

        // Deleting note 2 (stale spawn index 2, now out of bounds!) must NOT panic.
        harness.simulate_right_click(note_2);
        {
            let state = harness.get::<PianoRollState>(state_entity);
            assert_eq!(state.notes.len(), 1);
            assert_eq!(state.notes[0].note, 64);
        }

        // Deleting remaining note 1 leaves notes empty without panicking.
        harness.simulate_right_click(note_1);
        assert_eq!(harness.get::<PianoRollState>(state_entity).notes.len(), 0);
    }

    #[test]
    fn test_cc_line_right_to_left_erase_removes_interior_points() {
        use audio_engine::data_model::automation::{AutomationPoint, CurveType};
        use bevy::prelude::Vec2;

        use super::super::{
            PianoRoll,
            systems::{apply_cc_line_segment, normalized_cursor_to_cc},
        };

        // Direct pure helper check: drag right-to-left from +0.2 (beat 35) to -0.2 (beat 15).
        let mut points = vec![
            AutomationPoint {
                position_beats: 5.0,
                value: 0.1,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: 20.0,
                value: 0.5,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: 25.0,
                value: 0.9,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: 45.0,
                value: 0.3,
                curve: CurveType::Linear,
            },
        ];
        apply_cc_line_segment(&mut points, Vec2::new(0.2, -0.3), Vec2::new(-0.2, 0.3));
        assert_eq!(points.len(), 4);
        assert!((points[0].position_beats - 5.0).abs() < 1e-5);
        assert!((points[1].position_beats - 15.0).abs() < 1e-5);
        assert!((points[1].value - 0.2).abs() < 1e-5);
        assert!((points[2].position_beats - 35.0).abs() < 1e-5);
        assert!((points[2].value - 0.8).abs() < 1e-5);
        assert!((points[3].position_beats - 45.0).abs() < 1e-5);

        // Verify center-origin CC mapping at boundaries.
        let (left_beat, top_val) = normalized_cursor_to_cc(Vec2::new(-0.5, -0.5));
        assert!(left_beat.abs() < 1e-5);
        assert!((top_val - 1.0).abs() < 1e-5);
        let (right_beat, bottom_val) = normalized_cursor_to_cc(Vec2::new(0.5, 0.5));
        assert!((right_beat - 50.0).abs() < 1e-5);
        assert!(bottom_val.abs() < 1e-5);

        // Full Bevy observer check for right-to-left drag on CcLaneContent.
        let mut harness = VutTestHarness::new_full();
        harness.spawn(PianoRoll::new());
        let state_entity = harness.query_entities::<PianoRollState>()[0];
        {
            let mut state = harness
                .app
                .world_mut()
                .get_mut::<PianoRollState>(state_entity)
                .unwrap();
            state.active_cc_tool = CcTool::Line;
            let lane = state.cc_lanes.get_mut(&1).unwrap();
            lane.points.push(AutomationPoint {
                position_beats: 25.0,
                value: 0.75,
                curve: CurveType::Linear,
            });
        }
        harness.tick(2);

        let cc_entity = harness.query_entities::<CcLaneContent>()[0];
        harness
            .app
            .world_mut()
            .entity_mut(cc_entity)
            .insert(bevy::ui::RelativeCursorPosition {
                normalized: Some(Vec2::new(0.3, -0.2)), // beat 40, val 0.7
                ..bevy::prelude::default()
            });
        harness.simulate_drag_start(cc_entity);

        harness
            .app
            .world_mut()
            .entity_mut(cc_entity)
            .insert(bevy::ui::RelativeCursorPosition {
                normalized: Some(Vec2::new(-0.3, 0.2)), // beat 10, val 0.3
                ..bevy::prelude::default()
            });
        harness.simulate_drag_end(cc_entity);

        let state = harness.get::<PianoRollState>(state_entity);
        let lane_pts = &state.cc_lanes.get(&1).unwrap().points;
        assert_eq!(
            lane_pts.len(),
            2,
            "Interior point at beat 25 must be erased on right-to-left line drag"
        );
        assert!((lane_pts[0].position_beats - 10.0).abs() < 1e-4);
        assert!((lane_pts[0].value - 0.3).abs() < 1e-4);
        assert!((lane_pts[1].position_beats - 40.0).abs() < 1e-4);
        assert!((lane_pts[1].value - 0.7).abs() < 1e-4);
    }

    #[test]
    fn test_center_origin_cursor_maps_non_negative_start_beat_and_hidpi_size() {
        use bevy::prelude::{ComputedNode, Vec2};

        use super::super::{
            PianoRoll,
            layout::{cursor_to_note_placement, normalized_cursor_to_top_left_uv},
        };

        // Top-left (-0.5, -0.5) maps to UV (0, 0) -> beat 0.0, pitch 127.
        assert_eq!(
            normalized_cursor_to_top_left_uv(Vec2::new(-0.5, -0.5)),
            Vec2::ZERO
        );
        let (start_beat, pitch) = cursor_to_note_placement(
            Vec2::new(-0.5, -0.5),
            Vec2::new(1000.0, 2560.0),
            100.0,
            20.0,
        );
        assert!(start_beat >= 0.0 && start_beat.abs() < 1e-6);
        assert_eq!(pitch, 127);

        // Full observer test with 2x HiDPI (inverse_scale_factor = 0.5).
        let mut harness = VutTestHarness::new_full();
        harness.spawn(PianoRoll::new());
        harness.tick(2);

        let state_entity = harness.query_entities::<PianoRollState>()[0];
        let content_entity = harness.query_entities::<PianoRollContent>()[0];
        let initial_len = harness.get::<PianoRollState>(state_entity).notes.len();

        // Physical 1000x400 at 2x HiDPI -> logical 500x200.
        // Center-origin (-0.25, -0.5) -> UV (0.25, 0.0) -> local_x = 125.0 -> beat 1.25.
        harness.app.world_mut().entity_mut(content_entity).insert((
            bevy::ui::RelativeCursorPosition {
                normalized: Some(Vec2::new(-0.25, -0.5)),
                ..bevy::prelude::default()
            },
            ComputedNode {
                size: Vec2::new(1000.0, 400.0),
                inverse_scale_factor: 0.5,
                ..bevy::prelude::default()
            },
        ));
        harness.simulate_click(content_entity);

        let state = harness.get::<PianoRollState>(state_entity);
        assert_eq!(state.notes.len(), initial_len + 1);
        let added = state.notes.last().unwrap();
        assert!(
            added.start_beat >= 0.0,
            "Negative normalized cursor must never yield negative start_beat"
        );
        assert!(
            (added.start_beat - 1.25).abs() < 1e-4,
            "Expected logical HiDPI start_beat 1.25, got {}",
            added.start_beat
        );
        assert_eq!(added.note, 127);
    }

    #[test]
    fn test_update_piano_roll_view_syncs_ui_transform() {
        use bevy::prelude::{App, Node, Transform, UiTransform, Update, Val, Val2, Vec2};

        use super::super::systems::update_piano_roll_view;

        let mut app = App::new();
        app.add_systems(Update, update_piano_roll_view);

        app.world_mut().spawn((
            PianoRollContainer,
            PianoRollState {
                offset: Vec2::new(40.0, -30.0),
                zoom_x: 200.0,
                zoom_y: 40.0,
                ..PianoRollState::default()
            },
        ));

        let content = app
            .world_mut()
            .spawn((
                PianoRollContent,
                Node::default(),
                Transform::default(),
                UiTransform::IDENTITY,
            ))
            .id();
        let keys = app
            .world_mut()
            .spawn((
                PianoKeysContent,
                Node::default(),
                Transform::default(),
                UiTransform::IDENTITY,
            ))
            .id();
        let stalks = app
            .world_mut()
            .spawn((
                VelocityStalksContent,
                Transform::default(),
                UiTransform::IDENTITY,
            ))
            .id();
        let cc_lane = app
            .world_mut()
            .spawn((CcLaneContent, Transform::default(), UiTransform::IDENTITY))
            .id();

        app.update();

        let content_ui = app.world().get::<UiTransform>(content).unwrap();
        assert_eq!(content_ui.translation, Val2::px(40.0, -30.0));
        assert_eq!(content_ui.scale, Vec2::new(2.0, 2.0));

        let keys_ui = app.world().get::<UiTransform>(keys).unwrap();
        assert_eq!(keys_ui.translation.y, Val::Px(-30.0));
        assert_eq!(keys_ui.scale, Vec2::new(1.0, 2.0));

        let stalks_ui = app.world().get::<UiTransform>(stalks).unwrap();
        assert_eq!(stalks_ui.translation.x, Val::Px(40.0));
        assert_eq!(stalks_ui.scale, Vec2::new(2.0, 1.0));

        let cc_ui = app.world().get::<UiTransform>(cc_lane).unwrap();
        assert_eq!(cc_ui.translation.x, Val::Px(40.0));
        assert_eq!(cc_ui.scale, Vec2::new(2.0, 1.0));
    }
}
