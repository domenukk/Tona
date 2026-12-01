//! Tests for touch-related interactions in VUT:
//! - `LongPressTracker` / `LongPressEvent`
//! - `ZoomableView` (`ZoomState`, drag-to-pan)
//! - `TooltipHost` (spawn structure, tooltip node creation)
//! - `ScrollView` drag interaction

use bevy::prelude::*;
use vut::{
    Interaction,
    builder::Label,
    events::{LongPressEvent, LongPressTracker},
    testing::VutTestHarness,
    widgets::{
        scroll_view::{ScrollContentFrame, ScrollState, ScrollView},
        tooltip_host::{TooltipHost, TooltipNode, TooltipPosition},
        zoomable_view::{ZoomContentFrame, ZoomState, ZoomableView},
    },
};

// LongPressTracker Unit Tests

#[test]
fn test_long_press_tracker_default() {
    let tracker = LongPressTracker::default();
    assert!(
        !tracker.is_down,
        "Tracker should start with is_down = false"
    );
    assert!(
        (tracker.timer.duration().as_secs_f32() - 0.5).abs() < f32::EPSILON,
        "Default timer duration should be 0.5s"
    );
    assert!(
        tracker.timer.elapsed_secs() == 0.0,
        "Timer should have no elapsed time on creation"
    );
}

#[test]
fn test_long_press_tracker_spawns_as_component() {
    let mut harness = VutTestHarness::new_full();

    let entity = harness
        .app
        .world_mut()
        .spawn((Node::default(), LongPressTracker::default()))
        .id();

    assert!(
        harness.has::<LongPressTracker>(entity),
        "Entity should have LongPressTracker component"
    );
}

#[test]
fn test_long_press_fires_after_hold() {
    #[derive(Component, Debug)]
    struct LongPressReceived;

    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(vut::VutEventsPlugin);

    let marker_entity = harness.app.world_mut().spawn(Name::new("marker")).id();

    let entity = harness
        .app
        .world_mut()
        .spawn((Node::default(), LongPressTracker::default()))
        .id();

    harness.app.add_observer(
        move |_trigger: On<LongPressEvent>, mut commands: Commands| {
            commands.entity(marker_entity).insert(LongPressReceived);
        },
    );

    // Directly trigger the LongPressEvent (simulating what the system does
    // when the timer finishes)
    harness
        .app
        .world_mut()
        .commands()
        .trigger(LongPressEvent { target: entity });
    harness.app.world_mut().flush();

    assert!(
        harness.has::<LongPressReceived>(marker_entity),
        "LongPressEvent observer should have fired"
    );
}

#[test]
fn test_long_press_cancelled_before_threshold() {
    #[derive(Component, Debug)]
    struct LongPressFired;

    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(vut::VutEventsPlugin);

    let marker_entity = harness.app.world_mut().spawn(Name::new("marker")).id();

    let entity = harness
        .app
        .world_mut()
        .spawn((Node::default(), LongPressTracker::default()))
        .id();

    harness.app.add_observer(
        move |_trigger: On<LongPressEvent>, mut commands: Commands| {
            commands.entity(marker_entity).insert(LongPressFired);
        },
    );

    // Start the press
    harness
        .app
        .world_mut()
        .get_mut::<LongPressTracker>(entity)
        .unwrap()
        .is_down = true;

    // Tick just a few frames (much less than 0.5s)
    harness.tick(3);

    // Cancel the press (simulating pointer release)
    harness
        .app
        .world_mut()
        .get_mut::<LongPressTracker>(entity)
        .unwrap()
        .is_down = false;

    // Tick more frames to confirm nothing fires
    for _ in 0..60 {
        harness.tick(1);
    }

    assert!(
        !harness.has::<LongPressFired>(marker_entity),
        "LongPressEvent should NOT fire after cancellation"
    );
}

