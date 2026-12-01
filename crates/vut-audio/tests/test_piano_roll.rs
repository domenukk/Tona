use bevy::prelude::*;
use bevy_picking::pointer::{self, PointerId};
use vut_audio::widgets::piano_roll::{NoteView, PianoRoll, PianoRollState};

#[test]
fn test_piano_roll_creation() {
    let mut harness = vut_audio::new_audio_test_harness();

    let piano_roll = PianoRoll::new();

    harness.spawn(piano_roll);

    // Find the entity with PianoRollState
    let state_entities = harness.query_entities::<PianoRollState>();
    assert_eq!(state_entities.len(), 1);

    let state_entity = state_entities[0];
    let state = harness.get::<PianoRollState>(state_entity);

    assert_eq!(state.notes.len(), 3); // Default notes count
    assert!((state.zoom_x - 100.0).abs() < f32::EPSILON);
    assert!((state.zoom_y - 20.0).abs() < f32::EPSILON);
}

#[test]
fn test_piano_roll_interaction() {
    let mut harness = vut_audio::new_audio_test_harness();

    let piano_roll = PianoRoll::new();

    harness.spawn(piano_roll);

    harness.tick(2);

    let note_entities = harness.query_entities::<NoteView>();
    let mut target_entity = Entity::PLACEHOLDER;
    for entity in note_entities {
        let view = harness.get::<NoteView>(entity);
        if view.index == 0 {
            target_entity = entity;
            break;
        }
    }
    assert_ne!(target_entity, Entity::PLACEHOLDER);

    let state_entities = harness.query_entities::<PianoRollState>();
    let state_entity = state_entities[0];
    let initial_start_beat = harness.get::<PianoRollState>(state_entity).notes[0].start_beat;

    harness.simulate_drag(target_entity, Vec2::new(100.0, 0.0));

    let updated_state = harness.get::<PianoRollState>(state_entity);
    let updated_start_beat = updated_state.notes[0].start_beat;

    assert_eq!(updated_start_beat, initial_start_beat + 1.0);
}

#[test]
fn test_cc_lane_drawing() {
    let mut harness = vut_audio::new_audio_test_harness();

    let piano_roll = PianoRoll::new();

    harness.spawn(piano_roll);

    // Get state entity
    let state_entities = harness.query_entities::<PianoRollState>();
    let state_entity = state_entities[0];

    // Mutate state to trigger Change detection
    harness
        .app
        .world_mut()
        .get_mut::<PianoRollState>(state_entity)
        .unwrap()
        .zoom_x += 1.0;

    // Tick to let render_cc_lanes run and spawn lane entities
    harness.tick(2);

    // Find the entity with CcLaneContent
    let content_entities =
        harness.query_entities::<vut_audio::widgets::piano_roll::CcLaneContent>();
    assert_eq!(content_entities.len(), 1);
    let target_entity = content_entities[0];

    // Mock Bevy 0.20 center-origin RelativeCursorPosition (0.0, 0.0) == center -> value 0.5
    harness
        .app
        .world_mut()
        .entity_mut(target_entity)
        .insert(bevy::ui::RelativeCursorPosition {
            normalized: Some(Vec2::new(0.0, 0.0)),
            ..default()
        });

    // Get state entity
    let state_entities = harness.query_entities::<PianoRollState>();
    let state_entity = state_entities[0];

    // Verify initial state (empty points for CC1)
    let state = harness.get::<PianoRollState>(state_entity);
    assert_eq!(state.cc_lanes.get(&1).unwrap().points.len(), 0);

    // Simulate drag to trigger observer
    harness.simulate_drag(target_entity, Vec2::ZERO);

    // Verify that a point was added
    let updated_state = harness.get::<PianoRollState>(state_entity);
    let points = &updated_state.cc_lanes.get(&1).unwrap().points;
    assert_eq!(points.len(), 1);

    // With normalized pos (0.5, 0.5), value should be 0.5 (1.0 - 0.5)
    assert!((points[0].value - 0.5).abs() < f32::EPSILON);
}

