//! Regression & ergonomic verification tests for VUT multi-touch arbitration, 1:1 interactive
//! swipe-to-dismiss, pinch isolation, modality grace-window switching, frame-rate-independent
//! scroll inertia, nested/diagonal `ScrollView`s, bottom-overscroll `VutAppThrottler` wake,
//! `DragDrop` `UiGlobalTransform` ghosts, and `Navigator` edge-swipe pointer claims.

use core::time::Duration;

#[cfg(feature = "throttler")]
use bevy::winit::{UpdateMode, WinitSettings};
use bevy::{
    ecs::hierarchy::ChildOf,
    input::{
        InputPlugin,
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    time::TimeUpdateStrategy,
    window::CursorMoved,
};
#[cfg(feature = "throttler")]
use vut::VutAppThrottler;
use vut::{
    HapticRequest, InputModality, Interaction, SwipeDismissible, TouchGestureArena,
    TouchGestureMessage, VutEnvironment, VutPlugin, Widget,
    animations::Presence,
    drag_drop::{ActiveDrag, DragConfig, DragGhost, DraggableSource, make_entity_draggable},
    scroll::{ScrollContent, ScrollState as LegacyScrollState},
    widgets::{
        modern::BottomSheetState,
        scroll_view::{ScrollConfig, ScrollDirection, ScrollState as WidgetScrollState},
        slider::{Slider, SliderState, SliderTrack},
        zoomable_view::ZoomState,
    },
};
#[cfg(feature = "throttler")]
use vut_core::RedrawReason;
use vut_core::{HapticEvent, KineticAxis, PointerIdKey};

fn new_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins.set(bevy::time::TimePlugin),
        InputPlugin,
        VutPlugin,
    ));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    app
}

fn new_ui_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::window::WindowPlugin::default(),
        InputPlugin,
        bevy::transform::TransformPlugin,
        bevy::picking::DefaultPickingPlugins,
        bevy::ui::UiPlugin,
        bevy::text::TextPlugin,
        VutPlugin,
    ));
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(800, 600),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    app.world_mut().spawn(Camera2d);
    app
}

fn send_touch(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    app.world_mut().write_message(TouchInput {
        phase,
        position,
        window: Entity::PLACEHOLDER,
        force: None,
        id,
    });
    app.update();
}

#[test]
fn slop_crossing_emits_both_drag_started_and_initial_drag_moved() {
    let mut app = new_app();
    send_touch(&mut app, 11, TouchPhase::Started, Vec2::new(100.0, 100.0));
    app.world_mut()
        .resource_mut::<Messages<TouchGestureMessage>>()
        .clear();

    // Move 14 px downward in a single frame (crosses 8 dp slop).
    send_touch(&mut app, 11, TouchPhase::Moved, Vec2::new(100.0, 114.0));
    let mut reader = app
        .world_mut()
        .resource_mut::<Messages<TouchGestureMessage>>()
        .get_cursor();
    let events: Vec<TouchGestureMessage> = reader
        .read(app.world().resource::<Messages<TouchGestureMessage>>())
        .copied()
        .collect();

    assert!(
        events.contains(&TouchGestureMessage::DragStarted {
            pointer: PointerIdKey(11),
            vertical: true,
        }),
        "expected DragStarted, got {events:?}"
    );
    assert!(
        events.iter().any(|ev| matches!(
            *ev,
            TouchGestureMessage::DragMoved {
                pointer: PointerIdKey(11),
                delta,
                vertical: true,
                ..
            } if (delta.y - 14.0).abs() < 1e-4
        )),
        "expected initial DragMoved with delta.y=14.0 on slop-crossing frame, got {events:?}"
    );
}

