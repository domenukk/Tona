//! Regression tests for app lifecycle transitions (leaving/returning to the app via
//! `WindowFocused`, `WindowOccluded`, `AppLifecycle`, `CursorLeft`), `0 Hz` idle-wake long-press
//! correctness, `Carousel` `ended_starts` bounds/visibility isolation, 3-finger `ZoomableView`
//! pinch + finger-swap baseline reset, high-DPI `VirtualJoystick` hit-testing + arena claiming,
//! and resume `dt`-spike clamping.

use core::time::Duration;

#[cfg(feature = "throttler")]
use bevy::window::{AppLifecycle, WindowOccluded};
#[cfg(feature = "throttler")]
use bevy::winit::{UpdateMode, WinitSettings};
use bevy::{
    input::{
        InputPlugin,
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    time::TimeUpdateStrategy,
    window::{CursorLeft, WindowFocused},
};
#[cfg(feature = "throttler")]
use vut::animations::MotionSettings;
use vut::{
    HapticRequest, InputModality, Interaction, LongPressEvent, LongPressTracker, SubWindowState,
    SwipeDismissible, TouchGestureArena, TouchGestureMessage, VutEnvironment, VutPlugin, Widget,
    animations::Presence,
    docking::window::SubWindowDisplayMode,
    drag_drop::{ActiveDrag, DragConfig, DragGhost, DragOver, Dragging, make_entity_draggable},
    scroll::{PullToRefreshEvent, PullToRefreshPhase, PullToRefreshState},
    widgets::{
        UserManipulating,
        hud::{TouchActionButtonState, TouchActionEvent, VirtualJoystick, VirtualJoystickState},
        mobile::{Carousel, CarouselState, ToastHost, ToastQueue, ToastRequest},
        modern::BottomSheetState,
        scroll_view::{ScrollConfig, ScrollDirection, ScrollState as WidgetScrollState},
        tooltip_host::TooltipNode,
        xy_pad::XyPadState,
        zoomable_view::ZoomState,
    },
};
#[cfg(feature = "throttler")]
use vut::{KeepAwake, VutAppThrottler};
use vut_core::PointerIdKey;
#[cfg(feature = "throttler")]
use vut_core::{MotionPolicy, RedrawReason};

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
fn touch_down_after_long_idle_sleep_does_not_fire_instant_long_press() {
    let mut app = new_ui_app();
    app.update();

    // Simulate waking up from a 10-second `0 Hz` sleep on the exact frame the finger touches down.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(10)));
    send_touch(&mut app, 101, TouchPhase::Started, Vec2::new(120.0, 120.0));

    let msgs = app.world().resource::<Messages<TouchGestureMessage>>();
    let mut cursor = msgs.get_cursor();
    assert!(
        !cursor
            .read(msgs)
            .any(|m| matches!(m, TouchGestureMessage::LongPress { .. })),
        "brand-new TouchPhase::Started after long sleep must never fire instant LongPress"
    );

    // Quick release 16 ms later must register as a clean Tap.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        16,
    )));
    send_touch(&mut app, 101, TouchPhase::Ended, Vec2::new(120.0, 120.0));
    let msgs = app.world().resource::<Messages<TouchGestureMessage>>();
    let mut cursor = msgs.get_cursor();
    assert!(
        cursor.read(msgs).any(|m| matches!(
            *m,
            TouchGestureMessage::Tap {
                pointer: PointerIdKey(101),
                ..
            }
        )),
        "quick release after wake must emit Tap"
    );
    assert!(
        app.world().resource::<Messages<HapticRequest>>().is_empty(),
        "no LongPress haptic should fire on a clean Tap after sleep"
    );
}

#[cfg(feature = "throttler")]
#[test]
fn event_driven_throttler_schedules_single_shot_wake_for_pending_long_press() {
    let mut app = new_ui_app();
    app.insert_resource(VutAppThrottler::event_driven());
    app.insert_resource(WinitSettings::default());
    // Even under Reduced motion, functional long-press must still schedule a wake-up timer!
    app.world_mut().resource_mut::<MotionSettings>().policy = MotionPolicy::Reduced;
    app.update();

    send_touch(&mut app, 102, TouchPhase::Started, Vec2::new(200.0, 200.0));
    // Drain the 2 settle frames while finger stays completely still.
    for _ in 0..4 {
        app.update();
    }
    let reason = app.world().resource::<VutAppThrottler>().last_reason();
    match reason {
        RedrawReason::LowRateTimer { next_wake_ms } => {
            assert!(
                (16..=460).contains(&next_wake_ms),
                "expected single-shot long-press wake in 16..=460ms, got {next_wake_ms}ms"
            );
        }
        other => panic!("expected LowRateTimer for pending long-press hold, got {other:?}"),
    }
}