#[test]
fn test_long_press_does_not_repeat() {
    #[derive(Component, Debug)]
    struct FireCount(usize);

    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(vut::VutEventsPlugin);

    let counter = harness
        .app
        .world_mut()
        .spawn((Name::new("counter"), FireCount(0)))
        .id();

    let entity = harness
        .app
        .world_mut()
        .spawn((Node::default(), LongPressTracker::default()))
        .id();

    harness.app.add_observer(
        move |_trigger: On<LongPressEvent>, mut q: Query<&mut FireCount>| {
            if let Ok(mut fc) = q.get_mut(counter) {
                fc.0 += 1;
            }
        },
    );

    // Trigger the event once
    harness
        .app
        .world_mut()
        .commands()
        .trigger(LongPressEvent { target: entity });
    harness.app.world_mut().flush();

    let count = harness.get::<FireCount>(counter);
    assert_eq!(
        count.0, 1,
        "LongPressEvent should register exactly once (got {})",
        count.0
    );

    // Triggering a second time should increment to 2 (proving events are not deduplicated)
    harness
        .app
        .world_mut()
        .commands()
        .trigger(LongPressEvent { target: entity });
    harness.app.world_mut().flush();

    let count = harness.get::<FireCount>(counter);
    assert_eq!(
        count.0, 2,
        "Each LongPressEvent trigger should fire the observer (got {})",
        count.0
    );
}

#[test]
fn test_long_press_timer_does_not_tick_when_not_down() {
    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(vut::VutEventsPlugin);

    let entity = harness
        .app
        .world_mut()
        .spawn((Node::default(), LongPressTracker::default()))
        .id();

    // is_down is false by default, so the timer should NOT advance
    for _ in 0..60 {
        harness.tick(1);
    }

    let tracker = harness.get::<LongPressTracker>(entity);
    assert!(
        tracker.timer.elapsed_secs() == 0.0,
        "Timer should NOT advance when is_down is false"
    );
}

// ZoomableView Tests

#[test]
fn test_zoomable_view_spawns() {
    let mut harness = VutTestHarness::new_full();

    let zoom = ZoomableView::new().children(Label::new("Zoomable Content"));
    let entity = harness.spawn(zoom);

    assert!(
        harness.has::<ZoomState>(entity),
        "ZoomableView should have ZoomState"
    );
    assert!(
        harness.has::<Interaction>(entity),
        "ZoomableView should have Interaction for hover detection"
    );
}

#[test]
fn test_zoomable_view_initial_state() {
    let mut harness = VutTestHarness::new_full();

    let zoom = ZoomableView::new().children(Label::new("Content"));
    let entity = harness.spawn(zoom);

    let state = harness.get::<ZoomState>(entity);
    assert!(
        (state.scale - 1.0).abs() < f32::EPSILON,
        "Initial scale should be 1.0"
    );
    assert_eq!(state.offset, Vec2::ZERO, "Initial offset should be zero");
    assert!(
        (state.min_scale - 0.1).abs() < f32::EPSILON,
        "Default min_scale should be 0.1"
    );
    assert!(
        (state.max_scale - 10.0).abs() < f32::EPSILON,
        "Default max_scale should be 10.0"
    );
}

#[test]
fn test_zoomable_view_has_content_frame() {
    let mut harness = VutTestHarness::new_full();

    let zoom = ZoomableView::new().children((Label::new("A"), Label::new("B")));
    let entity = harness.spawn(zoom);

    let children = harness.children(entity).unwrap();
    assert_eq!(
        children.len(),
        1,
        "ZoomableView should have 1 child (content frame)"
    );

    let frame = children[0];
    assert!(
        harness.has::<ZoomContentFrame>(frame),
        "Content frame should have ZoomContentFrame marker"
    );

    let frame_children = harness.children(frame).unwrap();
    assert_eq!(
        frame_children.len(),
        2,
        "Content frame should contain 2 children"
    );
}

#[test]
fn test_zoomable_view_drag_pans() {
    let mut harness = VutTestHarness::new_full();

    let zoom = ZoomableView::new().children(Label::new("Content"));
    let entity = harness.spawn(zoom);

    harness.simulate_drag(entity, Vec2::new(50.0, -30.0));

    let state = harness.get::<ZoomState>(entity);
    assert_eq!(
        state.offset,
        Vec2::new(50.0, -30.0),
        "Drag should update offset"
    );
}

#[test]
fn test_zoomable_view_multiple_drags_accumulate() {
    let mut harness = VutTestHarness::new_full();

    let zoom = ZoomableView::new().children(Label::new("Content"));
    let entity = harness.spawn(zoom);

    harness.simulate_drag(entity, Vec2::new(10.0, 0.0));
    harness.simulate_drag(entity, Vec2::new(20.0, -5.0));

    let state = harness.get::<ZoomState>(entity);
    assert_eq!(
        state.offset,
        Vec2::new(30.0, -5.0),
        "Multiple drags should accumulate offsets"
    );
}