#[test]
fn test_cc_lane_tool_switching() {
    let mut harness = vut_audio::new_audio_test_harness();
    let piano_roll = PianoRoll::new();
    harness.spawn(piano_roll);

    let state_entities = harness.query_entities::<PianoRollState>();
    let state_entity = state_entities[0];

    // Default should be Pencil
    let state = harness.get::<PianoRollState>(state_entity);
    assert_eq!(
        state.active_cc_tool,
        vut_audio::widgets::piano_roll::CcTool::Pencil
    );

    // Find the Line button
    let mut line_btn_entity = Entity::PLACEHOLDER;
    let text_entities = harness.query_entities::<Text>();
    for entity in text_entities {
        let text = harness.get::<Text>(entity);
        if text.0 == "Line"
            && let Some(parent) = harness.app.world().get::<ChildOf>(entity)
        {
            line_btn_entity = parent.0;
            break;
        }
    }
    assert_ne!(line_btn_entity, Entity::PLACEHOLDER);

    // Simulate click on Line button
    harness.simulate_click(line_btn_entity);

    // Tick to let observers run
    harness.tick(1);

    // Verify tool changed to Line
    let state = harness.get::<PianoRollState>(state_entity);
    assert_eq!(
        state.active_cc_tool,
        vut_audio::widgets::piano_roll::CcTool::Line
    );
}