#[test]
fn claimed_pointers_are_excluded_from_pinch_and_zoomable_view() {
    let mut app = new_app();
    let owner_a = app.world_mut().spawn_empty().id();
    let owner_b = app.world_mut().spawn_empty().id();
    let zoom_ent = app
        .world_mut()
        .spawn((Node::default(), Interaction::None, ZoomState::default()))
        .id();

    send_touch(&mut app, 1, TouchPhase::Started, Vec2::new(100.0, 100.0));
    send_touch(&mut app, 2, TouchPhase::Started, Vec2::new(200.0, 100.0));
    {
        let mut arena = app.world_mut().resource_mut::<TouchGestureArena>();
        assert!(arena.claim_pointer(PointerIdKey(1), owner_a));
        assert!(arena.claim_pointer(PointerIdKey(2), owner_b));
    }

    // Spread both fingers apart; neither should produce Pinch or zoom `zoom_ent`.
    send_touch(&mut app, 1, TouchPhase::Moved, Vec2::new(50.0, 100.0));
    send_touch(&mut app, 2, TouchPhase::Moved, Vec2::new(280.0, 100.0));

    let msgs = app.world().resource::<Messages<TouchGestureMessage>>();
    let mut cursor = msgs.get_cursor();
    let any_pinch = cursor
        .read(msgs)
        .any(|m| matches!(m, TouchGestureMessage::Pinch { .. }));
    assert!(!any_pinch, "claimed pointers must never emit Pinch");

    let zs = app.world().get::<ZoomState>(zoom_ent).expect("ZoomState");
    assert!(
        (zs.scale - 1.0).abs() < 1e-6 && zs.offset == Vec2::ZERO,
        "claimed pointers must not zoom or pan ZoomableView: scale={}, offset={:?}",
        zs.scale,
        zs.offset
    );
}

#[test]
fn input_modality_ignores_synthetic_cursor_and_recovers_on_mouse_move_after_grace() {
    let mut app = new_ui_app();
    send_touch(&mut app, 7, TouchPhase::Started, Vec2::new(40.0, 40.0));
    assert_eq!(
        *app.world().resource::<InputModality>(),
        InputModality::Touch
    );
    send_touch(&mut app, 7, TouchPhase::Ended, Vec2::new(40.0, 40.0));
    app.update();

    // Synthetic CursorMoved within 250 ms grace window must stay in Touch mode.
    app.world_mut().write_message(CursorMoved {
        window: Entity::PLACEHOLDER,
        position: Vec2::new(40.0, 40.0),
        delta: Some(Vec2::new(1.0, 0.0)),
    });
    app.update();
    assert_eq!(
        *app.world().resource::<InputModality>(),
        InputModality::Touch
    );

    // Advance past grace window and move mouse without clicking -> returns to Pointer mode.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        350,
    )));
    app.update();
    app.world_mut().write_message(CursorMoved {
        window: Entity::PLACEHOLDER,
        position: Vec2::new(120.0, 80.0),
        delta: Some(Vec2::new(80.0, 40.0)),
    });
    app.update();
    assert_eq!(
        *app.world().resource::<InputModality>(),
        InputModality::Pointer
    );
}