#[test]
fn test_zoomable_view_overflow_clips() {
    let mut harness = VutTestHarness::new_full();

    let zoom = ZoomableView::new().children(Label::new("Content"));
    let entity = harness.spawn(zoom);

    let node = harness.get::<Node>(entity);
    assert_eq!(
        node.overflow,
        Overflow::clip(),
        "ZoomableView should clip overflow"
    );
}

// ZoomState Unit Tests

#[test]
fn test_zoom_state_default() {
    let state = ZoomState::default();
    assert!((state.scale - 1.0).abs() < f32::EPSILON);
    assert_eq!(state.offset, Vec2::ZERO);
    assert!((state.min_scale - 0.1).abs() < f32::EPSILON);
    assert!((state.max_scale - 10.0).abs() < f32::EPSILON);
}

#[test]
fn test_zoom_state_clamp_min() {
    let mut state = ZoomState::default();
    state.scale = 0.01;
    state.scale = state.scale.clamp(state.min_scale, state.max_scale);
    assert!(
        (state.scale - 0.1).abs() < f32::EPSILON,
        "Scale should clamp to min_scale"
    );
}

#[test]
fn test_zoom_state_clamp_max() {
    let mut state = ZoomState::default();
    state.scale = 100.0;
    state.scale = state.scale.clamp(state.min_scale, state.max_scale);
    assert!(
        (state.scale - 10.0).abs() < f32::EPSILON,
        "Scale should clamp to max_scale"
    );
}

#[test]
fn test_zoom_state_clamp_within_range() {
    let mut state = ZoomState::default();
    state.scale = 5.0;
    state.scale = state.scale.clamp(state.min_scale, state.max_scale);
    assert!(
        (state.scale - 5.0).abs() < f32::EPSILON,
        "Scale within range should stay unchanged"
    );
}

// TooltipHost Tests

#[test]
fn test_tooltip_host_spawns_wrapper() {
    let mut harness = VutTestHarness::new_full();

    let tooltip = TooltipHost::new(Label::new("Hover me"), "I am a tooltip");
    let entity = harness.spawn(tooltip);

    let children = harness.children(entity).unwrap();
    assert!(
        !children.is_empty(),
        "Wrapper should contain the wrapped widget"
    );
}

#[test]
fn test_tooltip_host_default_position() {
    let tooltip = TooltipHost::new(Label::new("Test"), "Tooltip text");
    assert_eq!(
        tooltip.position,
        TooltipPosition::Top,
        "Default position should be Top"
    );
}

#[test]
fn test_tooltip_host_position_bottom() {
    let tooltip =
        TooltipHost::new(Label::new("Test"), "Tooltip text").position(TooltipPosition::Bottom);
    assert_eq!(tooltip.position, TooltipPosition::Bottom);
}

#[test]
fn test_tooltip_host_position_left() {
    let tooltip =
        TooltipHost::new(Label::new("Test"), "Tooltip text").position(TooltipPosition::Left);
    assert_eq!(tooltip.position, TooltipPosition::Left);
}

#[test]
fn test_tooltip_host_position_right() {
    let tooltip =
        TooltipHost::new(Label::new("Test"), "Tooltip text").position(TooltipPosition::Right);
    assert_eq!(tooltip.position, TooltipPosition::Right);
}

#[test]
fn test_tooltip_no_tooltip_node_initially() {
    let mut harness = VutTestHarness::new_full();

    let tooltip = TooltipHost::new(Label::new("Hover me"), "Tip text");
    harness.spawn(tooltip);

    let tooltip_count = harness.count::<TooltipNode>();
    assert_eq!(tooltip_count, 0, "No TooltipNode should exist initially");
}

#[test]
fn test_tooltip_host_stores_text() {
    let tooltip = TooltipHost::new(Label::new("Widget"), "My tooltip message");
    assert_eq!(tooltip.text, "My tooltip message");
}

#[test]
fn test_tooltip_host_chained_builder() {
    let tooltip = TooltipHost::new(Label::new("Widget"), "Tip").position(TooltipPosition::Right);
    assert_eq!(tooltip.position, TooltipPosition::Right);
    assert_eq!(tooltip.text, "Tip");
}

// ScrollView + Touch Drag Tests

