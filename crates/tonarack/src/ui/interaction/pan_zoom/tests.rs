use std::time::Duration;

use super::*;
use crate::{
    audio::graph::AudioGraph,
    core::state::TonaRackState,
    ui::{
        context_menu::ContextMenuState,
        interaction::{InteractionState, handle_interactions},
    },
};

fn setup_interaction_app() -> App {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<InteractionState>()
        .init_resource::<TonaRackState>()
        .init_resource::<AudioGraph>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Touches>()
        .init_resource::<ContextMenuState>()
        .init_resource::<bevy::picking::hover::HoverMap>()
        .add_message::<bevy::input::mouse::MouseMotion>()
        .add_message::<bevy::input::mouse::MouseWheel>()
        .add_message::<bevy::input::gestures::PinchGesture>()
        .add_systems(Update, handle_interactions);
    app
}

#[test]
fn test_slow_single_frame_does_not_trigger_long_press_but_sustained_hold_does() {
    let mut app = setup_interaction_app();
    {
        let mut state = app.world_mut().resource_mut::<InteractionState>();
        state.mode = InteractionMode::Panning;
        state.cursor_pos = Vec2::new(300.0, 200.0);
        state.drag_start_screen_pos = Some(Vec2::new(300.0, 200.0));
        state.drag_start_time = 0.0;
    }
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    // Single slow software frame (800ms) must clamp to 50ms and never trigger long-press.
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(800));
    app.update();

    assert!(
        !app.world().resource::<ContextMenuState>().is_open,
        "Single slow 0.8s frame must not falsely open context menu"
    );
    assert_eq!(
        app.world().resource::<InteractionState>().mode,
        InteractionMode::Panning
    );

    // Sustained multi-frame hold (11 more 50ms frames -> 0.60s total) must trigger long-press.
    for _ in 0..11 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(50));
        app.update();
    }
    assert!(
        app.world().resource::<ContextMenuState>().is_open,
        "Sustained hold across multiple frames must trigger long-press context menu"
    );
}

#[test]
fn test_release_on_slow_frame_does_not_trigger_long_press() {
    let mut app = setup_interaction_app();
    {
        let mut state = app.world_mut().resource_mut::<InteractionState>();
        state.mode = InteractionMode::Panning;
        state.cursor_pos = Vec2::new(300.0, 200.0);
        state.drag_start_screen_pos = Some(Vec2::new(300.0, 200.0));
        state.drag_start_time = LONG_PRESS_DURATION_SECS - 0.01;
    }
    {
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.press(MouseButton::Left);
        mouse.release(MouseButton::Left);
    }
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(800));
    app.update();

    assert!(
        !app.world().resource::<ContextMenuState>().is_open,
        "Releasing pointer must not trigger long-press even on a slow frame"
    );
    assert_eq!(
        app.world().resource::<InteractionState>().mode,
        InteractionMode::Idle
    );
}

#[test]
fn test_pan_start_allows_left_edge_and_modal_blocks_idle_clicks() {
    let mut app = setup_interaction_app();
    app.world_mut()
        .resource_mut::<InteractionState>()
        .cursor_pos = Vec2::new(60.0, 120.0);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);

    app.update();
    assert_eq!(
        app.world().resource::<InteractionState>().mode,
        InteractionMode::Panning,
        "Empty canvas at x=60 (inside legacy 250px dead-zone) must start panning"
    );

    // Open a modal overlay: subsequent idle clicks & right-clicks must not bleed through.
    app.world_mut().resource_mut::<InteractionState>().mode = InteractionMode::Idle;
    app.world_mut()
        .spawn(crate::ui::library_browser::LibraryBrowserModal);
    {
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.release(MouseButton::Left);
        mouse.clear();
        mouse.press(MouseButton::Left);
        mouse.press(MouseButton::Right);
    }

    app.update();
    assert_eq!(
        app.world().resource::<InteractionState>().mode,
        InteractionMode::Idle,
        "Open modal must block idle left-click panning"
    );
    assert!(
        !app.world().resource::<ContextMenuState>().is_open,
        "Open modal must block idle right-click context menu"
    );
}

#[test]
fn test_exponential_zoom_lerp_and_tap_threshold_ordering() {
    assert_eq!(compute_zoom_lerp_factor(0.0), 0.0);
    let t16 = compute_zoom_lerp_factor(0.016);
    let t32 = compute_zoom_lerp_factor(0.032);
    let two_step_remaining = (1.0 - t16) * (1.0 - t16);
    let one_step_remaining = 1.0 - t32;
    assert!(
        (two_step_remaining - one_step_remaining).abs() < 1e-5,
        "Exponential lerp must be framerate-independent: {two_step_remaining} vs {one_step_remaining}"
    );

    let clamped = compute_zoom_lerp_factor(1.0);
    assert_eq!(clamped, compute_zoom_lerp_factor(ZOOM_MAX_DT_SECS));
    assert!(
        clamped < 1.0,
        "Clamped exponential lerp must stay below 1.0"
    );

    const {
        assert!(
            super::super::node_drag::TAP_MAX_DURATION_SECS < LONG_PRESS_DURATION_SECS,
            "Node tap duration must be strictly shorter than long-press duration"
        );
        assert!(
            super::super::systems::BACKGROUND_TAP_MAX_DURATION_SECS < LONG_PRESS_DURATION_SECS,
            "Background tap duration must be strictly shorter than long-press duration"
        );
    }
}