#[test]
fn swipe_dismiss_respects_bounds_child_slider_claims_snapback_and_1_to_1_scrub() {
    let mut app = new_ui_app();
    // Spawn a BottomSheet (y: 380..600) with a horizontal Slider inside it (y: 440..464).
    let sheet = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(380.0),
                width: Val::Px(800.0),
                height: Val::Px(220.0),
                ..default()
            },
            UiTransform::IDENTITY,
            SwipeDismissible::bottom_sheet(220.0),
            BottomSheetState { open: true },
            Presence::fade(true),
        ))
        .id();
    let env = VutEnvironment::default();
    let mut slider = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(sheet)
        .with_children(|parent| {
            slider = Slider::new("vol")
                .min(0.0)
                .max(1.0)
                .initial_value(0.2)
                .spawn(parent, &env);
        });
    app.update();
    app.update();
    let (track_start_x, track_end_x, track_center_y) = {
        let mut q = app
            .world_mut()
            .query::<(&SliderTrack, &ComputedNode, &UiGlobalTransform)>();
        let (_, cn, ugt) = q
            .iter(app.world())
            .find(|(t, _, _)| t.slider_entity == slider)
            .expect("slider track");
        let inv_scale = cn.inverse_scale_factor();
        let size = cn.size() * inv_scale;
        let center = ugt.translation * inv_scale;
        (center.x - size.x * 0.3, center.x + size.x * 0.35, center.y)
    };

    // 1. Touch outside sheet bounds (y = 100) and drag down 150 px -> sheet stays open.
    send_touch(&mut app, 10, TouchPhase::Started, Vec2::new(400.0, 100.0));
    send_touch(&mut app, 10, TouchPhase::Moved, Vec2::new(400.0, 250.0));
    send_touch(&mut app, 10, TouchPhase::Ended, Vec2::new(400.0, 250.0));
    assert!(
        app.world()
            .get::<BottomSheetState>(sheet)
            .expect("sheet")
            .open
    );

    // 2. Drag child horizontal slider from 20% to 85% -> slider moves, sheet stays open.
    send_touch(
        &mut app,
        11,
        TouchPhase::Started,
        Vec2::new(track_start_x, track_center_y),
    );
    send_touch(
        &mut app,
        11,
        TouchPhase::Moved,
        Vec2::new(track_end_x, track_center_y),
    );
    send_touch(
        &mut app,
        11,
        TouchPhase::Ended,
        Vec2::new(track_end_x, track_center_y),
    );
    assert!(
        app.world()
            .get::<SliderState>(slider)
            .expect("slider")
            .current
            > 0.5
    );
    assert!(
        app.world()
            .get::<BottomSheetState>(sheet)
            .expect("sheet")
            .open
    );

    // 3. Short downward drag on sheet (40 px < 83.6 px threshold, slow) -> scrubs 1:1 then snaps back.
    send_touch(&mut app, 12, TouchPhase::Started, Vec2::new(600.0, 400.0));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        250,
    )));
    send_touch(&mut app, 12, TouchPhase::Moved, Vec2::new(600.0, 440.0));
    let mid_off = app
        .world()
        .get::<SwipeDismissible>(sheet)
        .expect("swipe")
        .state
        .offset_px;
    assert!(
        (mid_off - 40.0).abs() < 1.0,
        "expected 1:1 scrub ~40px, got {mid_off}"
    );
    send_touch(&mut app, 12, TouchPhase::Ended, Vec2::new(600.0, 440.0));
    assert!(
        app.world()
            .get::<BottomSheetState>(sheet)
            .expect("sheet")
            .open,
        "short slow drag must snap back, not dismiss"
    );
    assert!(
        app.world()
            .get::<SwipeDismissible>(sheet)
            .expect("swipe")
            .state
            .offset_px
            .abs()
            < 1e-4
    );

    // 4. Full downward drag on sheet (100 px > 83.6 px threshold) -> dismisses on release + haptic.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    send_touch(&mut app, 13, TouchPhase::Started, Vec2::new(600.0, 400.0));
    send_touch(&mut app, 13, TouchPhase::Moved, Vec2::new(600.0, 500.0));
    assert!(
        app.world()
            .get::<BottomSheetState>(sheet)
            .expect("sheet")
            .open
    );
    send_touch(&mut app, 13, TouchPhase::Ended, Vec2::new(600.0, 500.0));
    assert!(
        !app.world()
            .get::<BottomSheetState>(sheet)
            .expect("sheet")
            .open,
        "drag past dismiss_fraction must close BottomSheet on release"
    );
    let haptics = app.world().resource::<Messages<HapticRequest>>();
    let mut hc = haptics.get_cursor();
    assert!(hc.read(haptics).any(|h| h.0 == HapticEvent::Selection));
}

#[test]
fn kinetic_axis_and_legacy_scroll_are_frame_rate_independent_across_60hz_and_120hz() {
    // 1. vut-core KineticAxis overscroll snapback
    let mut k60 = KineticAxis {
        offset: -40.0,
        velocity: -200.0,
    };
    let mut k120 = k60;
    for _ in 0..15 {
        k60.step(1.0 / 60.0, 200.0, false);
    }
    for _ in 0..30 {
        k120.step(1.0 / 120.0, 200.0, false);
    }
    assert!(
        (k60.offset - k120.offset).abs() < 2.5,
        "KineticAxis overscroll diverged: 60Hz={} vs 120Hz={}",
        k60.offset,
        k120.offset
    );

    // 2. vut::scroll::ScrollState momentum at 60 Hz vs 120 Hz
    let run_scroll = |hz: f64, steps: usize| -> (f32, f32) {
        let mut app = new_ui_app();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / hz,
        )));
        let outer = app
            .world_mut()
            .spawn((
                Node {
                    width: Val::Px(400.0),
                    height: Val::Px(200.0),
                    overflow: Overflow::clip_y(),
                    ..default()
                },
                LegacyScrollState {
                    offset_y: 50.0,
                    velocity_y: 12.0,
                    offset_x: 0.0,
                    velocity_x: 0.0,
                },
            ))
            .with_children(|p| {
                p.spawn((
                    ScrollContent,
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(400.0),
                        height: Val::Px(1000.0),
                        ..default()
                    },
                ));
            })
            .id();
        // First update initializes Bevy's Time (delta = 0); then run `steps` simulated frames.
        app.update();
        for _ in 0..steps {
            app.update();
        }
        let st = app.world().get::<LegacyScrollState>(outer).expect("state");
        (st.offset_y, st.velocity_y)
    };

    let (off60, vel60) = run_scroll(60.0, 12);
    let (off120, vel120) = run_scroll(120.0, 24);
    assert!(
        (off60 - off120).abs() < 3.0 && (vel60 - vel120).abs() < 0.3,
        "vut::scroll momentum diverged: 60Hz=({off60:.2}, {vel60:.2}) vs 120Hz=({off120:.2}, {vel120:.2})"
    );
}