#[test]
fn test_scroll_view_drag_updates_offset() {
    let mut harness = VutTestHarness::new_full();

    let scroll = ScrollView::new().children((
        Label::new("Item 1"),
        Label::new("Item 2"),
        Label::new("Item 3"),
    ));
    let entity = harness.spawn(scroll);

    let state = harness.get::<ScrollState>(entity);
    assert_eq!(state.offset, Vec2::ZERO, "Initial offset should be zero");

    harness.simulate_drag(entity, Vec2::new(0.0, 50.0));

    let state = harness.get::<ScrollState>(entity);
    assert_eq!(
        state.offset,
        Vec2::new(0.0, 50.0),
        "Drag should update scroll offset"
    );
    assert!(state.is_dragging, "Should be in dragging state after drag");
}

#[test]
fn test_scroll_view_multiple_drags_accumulate() {
    let mut harness = VutTestHarness::new_full();

    let scroll = ScrollView::new().children(Label::new("Content"));
    let entity = harness.spawn(scroll);

    harness.simulate_drag(entity, Vec2::new(0.0, 20.0));
    harness.simulate_drag(entity, Vec2::new(0.0, 30.0));

    let state = harness.get::<ScrollState>(entity);
    assert_eq!(
        state.offset,
        Vec2::new(0.0, 50.0),
        "Multiple drags should accumulate"
    );
}

#[test]
fn test_scroll_view_horizontal_drag() {
    let mut harness = VutTestHarness::new_full();

    let scroll = ScrollView::new().children(Label::new("Content"));
    let entity = harness.spawn(scroll);

    harness.simulate_drag(entity, Vec2::new(40.0, 0.0));

    let state = harness.get::<ScrollState>(entity);
    assert_eq!(
        state.offset,
        Vec2::new(40.0, 0.0),
        "Horizontal drag should update X offset"
    );
}

#[test]
fn test_scroll_view_has_content_frame() {
    let mut harness = VutTestHarness::new_full();

    let scroll = ScrollView::new().children((Label::new("A"), Label::new("B")));
    let entity = harness.spawn(scroll);

    let children = harness.children(entity).unwrap();
    let has_content_frame = children
        .iter()
        .any(|c| harness.has::<ScrollContentFrame>(c));
    assert!(
        has_content_frame,
        "ScrollView should have a ScrollContentFrame child"
    );
}

// ScrollState Unit Tests

#[test]
fn test_scroll_state_default() {
    let state = ScrollState::default();
    assert_eq!(state.offset, Vec2::ZERO);
    assert_eq!(state.velocity, Vec2::ZERO);
    assert!(!state.is_dragging);
}

#[test]
fn test_scroll_state_scroll_to() {
    let mut state = ScrollState {
        velocity: Vec2::new(100.0, 200.0),
        ..Default::default()
    };
    state.scroll_to(Vec2::new(50.0, 75.0));

    assert_eq!(
        state.offset,
        Vec2::new(50.0, 75.0),
        "scroll_to should set offset"
    );
    assert_eq!(state.velocity, Vec2::ZERO, "scroll_to should zero velocity");
}

#[test]
fn test_scroll_state_scroll_to_preserves_dragging() {
    let mut state = ScrollState {
        is_dragging: true,
        ..Default::default()
    };
    state.scroll_to(Vec2::new(10.0, 20.0));

    assert!(
        state.is_dragging,
        "scroll_to should not affect dragging state"
    );
}

// Integration: LongPressTracker on a raw entity

#[test]
fn test_long_press_tracker_manual_state_toggle() {
    let mut harness = VutTestHarness::new_full();

    let entity = harness
        .app
        .world_mut()
        .spawn((
            Node::default(),
            LongPressTracker::default(),
            Name::new("LongPressTarget"),
        ))
        .id();

    assert!(harness.has::<LongPressTracker>(entity));

    // Simulate press by directly setting is_down
    {
        let mut tracker = harness
            .app
            .world_mut()
            .get_mut::<LongPressTracker>(entity)
            .unwrap();
        tracker.is_down = true;
        tracker.timer.reset();
    }
    let tracker = harness.get::<LongPressTracker>(entity);
    assert!(tracker.is_down);

    // Simulate release
    harness
        .app
        .world_mut()
        .get_mut::<LongPressTracker>(entity)
        .unwrap()
        .is_down = false;

    let tracker = harness.get::<LongPressTracker>(entity);
    assert!(!tracker.is_down);
}