#[test]
fn test_cc_lane_line_drawing() {
    let mut harness = vut_audio::new_audio_test_harness();
    let piano_roll = PianoRoll::new();
    harness.spawn(piano_roll);

    let state_entities = harness.query_entities::<PianoRollState>();
    let state_entity = state_entities[0];

    // Switch to Line tool
    harness
        .app
        .world_mut()
        .get_mut::<PianoRollState>(state_entity)
        .unwrap()
        .active_cc_tool = vut_audio::widgets::piano_roll::CcTool::Line;

    // Tick to let render_cc_lanes run and spawn lane entities
    harness.tick(2);

    // Find the entity with CcLaneContent
    let content_entities =
        harness.query_entities::<vut_audio::widgets::piano_roll::CcLaneContent>();
    assert_eq!(content_entities.len(), 1);
    let target_entity = content_entities[0];

    // Mock Bevy 0.20 center-origin RelativeCursorPosition for start (u=0.2, y=0.8 -> value=0.2)
    harness
        .app
        .world_mut()
        .entity_mut(target_entity)
        .insert(bevy::ui::RelativeCursorPosition {
            normalized: Some(Vec2::new(-0.3, 0.3)), // bottom-ish
            ..default()
        });

    // Trigger DragStart
    harness
        .app
        .world_mut()
        .entity_mut(target_entity)
        .trigger(|e| bevy::prelude::PointerDragStart {
            entity: e,
            pointer: bevy::picking::events::Pointer::new(
                PointerId::Mouse,
                pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: PointerButton::Primary,
            hit: bevy_picking::backend::HitData {
                camera: Entity::PLACEHOLDER,
                depth: 0.0,
                position: None,
                normal: None,
                extra: None,
            },
        });
    harness.app.world_mut().flush();

    // Mock Bevy 0.20 center-origin RelativeCursorPosition for end (u=0.8, y=0.2 -> value=0.8)
    harness
        .app
        .world_mut()
        .entity_mut(target_entity)
        .insert(bevy::ui::RelativeCursorPosition {
            normalized: Some(Vec2::new(0.3, -0.3)), // top-ish
            ..default()
        });

    // Trigger DragEnd
    harness
        .app
        .world_mut()
        .entity_mut(target_entity)
        .trigger(|e| bevy::prelude::PointerDragEnd {
            entity: e,
            pointer: bevy::picking::events::Pointer::new(
                PointerId::Mouse,
                pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: PointerButton::Primary,
            distance: Vec2::ZERO,
        });
    harness.app.world_mut().flush();

    // Verify that points were added
    let updated_state = harness.get::<PianoRollState>(state_entity);
    let points = &updated_state.cc_lanes.get(&1).unwrap().points;
    assert_eq!(points.len(), 2);

    // Check point values: start 0.2, end 0.8.
    assert!((points[0].value - 0.2).abs() < f32::EPSILON);
    assert!((points[1].value - 0.8).abs() < f32::EPSILON);
}

#[test]
fn test_mpe_visibility_toggle() {
    let mut harness = vut_audio::new_audio_test_harness();
    let piano_roll = PianoRoll::new();
    harness.spawn(piano_roll);

    let state_entities = harness.query_entities::<PianoRollState>();
    let state_entity = state_entities[0];

    // Tick to ensure spawning
    harness.tick(2);

    // Get an MPE lane node
    let mpe_lane_entities =
        harness.query_entities::<vut_audio::widgets::piano_roll::MpeLaneMarker>();
    assert_eq!(mpe_lane_entities.len(), 3);

    // Initially mpe_enabled is false, so display should be None
    let lane_node = harness.get::<bevy::ui::Node>(mpe_lane_entities[0]);
    assert_eq!(lane_node.display, bevy::ui::Display::None);

    // Enable MPE
    harness
        .app
        .world_mut()
        .entity_mut(state_entity)
        .get_mut::<PianoRollState>()
        .unwrap()
        .mpe_enabled = true;

    harness.tick(2);

    // Now display should be Flex
    let lane_node = harness.get::<bevy::ui::Node>(mpe_lane_entities[0]);
    assert_eq!(lane_node.display, bevy::ui::Display::Flex);
}

#[test]
fn test_mpe_lane_interactions() {
    let mut harness = vut_audio::new_audio_test_harness();
    let piano_roll = PianoRoll::new();
    harness.spawn(piano_roll);

    let state_entities = harness.query_entities::<PianoRollState>();
    let state_entity = state_entities[0];

    // Tick to ensure spawning
    harness.tick(2);

    // Test Pressure
    let pressure_entities =
        harness.query_entities::<vut_audio::widgets::piano_roll::MpePressureStalkView>();
    let mut target_pressure = Entity::PLACEHOLDER;
    for e in pressure_entities {
        if harness
            .get::<vut_audio::widgets::piano_roll::MpePressureStalkView>(e)
            .index
            == 0
        {
            target_pressure = e;
            break;
        }
    }
    assert_ne!(target_pressure, Entity::PLACEHOLDER);

    let initial_pressure = harness.get::<PianoRollState>(state_entity).notes[0].pressure;
    harness.simulate_drag(target_pressure, Vec2::new(0.0, 10.0)); // delta.y = 10.0 => -0.1
    let updated_pressure = harness.get::<PianoRollState>(state_entity).notes[0].pressure;
    assert!((updated_pressure - (initial_pressure - 0.1)).abs() < f32::EPSILON);

    // Test Slide
    let slide_entities =
        harness.query_entities::<vut_audio::widgets::piano_roll::MpeSlideStalkView>();
    let mut target_slide = Entity::PLACEHOLDER;
    for e in slide_entities {
        if harness
            .get::<vut_audio::widgets::piano_roll::MpeSlideStalkView>(e)
            .index
            == 0
        {
            target_slide = e;
            break;
        }
    }
    assert_ne!(target_slide, Entity::PLACEHOLDER);

    let initial_slide = harness.get::<PianoRollState>(state_entity).notes[0].slide;
    harness.simulate_drag(target_slide, Vec2::new(0.0, 20.0)); // delta.y = 20.0 => -0.2
    let updated_slide = harness.get::<PianoRollState>(state_entity).notes[0].slide;
    assert!((updated_slide - (initial_slide - 0.2)).abs() < f32::EPSILON);

    // Test Pitch Bend
    let pb_entities =
        harness.query_entities::<vut_audio::widgets::piano_roll::MpePitchBendStalkView>();
    let mut target_pb = Entity::PLACEHOLDER;
    for e in pb_entities {
        if harness
            .get::<vut_audio::widgets::piano_roll::MpePitchBendStalkView>(e)
            .index
            == 0
        {
            target_pb = e;
            break;
        }
    }
    assert_ne!(target_pb, Entity::PLACEHOLDER);

    let initial_pb = harness.get::<PianoRollState>(state_entity).notes[0].pitch_bend;
    harness.simulate_drag(target_pb, Vec2::new(0.0, 10.0)); // delta.y = 10.0 => -0.5
    let updated_pb = harness.get::<PianoRollState>(state_entity).notes[0].pitch_bend;
    assert!((updated_pb - (initial_pb - 0.5)).abs() < f32::EPSILON);
}