#[cfg(feature = "throttler")]
#[test]
fn throttler_stays_awake_during_bottom_overscroll_turnaround_then_parks() {
    let mut app = new_ui_app();
    app.insert_resource(VutAppThrottler::event_driven());
    app.insert_resource(WinitSettings::default());

    let outer = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(400.0),
                height: Val::Px(200.0),
                overflow: Overflow::clip_y(),
                ..default()
            },
            LegacyScrollState {
                offset_y: 340.0, // max_scroll_y = 500 - 200 = 300 -> +40px bottom overscroll!
                velocity_y: 0.0, // exact turnaround point where velocity is zero
                offset_x: 0.0,
                velocity_x: 0.0,
            },
        ))
        .with_children(|p| {
            p.spawn((
                ScrollContent,
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(400.0),
                    height: Val::Px(500.0),
                    ..default()
                },
            ));
        })
        .id();

    // First 3 frames: layout runs, bottom overscroll must keep throttler awake (not parked!).
    for _ in 0..3 {
        app.update();
    }
    let st = app.world().get::<LegacyScrollState>(outer).expect("state");
    assert!(
        st.offset_y > 300.0,
        "expected still overscrolled, got {}",
        st.offset_y
    );
    let throttler = app.world().resource::<VutAppThrottler>();
    assert!(
        !throttler.is_parked(),
        "throttler must stay awake during bottom overscroll turnaround, got {:?}",
        throttler.last_reason()
    );
    assert_eq!(
        app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::Continuous
    );

    // Run until rubber-band settles back to 300.0 and throttler parks at 0 Hz.
    for _ in 0..240 {
        app.update();
        if app.world().resource::<VutAppThrottler>().is_parked() {
            break;
        }
    }
    let final_st = app.world().get::<LegacyScrollState>(outer).expect("state");
    assert!(
        (final_st.offset_y - 300.0).abs() < 0.05,
        "bottom overscroll must settle cleanly to 300.0, got {}",
        final_st.offset_y
    );
    assert_eq!(
        app.world().resource::<VutAppThrottler>().last_reason(),
        RedrawReason::Idle
    );
}

#[test]
fn nested_widget_scroll_views_route_only_to_deepest_visible_and_support_diagonal_both() {
    let mut app = new_ui_app();
    let outer = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(600.0),
                height: Val::Px(600.0),
                ..default()
            },
            WidgetScrollState::default(),
            ScrollConfig {
                direction: ScrollDirection::Vertical,
                ..default()
            },
        ))
        .id();
    let inner = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(300.0),
                height: Val::Px(300.0),
                ..default()
            },
            ChildOf(outer),
            WidgetScrollState::default(),
            ScrollConfig {
                direction: ScrollDirection::Both,
                ..default()
            },
        ))
        .id();
    app.update();
    app.update();

    // Diagonal pan inside nested inner `ScrollDirection::Both` container:
    // only `inner` scrolls, and BOTH x and y track the diagonal drag!
    send_touch(&mut app, 31, TouchPhase::Started, Vec2::new(100.0, 100.0));
    send_touch(&mut app, 31, TouchPhase::Moved, Vec2::new(112.0, 120.0));
    send_touch(&mut app, 31, TouchPhase::Ended, Vec2::new(112.0, 120.0));

    let outer_st = app.world().get::<WidgetScrollState>(outer).expect("outer");
    let inner_st = app.world().get::<WidgetScrollState>(inner).expect("inner");
    assert_eq!(
        outer_st.offset,
        Vec2::ZERO,
        "outer must not steal nested inner drag"
    );
    assert!(
        (inner_st.offset.x - 12.0).abs() < 1.0 && (inner_st.offset.y - 20.0).abs() < 1.0,
        "expected diagonal 2D offset ~(12, 20), got {:?}",
        inner_st.offset
    );
}