#[test]
fn window_blur_and_app_suspend_cancel_all_inflight_gestures_drags_and_tooltips() {
    #[derive(Resource, Default)]
    struct LpFired(bool);

    let mut app = new_ui_app();
    let env = VutEnvironment::default();

    let scroll = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(300.0),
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
    let xypad = app
        .world_mut()
        .spawn((
            Node::default(),
            XyPadState {
                x: 0.5,
                y: 0.5,
                is_dragging: true,
            },
            UserManipulating,
        ))
        .id();
    let zoom = app
        .world_mut()
        .spawn((
            Node::default(),
            ZoomState {
                last_pinch_distance: Some(120.0),
                last_pinch_midpoint: Some(Vec2::new(200.0, 200.0)),
                ..default()
            },
        ))
        .id();
    let lp_ent = app
        .world_mut()
        .spawn((
            Node::default(),
            LongPressTracker {
                timer: Timer::from_seconds(0.5, TimerMode::Once),
                is_down: true,
            },
        ))
        .id();
    let action_btn = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::Pressed,
            TouchActionButtonState {
                action: String::from("jump"),
                pressed: true,
            },
        ))
        .id();
    let subwin = app
        .world_mut()
        .spawn(SubWindowState {
            drag_boundary: Entity::PLACEHOLDER,
            is_dragging: true,
            display_mode: SubWindowDisplayMode::Normal,
            saved_rect: None,
            min_size: Vec2::new(100.0, 100.0),
            resizable: true,
        })
        .id();
    let ghost = app.world_mut().spawn((Node::default(), DragGhost)).id();
    let drag_src = app
        .world_mut()
        .spawn((
            Node::default(),
            DragConfig::default(),
            ActiveDrag {
                source_entity: Entity::PLACEHOLDER,
                ghost_entity: Some(ghost),
                start_position: Vec2::ZERO,
            },
            Dragging,
        ))
        .id();
    make_entity_draggable(&mut app.world_mut().commands().entity(drag_src), 1_u32);
    let drop_over = app.world_mut().spawn((Node::default(), DragOver)).id();
    let tooltip = app.world_mut().spawn((Node::default(), TooltipNode)).id();

    let mut joystick = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(500.0),
            top: Val::Px(100.0),
            width: Val::Px(120.0),
            height: Val::Px(120.0),
            ..default()
        })
        .with_children(|p| {
            joystick = VirtualJoystick::new("move").spawn(p, &env);
        });

    app.init_resource::<LpFired>();
    app.add_observer(|_: On<LongPressEvent>, mut fired: ResMut<LpFired>| {
        fired.0 = true;
    });

    app.update();
    app.update();

    // Start live touch gestures across scroll, bottom sheet, and virtual joystick.
    send_touch(&mut app, 1, TouchPhase::Started, Vec2::new(150.0, 80.0));
    send_touch(&mut app, 1, TouchPhase::Moved, Vec2::new(150.0, 140.0));
    send_touch(&mut app, 2, TouchPhase::Started, Vec2::new(400.0, 420.0));
    send_touch(&mut app, 2, TouchPhase::Moved, Vec2::new(400.0, 530.0));
    send_touch(&mut app, 3, TouchPhase::Started, Vec2::new(560.0, 160.0));
    send_touch(&mut app, 3, TouchPhase::Moved, Vec2::new(595.0, 160.0));

    assert!(
        app.world()
            .get::<WidgetScrollState>(scroll)
            .expect("scroll")
            .is_dragging
    );
    assert!(
        app.world()
            .get::<SwipeDismissible>(sheet)
            .expect("swipe")
            .state
            .offset_px
            > 90.0
    );
    assert!(
        app.world()
            .get::<VirtualJoystickState>(joystick)
            .expect("joy")
            .active_pointer
            .is_some()
    );

    // User leaves the app (Alt-Tab / app switcher) -> WindowFocused(false)!
    app.world_mut().write_message(WindowFocused {
        window: Entity::PLACEHOLDER,
        focused: false,
    });
    app.update();

    let st = app
        .world()
        .get::<WidgetScrollState>(scroll)
        .expect("scroll");
    assert!(!st.is_dragging);
    assert_eq!(st.active_touch_id, None);
    assert_eq!(
        app.world()
            .get::<PullToRefreshState>(scroll)
            .expect("ptr")
            .phase,
        PullToRefreshPhase::Idle
    );
    assert!(
        app.world()
            .resource::<Messages<PullToRefreshEvent>>()
            .is_empty()
    );
    assert!(
        app.world()
            .get::<BottomSheetState>(sheet)
            .expect("sheet")
            .open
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
    assert!(
        !app.world()
            .get::<XyPadState>(xypad)
            .expect("xy")
            .is_dragging
    );
    assert!(app.world().get::<UserManipulating>(xypad).is_none());
    assert_eq!(
        app.world()
            .get::<ZoomState>(zoom)
            .expect("zoom")
            .last_pinch_distance,
        None
    );
    assert!(
        !app.world()
            .get::<LongPressTracker>(lp_ent)
            .expect("lp")
            .is_down
    );
    assert!(
        !app.world()
            .get::<TouchActionButtonState>(action_btn)
            .expect("btn")
            .pressed
    );
    assert_eq!(
        *app.world().get::<Interaction>(action_btn).expect("inter"),
        Interaction::None
    );
    let action_msgs = app.world().resource::<Messages<TouchActionEvent>>();
    let mut action_cur = action_msgs.get_cursor();
    assert!(
        action_cur
            .read(action_msgs)
            .any(|ev| ev.button == action_btn && !ev.pressed),
        "leaving app must emit released TouchActionEvent for held action button"
    );
    assert!(
        !app.world()
            .get::<SubWindowState>(subwin)
            .expect("subwin")
            .is_dragging
    );
    assert!(app.world().get::<ActiveDrag>(drag_src).is_none());
    assert!(app.world().get::<Dragging>(drag_src).is_none());
    assert!(app.world().get_entity(ghost).is_err());
    assert!(app.world().get::<DragOver>(drop_over).is_none());
    assert!(app.world().get_entity(tooltip).is_err());
    assert_eq!(
        app.world()
            .get::<VirtualJoystickState>(joystick)
            .expect("joy")
            .active_pointer,
        None
    );
    assert_eq!(
        app.world()
            .get::<VirtualJoystickState>(joystick)
            .expect("joy")
            .axis,
        Vec2::ZERO
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .active_pointer_count(),
        0
    );

    // Coming back 5 seconds later must NOT fire a phantom LongPressEvent!
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(5)));
    app.world_mut().write_message(WindowFocused {
        window: Entity::PLACEHOLDER,
        focused: true,
    });
    app.update();
    assert!(!app.world().resource::<LpFired>().0);
}