#[test]
fn test_two_finger_pinch_ratio_zoom_centroid_pan_and_node_drag_cancel() {
    use bevy::input::touch::{TouchInput, TouchPhase, touch_screen_input_system};

    let mut app = setup_interaction_app();
    app.add_message::<TouchInput>()
        .add_systems(PreUpdate, touch_screen_input_system);
    let world_ent = app
        .world_mut()
        .spawn((
            crate::ui::editor::GraphEditorWorld,
            Node {
                left: Val::Px(100.0),
                top: Val::Px(50.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();
    let dummy_node = app.world_mut().spawn_empty().id();

    {
        let mut state = app.world_mut().resource_mut::<InteractionState>();
        state.mode = InteractionMode::DraggingNode(dummy_node);
        state.dragging_node = Some(dummy_node);
        state.press_hold_frames = 3;
        state.zoom_level = 1.0;
        state.target_zoom_level = 1.0;
    }

    // Frame 1: two fingers land at (200, 300) and (400, 300) -> midpoint (300, 300), dist = 200.
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(200.0, 300.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 1,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(400.0, 300.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 2,
    });
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    {
        let state = app.world().resource::<InteractionState>();
        assert_eq!(state.mode, InteractionMode::Panning);
        assert_eq!(state.dragging_node, None);
        assert_eq!(state.press_hold_frames, 0);
        assert_eq!(state.zoom_focal_pos, Some(Vec2::new(300.0, 300.0)));
    }

    // Frame 2: fingers spread to dist = 240 (1.2x pinch) and shift centroid +20px X, +10px Y -> (320, 310).
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(200.0, 310.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 1,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(440.0, 310.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 2,
    });
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    let state = app.world().resource::<InteractionState>();
    assert!((state.target_zoom_level - 1.2).abs() < 1e-4);
    assert_eq!(state.zoom_focal_pos, Some(Vec2::new(320.0, 310.0)));
    let world_node = app.world().get::<Node>(world_ent).unwrap();
    assert_ne!(world_node.left, Val::Px(100.0));
    assert_ne!(world_node.top, Val::Px(50.0));
}

#[test]
fn test_keyboard_resizing_blocks_canvas_pan_and_zoom() {
    let mut app = setup_interaction_app();
    app.insert_resource(crate::ui::widgets::keyboard::KeyboardSizingState {
        is_resizing: true,
        ..default()
    });
    app.world_mut()
        .resource_mut::<InteractionState>()
        .cursor_pos = Vec2::new(300.0, 500.0);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.world_mut()
        .write_message(bevy::input::mouse::MouseWheel {
            unit: bevy::input::mouse::MouseScrollUnit::Line,
            x: 0.0,
            y: 2.0,
            window: Entity::PLACEHOLDER,
            phase: bevy::input::touch::TouchPhase::Moved,
        });
    app.update();

    let st = app.world().resource::<InteractionState>();
    assert_eq!(
        st.mode,
        InteractionMode::Idle,
        "Active keyboard top-edge resize must block background canvas panning"
    );
    assert!(
        (st.target_zoom_level - 1.0).abs() < f32::EPSILON,
        "Active keyboard top-edge resize must swallow background wheel zoom"
    );
}

#[test]
fn test_horizontal_wheel_and_shift_wheel_pan_smoothly_without_zooming() {
    let mut app = setup_interaction_app();
    let world_ent = app
        .world_mut()
        .spawn((
            crate::ui::editor::GraphEditorWorld,
            Node {
                left: Val::Px(100.0),
                top: Val::Px(50.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();

    app.world_mut()
        .write_message(bevy::input::mouse::MouseWheel {
            unit: bevy::input::mouse::MouseScrollUnit::Pixel,
            x: -40.0,
            y: 20.0,
            window: Entity::PLACEHOLDER,
            phase: bevy::input::touch::TouchPhase::Moved,
        });
    app.update();

    let st = app.world().resource::<InteractionState>();
    assert!(
        (st.target_zoom_level - 1.0).abs() < f32::EPSILON,
        "2-finger trackpad scroll with horizontal delta must pan instead of zooming"
    );
    let wn = app.world().get::<Node>(world_ent).unwrap();
    assert_eq!(wn.left, Val::Px(60.0));
    assert_eq!(wn.top, Val::Px(70.0));
}

#[test]
fn test_active_pan_does_not_abort_when_crossing_hovered_node() {
    let mut app = setup_interaction_app();
    let world_ent = app
        .world_mut()
        .spawn((
            crate::ui::editor::GraphEditorWorld,
            Node {
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();
    app.world_mut().spawn((
        crate::ui::widgets::node::NodeViewport,
        Node::default(),
        Interaction::Hovered,
        InheritedVisibility::VISIBLE,
        crate::audio::graph::NodeId::new(),
    ));
    {
        let mut st = app.world_mut().resource_mut::<InteractionState>();
        st.mode = InteractionMode::Panning;
        st.cursor_pos = Vec2::new(400.0, 400.0);
        st.drag_start_screen_pos = Some(Vec2::new(400.0, 400.0));
    }
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.world_mut()
        .write_message(bevy::input::mouse::MouseMotion {
            delta: Vec2::new(30.0, -20.0),
        });
    app.update();

    assert_eq!(
        app.world().resource::<InteractionState>().mode,
        InteractionMode::Panning,
        "Active canvas pan must continue smoothly when pointer slides over a module card"
    );
    let wn = app.world().get::<Node>(world_ent).unwrap();
    assert_eq!(wn.left, Val::Px(30.0));
    assert_eq!(wn.top, Val::Px(-20.0));
}