#[test]
fn drag_drop_ghost_uses_ui_global_transform_and_source_logical_size() {
    let mut app = new_ui_app();
    let src = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(220.0),
                top: Val::Px(178.0),
                width: Val::Px(160.0),
                height: Val::Px(44.0),
                ..default()
            },
            DragConfig::default(),
        ))
        .id();
    make_entity_draggable(&mut app.world_mut().commands().entity(src), 42_u32);
    assert!(app.world().contains_resource::<Messages<HapticRequest>>());
    app.update();
    app.update();

    let location = bevy::picking::pointer::Location {
        target: bevy::camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
            .normalize(Some(Entity::PLACEHOLDER))
            .expect("normalized window ref"),
        position: Vec2::new(300.0, 200.0),
    };
    app.world_mut()
        .entity_mut(src)
        .trigger(|entity| bevy::prelude::PointerDragStart {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                location,
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData {
                camera: Entity::PLACEHOLDER,
                depth: 0.0,
                position: None,
                normal: None,
                extra: None,
            },
        });
    app.update();

    let active = app.world().get::<ActiveDrag>(src).expect("ActiveDrag");
    let ghost = active.ghost_entity.expect("ghost entity");
    assert!(app.world().get::<DraggableSource<u32>>(src).is_some());
    assert!(app.world().get::<DragGhost>(ghost).is_some());
    let ghost_node = app.world().get::<Node>(ghost).expect("ghost Node");
    assert_eq!(ghost_node.left, Val::Px(220.0));
    assert_eq!(ghost_node.top, Val::Px(178.0));
    assert_eq!(ghost_node.width, Val::Px(160.0));
    assert_eq!(ghost_node.height, Val::Px(44.0));
}

#[test]
fn touch_cancel_clears_scroll_view_drag_state_and_pull_to_refresh() {
    use vut::scroll::{PullToRefreshEvent, PullToRefreshPhase, PullToRefreshState};

    let mut app = new_ui_app();
    let scroll = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(400.0),
                height: Val::Px(300.0),
                ..default()
            },
            WidgetScrollState::default(),
            ScrollConfig {
                direction: ScrollDirection::Vertical,
                ..default()
            },
            PullToRefreshState {
                threshold_px: 30.0,
                ..default()
            },
        ))
        .id();
    app.update();
    app.update();

    send_touch(&mut app, 41, TouchPhase::Started, Vec2::new(200.0, 100.0));
    send_touch(&mut app, 41, TouchPhase::Moved, Vec2::new(200.0, 160.0));
    let during = app.world().get::<WidgetScrollState>(scroll).expect("state");
    assert!(during.is_dragging, "expected dragging during pull");
    assert_eq!(during.active_touch_id, Some(41));
    assert_eq!(
        app.world()
            .get::<PullToRefreshState>(scroll)
            .expect("ptr")
            .phase,
        PullToRefreshPhase::Armed
    );

    // OS cancels the gesture mid-pull: must clear drag/pointer/velocity/PTR without firing refresh.
    send_touch(&mut app, 41, TouchPhase::Canceled, Vec2::new(200.0, 160.0));
    let after = app.world().get::<WidgetScrollState>(scroll).expect("state");
    assert!(
        !after.is_dragging,
        "canceled touch must clear is_dragging so spring-back is not stuck"
    );
    assert_eq!(after.active_touch_id, None);
    assert_eq!(after.velocity, Vec2::ZERO);
    assert_eq!(
        app.world()
            .get::<PullToRefreshState>(scroll)
            .expect("ptr")
            .phase,
        PullToRefreshPhase::Idle
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(41)),
        None
    );
    assert!(
        app.world()
            .resource::<Messages<PullToRefreshEvent>>()
            .is_empty(),
        "canceled pull-to-refresh must not emit PullToRefreshEvent"
    );
}