#[cfg(feature = "throttler")]
#[test]
fn app_suspend_and_occlusion_park_throttler_and_resume_wakes_immediately() {
    let mut app = new_ui_app();
    app.insert_resource(VutAppThrottler::event_driven());
    app.insert_resource(WinitSettings::default());
    app.world_mut().spawn(KeepAwake);
    app.update();
    assert_eq!(
        app.world().resource::<VutAppThrottler>().last_reason(),
        RedrawReason::KeepAwake
    );

    // App suspended -> must park at 0 Hz (Idle) even with KeepAwake present!
    app.world_mut().write_message(AppLifecycle::Suspended);
    app.update();
    assert_eq!(
        app.world().resource::<VutAppThrottler>().last_reason(),
        RedrawReason::Idle
    );
    assert_ne!(
        app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::Continuous
    );

    // App resumes -> wakes immediately!
    app.world_mut().write_message(AppLifecycle::WillResume);
    app.update();
    assert_eq!(
        app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::Continuous
    );

    // Window occluded -> parks cleanly; un-occluded -> wakes cleanly!
    app.world_mut().write_message(WindowOccluded {
        window: Entity::PLACEHOLDER,
        occluded: true,
    });
    app.update();
    assert_eq!(
        app.world().resource::<VutAppThrottler>().last_reason(),
        RedrawReason::Idle
    );
    app.world_mut().write_message(WindowOccluded {
        window: Entity::PLACEHOLDER,
        occluded: false,
    });
    app.update();
    assert_eq!(
        app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::Continuous
    );
}