#[test]
fn touch_cancel_resets_swipe_dismiss_visual_without_closing() {
    let mut app = new_ui_app();
    let sheet = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(380.0),
                width: Val::Px(800.0),
                height: Val::Px(220.0),
                ..default()
            },
            UiTransform::IDENTITY,
            SwipeDismissible::bottom_sheet(220.0),
            BottomSheetState { open: true },
            Presence::fade(true),
        ))
        .id();
    app.update();
    app.update();

    send_touch(&mut app, 51, TouchPhase::Started, Vec2::new(400.0, 420.0));
    send_touch(&mut app, 51, TouchPhase::Moved, Vec2::new(400.0, 540.0));
    assert!(
        app.world()
            .get::<SwipeDismissible>(sheet)
            .expect("swipe")
            .state
            .offset_px
            > 100.0
    );

    send_touch(&mut app, 51, TouchPhase::Canceled, Vec2::new(400.0, 540.0));
    assert!(
        app.world()
            .get::<BottomSheetState>(sheet)
            .expect("sheet")
            .open,
        "canceled swipe must keep sheet open even past dismiss distance"
    );
    assert_eq!(
        app.world()
            .get::<SwipeDismissible>(sheet)
            .expect("swipe")
            .state
            .offset_px,
        0.0
    );
    assert_eq!(
        app.world()
            .get::<UiTransform>(sheet)
            .expect("tf")
            .translation,
        UiTransform::IDENTITY.translation
    );
}

#[test]
fn sub_slop_move_does_not_double_tick_long_press_duration() {
    let mut app = new_app();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    // First update initializes Time (delta = 0).
    app.update();
    send_touch(&mut app, 61, TouchPhase::Started, Vec2::new(100.0, 100.0));

    // Three 100 ms sub-slop moves = 300 ms total (< 450 ms threshold).
    // Before the fix, each frame double-counted `dt`, firing LongPress at ~225 ms!
    send_touch(&mut app, 61, TouchPhase::Moved, Vec2::new(101.0, 100.0));
    send_touch(&mut app, 61, TouchPhase::Moved, Vec2::new(102.0, 100.0));
    send_touch(&mut app, 61, TouchPhase::Moved, Vec2::new(103.0, 100.0));
    {
        let msgs = app.world().resource::<Messages<TouchGestureMessage>>();
        let mut cur = msgs.get_cursor();
        assert!(
            !cur.read(msgs)
                .any(|m| matches!(m, TouchGestureMessage::LongPress { .. })),
            "long-press must not fire prematurely at 300 ms during sub-slop drift"
        );
    }

    // Two more 100 ms frames bring total hold to 500 ms (>= 450 ms) -> fires LongPress at last_pos.
    app.update();
    app.update();
    let msgs = app.world().resource::<Messages<TouchGestureMessage>>();
    let mut cur = msgs.get_cursor();
    assert!(
        cur.read(msgs).any(|m| matches!(
            *m,
            TouchGestureMessage::LongPress {
                pointer: PointerIdKey(61),
                position,
            } if (position.x - 103.0).abs() < 1e-4
        )),
        "expected LongPress after 450 ms preserving sub-slop last_pos"
    );
}

#[cfg(feature = "throttler")]
#[test]
fn widget_scroll_view_bottom_overscroll_keeps_throttler_awake() {
    let mut app = new_ui_app();
    app.insert_resource(VutAppThrottler::event_driven());
    app.insert_resource(WinitSettings::default());

    app.world_mut().spawn((
        Node {
            width: Val::Px(400.0),
            height: Val::Px(200.0),
            ..default()
        },
        WidgetScrollState {
            offset: Vec2::new(0.0, -340.0),
            max_depth: Vec2::new(0.0, 300.0),
            velocity: Vec2::ZERO,
            ..default()
        },
        ScrollConfig {
            enable_spring: true,
            ..default()
        },
    ));
    app.update();
    app.update();
    let throttler = app.world().resource::<VutAppThrottler>();
    assert!(
        !throttler.is_parked(),
        "widget ScrollView bottom overscroll at zero velocity must keep throttler awake, got {:?}",
        throttler.last_reason()
    );
}