#[test]
fn cursor_left_clears_hover_interaction_and_floating_tooltip() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::window::WindowPlugin::default(),
        InputPlugin,
        VutPlugin,
    ));
    let hovered = app
        .world_mut()
        .spawn((Node::default(), Interaction::Hovered))
        .id();
    let pressed = app
        .world_mut()
        .spawn((Node::default(), Interaction::Pressed))
        .id();
    let tooltip = app.world_mut().spawn((Node::default(), TooltipNode)).id();
    app.update();
    assert_eq!(
        *app.world().get::<Interaction>(hovered).expect("hovered"),
        Interaction::Hovered
    );
    assert_eq!(
        *app.world().get::<Interaction>(pressed).expect("pressed"),
        Interaction::Pressed
    );

    app.world_mut().write_message(CursorLeft {
        window: Entity::PLACEHOLDER,
    });
    app.update();

    assert_eq!(
        *app.world().get::<Interaction>(hovered).expect("hovered"),
        Interaction::None
    );
    assert_eq!(
        *app.world().get::<Interaction>(pressed).expect("pressed"),
        Interaction::Pressed
    );
    assert!(app.world().get_entity(tooltip).is_err());
    // Ensure CursorLeft never flipped InputModality to Touch.
    assert_eq!(
        *app.world().resource::<InputModality>(),
        InputModality::Pointer
    );
}

#[test]
fn carousel_ignores_off_bounds_horizontal_flick_and_hidden_carousels() {
    let mut app = new_ui_app();
    let env = VutEnvironment::default();
    let mut visible_car = Entity::PLACEHOLDER;
    let mut hidden_car = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(300.0),
            height: Val::Px(160.0),
            ..default()
        })
        .with_children(|p| {
            visible_car = Carousel::new("visible", 2).spawn(p, &env);
        });
    app.world_mut()
        .commands()
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(300.0),
            height: Val::Px(160.0),
            ..default()
        })
        .with_children(|p| {
            hidden_car = Carousel::new("hidden", 2).spawn(p, &env);
        });
    app.update();
    app.world_mut()
        .get_mut::<Node>(hidden_car)
        .expect("hidden node")
        .display = Display::None;
    app.update();
    app.update();

    // Fast horizontal flick far BELOW the carousel (y = 500) must NOT flip page!
    send_touch(&mut app, 71, TouchPhase::Started, Vec2::new(260.0, 500.0));
    send_touch(&mut app, 71, TouchPhase::Moved, Vec2::new(120.0, 500.0));
    send_touch(&mut app, 71, TouchPhase::Ended, Vec2::new(60.0, 500.0));
    assert_eq!(
        app.world()
            .get::<CarouselState>(visible_car)
            .expect("car")
            .active_page,
        0,
        "off-bounds horizontal flick must not flip Carousel page"
    );

    // Fast horizontal flick INSIDE visible carousel flips only visible_car (not hidden_car).
    send_touch(&mut app, 72, TouchPhase::Started, Vec2::new(240.0, 80.0));
    send_touch(&mut app, 72, TouchPhase::Moved, Vec2::new(100.0, 80.0));
    send_touch(&mut app, 72, TouchPhase::Ended, Vec2::new(40.0, 80.0));
    assert_eq!(
        app.world()
            .get::<CarouselState>(visible_car)
            .expect("car")
            .active_page,
        1
    );
    assert_eq!(
        app.world()
            .get::<CarouselState>(hidden_car)
            .expect("hidden car")
            .active_page,
        0
    );
}

#[test]
fn zoomable_view_pinches_with_third_claimed_finger_and_resets_baseline_on_finger_swap() {
    let mut app = new_ui_app();
    let other_ctrl = app.world_mut().spawn_empty().id();
    let zoom = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(800.0),
                height: Val::Px(600.0),
                ..default()
            },
            Interaction::None,
            ZoomState::default(),
        ))
        .id();
    app.update();
    app.update();

    // Finger 1 is exclusively claimed by another control (e.g., slider/joystick).
    send_touch(&mut app, 1, TouchPhase::Started, Vec2::new(40.0, 40.0));
    assert!(
        app.world_mut()
            .resource_mut::<TouchGestureArena>()
            .claim_pointer(PointerIdKey(1), other_ctrl)
    );
    // Fingers 2 & 3 pinch the ZoomableView simultaneously.
    send_touch(&mut app, 2, TouchPhase::Started, Vec2::new(300.0, 300.0));
    send_touch(&mut app, 3, TouchPhase::Started, Vec2::new(400.0, 300.0));
    send_touch(&mut app, 3, TouchPhase::Moved, Vec2::new(500.0, 300.0));
    let scale_after_pinch = app.world().get::<ZoomState>(zoom).expect("zoom").scale;
    assert!(
        scale_after_pinch > 1.5,
        "2 unclaimed fingers must pinch even while a 3rd finger is claimed, got {scale_after_pinch}"
    );

    // Swap finger 3 out and touch finger 4 far away in the same frame: scale must NOT jump!
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Ended,
        position: Vec2::new(500.0, 300.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 3,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(750.0, 300.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 4,
    });
    app.update();
    let scale_after_swap = app.world().get::<ZoomState>(zoom).expect("zoom").scale;
    assert!(
        (scale_after_swap - scale_after_pinch).abs() < 1e-4,
        "swapping pinch finger must reset baseline instead of jumping scale ({scale_after_pinch} -> {scale_after_swap})"
    );
}

#[test]
fn virtual_joystick_hidpi_hit_test_claims_arena_and_toast_clamps_resume_dt() {
    let mut app = new_ui_app();
    let env = VutEnvironment::default();
    let mut joy = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(60.0),
            top: Val::Px(60.0),
            width: Val::Px(120.0),
            height: Val::Px(120.0),
            ..default()
        })
        .with_children(|p| {
            joy = VirtualJoystick::new("stick").spawn(p, &env);
        });
    let mut toast_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            toast_ent = ToastHost::new().spawn(p, &env);
        });
    app.update();
    app.update();

    // Simulate 2.0x Retina HiDPI physical transform (center logical (120, 120) -> physical (240, 240)).
    if let Some(mut cn) = app.world_mut().get_mut::<ComputedNode>(joy) {
        cn.size = Vec2::new(240.0, 240.0);
        cn.inverse_scale_factor = 0.5;
    }
    if let Some(mut gt) = app.world_mut().get_mut::<UiGlobalTransform>(joy) {
        *gt = UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
            240.0, 240.0,
        )));
    }

    send_touch(&mut app, 91, TouchPhase::Started, Vec2::new(120.0, 120.0));
    assert_eq!(
        app.world()
            .get::<VirtualJoystickState>(joy)
            .expect("joy")
            .active_pointer,
        Some(PointerIdKey(91)),
        "HiDPI virtual joystick must hit-test in logical coordinates"
    );
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(91)),
        Some(joy),
        "VirtualJoystick must claim TouchGestureArena ownership"
    );

    // Drag right, then hide the joystick mid-drag (e.g., pause menu opens without focus loss):
    // must zero axis, clear active_pointer, and release the arena claim immediately.
    send_touch(&mut app, 91, TouchPhase::Moved, Vec2::new(165.0, 120.0));
    assert!(
        app.world()
            .get::<VirtualJoystickState>(joy)
            .expect("joy")
            .axis
            .x
            > 0.2
    );
    app.world_mut()
        .get_mut::<Node>(joy)
        .expect("joy node")
        .display = Display::None;
    app.update();
    let hidden_joy = app.world().get::<VirtualJoystickState>(joy).expect("joy");
    assert_eq!(hidden_joy.active_pointer, None);
    assert_eq!(hidden_joy.axis, Vec2::ZERO);
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(91)),
        None,
        "hiding a VirtualJoystick mid-drag must release its arena claim"
    );

    // Queue a 1.0 s toast, activate it, then resume with a 10.0 s dt spike -> toast stays visible!
    let mut toast_req = ToastRequest::info("sync", "Synced");
    toast_req.duration_secs = 1.0;
    app.world_mut().resource_mut::<ToastQueue>().push(toast_req);
    app.update();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(10)));
    app.update();
    assert!(
        app.world().resource::<ToastQueue>().active.is_some(),
        "resume dt spike must not instantly dismiss an unread toast"
    );
    assert_eq!(
        app.world().get::<Node>(toast_ent).expect("toast").display,
        Display::Flex
    );
}
