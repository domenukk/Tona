//! Regression tests covering unified Touch + Mouse + Keyboard ergonomics across `Slider`,
//! `ToggleSwitch`, `Tabs`, `ScrollView`, `TouchGestureArena`, `FocusManager` (`:focus-visible`),
//! sticky touch-hover suppression, and lean non-pill `SlidingIndicator` / SVG vector performance.

#![forbid(unsafe_code)]

use core::time::Duration;

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
        touch::{ForceTouch, TouchInput, TouchPhase},
    },
    prelude::*,
};
use vut::{
    A11yNode, A11yToggled, ContourSurface, FocusAxisCapture, FocusManager, FocusStepValue,
    HapticRequest, HasModifier, InputModality, Interaction, InteractionSpring, MotionClockOverride,
    ScrollView, ShapeContour, Slider, SliderOrientation, SliderState, SlidingIndicator,
    SlidingIndicatorItem, StatefulStyles, StylizedSurfaceSpec, SurfaceRole, Tabs, TabsState,
    ToggleSwitch, ToggleSwitchState, TouchGestureArena, VutEnvironment, VutGamePlugin, Widget,
    animations::bindings::spawn_sliding_contour_child,
    focus::set_focus_from_pointer,
    scroll::ScrollState as UnifiedScrollState,
    style::Modifier,
    testing::VutTestHarness,
    widgets::{
        UserManipulating,
        scroll_view::{ScrollState as WidgetScrollState, ScrollView as WidgetScrollView},
        slider::{SliderParts, SliderTrack},
        tabs::TabButton,
    },
};
use vut_core::{HapticEvent, MIN_TOUCH_TARGET_PX, PointerIdKey};

fn send_touch(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    app.world_mut().write_message(TouchInput {
        id,
        phase,
        position,
        window: Entity::PLACEHOLDER,
        force: Option::<ForceTouch>::None,
    });
}

fn send_key(app: &mut App, key_code: KeyCode, logical_key: Key, pressed: bool, repeat: bool) {
    app.world_mut().write_message(KeyboardInput {
        key_code,
        logical_key,
        state: if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        },
        text: None,
        repeat,
        window: Entity::PLACEHOLDER,
    });
}

fn find_slider_track(world: &mut World, slider: Entity) -> Entity {
    let mut q = world.query::<(Entity, &SliderTrack)>();
    q.iter(world)
        .find_map(|(e, t)| (t.slider_entity == slider).then_some(e))
        .expect("slider track entity")
}

#[test]
fn slider_touch_capture_survives_off_track_drift_enforces_48dp_slop_and_arbitrates_scroll_view() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let mut scroll_ent = Entity::PLACEHOLDER;
    let mut top_slider = Entity::PLACEHOLDER;
    let mut bottom_slider = Entity::PLACEHOLDER;
    let mut vert_slider = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            scroll_ent = ScrollView::new()
                .children((
                    Slider::bipolar("Head Width"),
                    Slider::bipolar("Head Length"),
                ))
                .spawn(root, &env);
            vert_slider = Slider::new("Height")
                .orientation(SliderOrientation::Vertical)
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let mut sq = app.world_mut().query::<(Entity, &Name, &SliderState)>();
    for (ent, name, _) in sq.iter(app.world()) {
        if name.as_str() == "Slider(Head Width)" {
            top_slider = ent;
        } else if name.as_str() == "Slider(Head Length)" {
            bottom_slider = ent;
        }
    }
    assert_ne!(top_slider, Entity::PLACEHOLDER);
    assert_ne!(bottom_slider, Entity::PLACEHOLDER);

    // 2x HiDPI: ScrollView logical rect [0, 0, 400, 400], center (200, 200) -> phys (400, 400), size (800, 800).
    app.world_mut().entity_mut(scroll_ent).insert((
        ComputedNode {
            size: Vec2::new(800.0, 800.0),
            inverse_scale_factor: 0.5,
            ..default()
        },
        UiGlobalTransform::from_xy(400.0, 400.0),
    ));

    // Thin 200x8 logical track centered at (150, 100) for top_slider -> phys size (400, 16), center (300, 200).
    let top_track = find_slider_track(app.world_mut(), top_slider);
    app.world_mut().entity_mut(top_track).insert((
        ComputedNode {
            size: Vec2::new(400.0, 16.0),
            inverse_scale_factor: 0.5,
            ..default()
        },
        UiGlobalTransform::from_xy(300.0, 200.0),
    ));
    // Adjacent stacked thin track centered at (150, 144) for bottom_slider.
    let bottom_track = find_slider_track(app.world_mut(), bottom_slider);
    app.world_mut().entity_mut(bottom_track).insert((
        ComputedNode {
            size: Vec2::new(400.0, 16.0),
            inverse_scale_factor: 0.5,
            ..default()
        },
        UiGlobalTransform::from_xy(300.0, 288.0),
    ));

    // Touch down 18 dp BELOW top_slider's thin 8 px track (inside 48 dp slop, y = 118, closer to 100 than 144).
    send_touch(&mut app, 7, TouchPhase::Started, Vec2::new(150.0, 118.0));
    app.update();

    // Switching to Touch modality must expand horizontal track min_height to 48 dp and vertical slider min_width to 48 dp.
    assert_eq!(
        *app.world().resource::<InputModality>(),
        InputModality::Touch
    );
    assert_eq!(
        app.world().get::<Node>(top_track).unwrap().min_height,
        Val::Px(MIN_TOUCH_TARGET_PX)
    );
    assert_eq!(
        app.world().get::<Node>(vert_slider).unwrap().min_width,
        Val::Px(MIN_TOUCH_TARGET_PX)
    );
    // Value MUST NOT scramble on touch down before 8 dp axis lock resolves!
    assert_eq!(
        app.world().get::<SliderState>(top_slider).unwrap().current,
        0.0
    );

    // 1) Horizontal drag crosses 8 dp slop -> Slider captures pointer 7, thumb lifts, ScrollView stays frozen.
    send_touch(&mut app, 7, TouchPhase::Moved, Vec2::new(200.0, 119.0));
    app.update();
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(7)),
        Some(top_slider)
    );
    assert!(app.world().get::<UserManipulating>(top_slider).is_some());
    assert!(
        (app.world().get::<SliderState>(top_slider).unwrap().current - 0.5).abs() < 1e-3,
        "x=200 on [50, 250] maps to +0.5"
    );
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .offset_y,
        0.0
    );
    // Thumb scales up tactically during active manipulation (zero relayout).
    let thumb_ent = app.world().get::<SliderParts>(top_slider).unwrap().thumb;
    assert!(app.world().get::<UiTransform>(thumb_ent).unwrap().scale.x > 1.1);
    // Focus moved logically to top_slider with :focus-visible hidden (touch interaction!).
    let fm = app.world().resource::<FocusManager>();
    assert_eq!(fm.focused_entity, Some(top_slider));
    assert!(!fm.focus_visible);

    // 2) Finger drifts 120 px vertically OFF the thin track (y = 240) and moves left across bipolar zero to x = 100 (-0.5).
    app.world_mut()
        .resource_mut::<Messages<HapticRequest>>()
        .clear();
    send_touch(&mut app, 7, TouchPhase::Moved, Vec2::new(100.0, 240.0));
    app.update();
    assert!(
        (app.world().get::<SliderState>(top_slider).unwrap().current - (-0.5)).abs() < 1e-3,
        "Active pointer capture must track x=100 -> -0.5 even 140 dp below the thin track"
    );
    assert_eq!(
        app.world()
            .get::<SliderState>(bottom_slider)
            .unwrap()
            .current,
        0.0,
        "Adjacent slider must not be touched by captured pointer 7"
    );
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .offset_y,
        0.0,
        "Parent vertical ScrollView must stay locked out while slider owns pointer 7"
    );
    let saw_detent = app
        .world_mut()
        .resource_mut::<Messages<HapticRequest>>()
        .drain()
        .any(|h| h.0 == HapticEvent::DetentSnap);
    assert!(
        saw_detent,
        "Crossing bipolar origin during drag must emit DetentSnap haptic"
    );

    // Release pointer 7 -> UserManipulating cleared, thumb returns to 1.0, ScrollView gets no flick velocity.
    send_touch(&mut app, 7, TouchPhase::Ended, Vec2::new(100.0, 240.0));
    app.update();
    assert!(app.world().get::<UserManipulating>(top_slider).is_none());
    assert_eq!(
        app.world().get::<UiTransform>(thumb_ent).unwrap().scale,
        Vec2::ONE
    );
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .velocity_y,
        0.0
    );

    // 3) Vertical drag starting directly on top_slider yields to parent vertical ScrollView with ZERO slider change!
    send_touch(&mut app, 8, TouchPhase::Started, Vec2::new(150.0, 100.0));
    app.update();
    send_touch(&mut app, 8, TouchPhase::Moved, Vec2::new(151.0, 120.0));
    app.update();
    send_touch(&mut app, 8, TouchPhase::Moved, Vec2::new(152.0, 160.0));
    app.update();
    assert!(
        (app.world().get::<SliderState>(top_slider).unwrap().current - (-0.5)).abs() < 1e-3,
        "Vertical scroll gesture must not alter horizontal slider value"
    );
    assert!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .offset_y
            < -30.0,
        "Parent vertical ScrollView must scroll smoothly on vertical drag across slider"
    );
    send_touch(&mut app, 8, TouchPhase::Ended, Vec2::new(152.0, 160.0));
    app.update();

    // 4) Clean double-tap on top_slider resets back to default (0.0)!
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(50));
    send_touch(&mut app, 9, TouchPhase::Started, Vec2::new(200.0, 100.0));
    app.update();
    send_touch(&mut app, 9, TouchPhase::Ended, Vec2::new(200.0, 100.0));
    app.update();
    assert!((app.world().get::<SliderState>(top_slider).unwrap().current - 0.5).abs() < 1e-3);

    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(120));
    send_touch(&mut app, 10, TouchPhase::Started, Vec2::new(200.0, 100.0));
    app.update();
    send_touch(&mut app, 10, TouchPhase::Ended, Vec2::new(200.0, 100.0));
    app.update();
    assert_eq!(
        app.world().get::<SliderState>(top_slider).unwrap().current,
        0.0,
        "Touch double-tap within 0.30s must reset bipolar slider to default 0.0"
    );
}

#[test]
fn widget_scroll_view_respects_slider_arena_claim_and_clears_dragging_on_out_of_bounds_release() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let mut scroll_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            scroll_ent = WidgetScrollView::new()
                .children(Slider::bipolar("Pan"))
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let mut sq = app
        .world_mut()
        .query_filtered::<Entity, With<SliderState>>();
    let slider_ent = sq.single(app.world()).expect("single slider");
    let track_ent = find_slider_track(app.world_mut(), slider_ent);

    app.world_mut().entity_mut(scroll_ent).insert((
        ComputedNode {
            size: Vec2::new(400.0, 400.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(200.0, 200.0),
    ));
    app.world_mut().entity_mut(track_ent).insert((
        ComputedNode {
            size: Vec2::new(200.0, 12.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(200.0, 150.0),
    ));

    // Horizontal drag on the embedded slider claims pointer 2 and keeps WidgetScrollView still.
    send_touch(&mut app, 2, TouchPhase::Started, Vec2::new(200.0, 150.0));
    app.update();
    send_touch(&mut app, 2, TouchPhase::Moved, Vec2::new(260.0, 152.0));
    app.update();
    assert!(app.world().get::<SliderState>(slider_ent).unwrap().current > 0.4);
    assert!(
        !app.world()
            .get::<WidgetScrollState>(scroll_ent)
            .unwrap()
            .is_dragging
    );
    assert_eq!(
        app.world()
            .get::<WidgetScrollState>(scroll_ent)
            .unwrap()
            .offset,
        Vec2::ZERO
    );
    send_touch(&mut app, 2, TouchPhase::Ended, Vec2::new(260.0, 152.0));
    app.update();

    // Vertical drag starting inside WidgetScrollView and ending OUTSIDE its bounds (y = 650)
    // must still clear `is_dragging` and `active_touch_id`!
    send_touch(&mut app, 1, TouchPhase::Started, Vec2::new(200.0, 260.0));
    app.update();
    send_touch(&mut app, 1, TouchPhase::Moved, Vec2::new(200.0, 290.0));
    app.update();
    send_touch(&mut app, 1, TouchPhase::Moved, Vec2::new(200.0, 340.0));
    app.update();
    assert!(
        app.world()
            .get::<WidgetScrollState>(scroll_ent)
            .unwrap()
            .is_dragging
    );
    send_touch(&mut app, 1, TouchPhase::Ended, Vec2::new(200.0, 650.0));
    app.update();
    let st = app.world().get::<WidgetScrollState>(scroll_ent).unwrap();
    assert!(
        !st.is_dragging,
        "Out-of-bounds touch release must clear is_dragging"
    );
    assert_eq!(st.active_touch_id, None);
}

#[test]
fn slider_keyboard_shift_precision_repeat_and_focus_visible_ring_transitions() {
    let mut h = VutTestHarness::new_full();
    let slider = h.spawn(Slider::bipolar("Exposure"));
    h.tick(2);

    h.app.world_mut().entity_mut(slider).insert((
        ComputedNode {
            size: Vec2::new(200.0, 32.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(150.0, 100.0),
    ));

    // Pointer focus hides :focus-visible ring while keeping logical focus on slider.
    h.app
        .world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus_from_pointer(fm.as_mut(), &mut cmds, slider);
        });
    h.app.world_mut().flush();
    h.tick(1);

    let ring = h
        .app
        .world()
        .resource::<FocusManager>()
        .focus_ring_entity
        .unwrap();
    assert_eq!(
        *h.app.world().get::<Visibility>(ring).unwrap(),
        Visibility::Hidden
    );

    // Shift + ArrowRight applies fine precision (0.25% of span 2.0 = 0.005) AND reveals :focus-visible ring!
    h.app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ShiftLeft);
    send_key(
        &mut h.app,
        KeyCode::ArrowRight,
        Key::ArrowRight,
        true,
        false,
    );
    h.tick(1);
    assert!(
        (h.get::<SliderState>(slider).current - 0.005).abs() < 1e-4,
        "Shift+ArrowRight must apply 0.25% fine step (+0.005)"
    );
    assert!(h.app.world().resource::<FocusManager>().focus_visible);
    assert_eq!(
        *h.app.world().get::<Visibility>(ring).unwrap(),
        Visibility::Inherited
    );

    // Key repeat event while ArrowRight is held continues stepping finely without needing release/re-press.
    h.app
        .world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear_just_pressed(KeyCode::ArrowRight);
    send_key(&mut h.app, KeyCode::ArrowRight, Key::ArrowRight, true, true);
    h.tick(1);
    assert!(
        (h.get::<SliderState>(slider).current - 0.010).abs() < 1e-4,
        "Held ArrowRight key-repeat must continue stepping"
    );
}

#[test]
fn touch_modality_suppresses_sticky_hover_on_springs_and_stateful_styles() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));

    let base_col = Color::srgb(0.2, 0.2, 0.2);
    let hover_col = Color::srgb(0.8, 0.2, 0.2);
    let spring_ent = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::Hovered,
            UiTransform::IDENTITY,
            InteractionSpring::default(),
        ))
        .id();
    let style_ent = app
        .world_mut()
        .spawn((
            Node::default(),
            BackgroundColor(base_col),
            Interaction::Hovered,
            StatefulStyles {
                base: Some(Box::new(
                    Modifier::new().bg(base_col).to_interaction_patch(),
                )),
                hover: Some(Box::new(
                    Modifier::new().bg(hover_col).to_interaction_patch(),
                )),
                pressed: None,
                focused: None,
                transition: None,
                active_interaction: None,
            },
        ))
        .id();

    // Pointer modality enables hover feedback.
    app.insert_resource(MotionClockOverride {
        fixed_dt_secs: Some(0.05),
    });
    *app.world_mut().resource_mut::<InputModality>() = InputModality::Pointer;
    app.update();
    app.update();
    assert!(app.world().get::<UiTransform>(spring_ent).unwrap().scale.x > 1.001);
    assert!(
        (app.world()
            .get::<BackgroundColor>(style_ent)
            .unwrap()
            .0
            .to_srgba()
            .red
            - 0.8)
            .abs()
            < 1e-3
    );

    // Touch modality suppresses sticky hover completely (returns to scale 1.0 and base color).
    *app.world_mut().resource_mut::<InputModality>() = InputModality::Touch;
    for _ in 0..10 {
        app.update();
    }
    assert!(
        (app.world().get::<UiTransform>(spring_ent).unwrap().scale.x - 1.0).abs() < 1e-3,
        "InteractionSpring must suppress sticky hover under InputModality::Touch"
    );
    assert!(
        (app.world()
            .get::<BackgroundColor>(style_ent)
            .unwrap()
            .0
            .to_srgba()
            .red
            - 0.2)
            .abs()
            < 1e-3,
        "StatefulStyles must suppress sticky hover under InputModality::Touch"
    );

    // Touch press still delivers tactile depression!
    *app.world_mut().get_mut::<Interaction>(spring_ent).unwrap() = Interaction::Pressed;
    app.update();
    app.update();
    assert!(app.world().get::<UiTransform>(spring_ent).unwrap().scale.x < 0.999);
}

#[test]
fn toggle_switch_and_tabs_sync_a11y_swipe_gamepad_and_non_pill_contour_indicator() {
    let mut h = VutTestHarness::new_full();
    let toggle = h.spawn(ToggleSwitch::new("Mirror").start_on(false));
    let tabs = h.spawn(Tabs::new(&["Face", "Jaw", "Eyes"]));

    // Spawn a non-pill chamfered-octagon SlidingIndicator to verify zero-relayout contour support.
    let mut contour_bar = Entity::PLACEHOLDER;
    let mut contour_ind = Entity::PLACEHOLDER;
    h.app
        .world_mut()
        .commands()
        .spawn((
            Node::default(),
            ComputedNode {
                size: Vec2::new(300.0, 48.0),
                inverse_scale_factor: 1.0,
                ..default()
            },
            UiGlobalTransform::from_xy(150.0, 24.0),
        ))
        .with_children(|bar| {
            contour_bar = bar.target_entity();
            let spec = StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon {
                chamfer_px: 8.0,
            });
            contour_ind =
                spawn_sliding_contour_child(bar, contour_bar, 0, spec, SurfaceRole::Primary);
            for idx in 0..3 {
                bar.spawn((
                    Node::default(),
                    SlidingIndicatorItem {
                        owner: contour_bar,
                        index: idx,
                    },
                    ComputedNode {
                        size: Vec2::new(100.0, 48.0),
                        inverse_scale_factor: 1.0,
                        ..default()
                    },
                    UiGlobalTransform::from_xy(50.0 + idx as f32 * 100.0, 24.0),
                ));
            }
        });
    h.app.world_mut().flush();
    h.tick(2);

    assert!(h.has::<ContourSurface>(contour_ind));
    assert!(h.has::<SlidingIndicator>(contour_ind));
    assert!(h.get::<SlidingIndicator>(contour_ind).initialized);

    // Unrelated HUD Node mutation must NOT dirty a settled SlidingIndicator.
    let hud_counter = h.app.world_mut().spawn(Node::default()).id();
    h.tick(1);
    h.app.world_mut().clear_trackers();
    h.app.world_mut().get_mut::<Node>(hud_counter).unwrap().left = Val::Px(12.0);
    h.tick(1);
    assert!(
        !h.app
            .world()
            .entity(contour_ind)
            .get_ref::<UiTransform>()
            .unwrap()
            .is_changed(),
        "Unrelated HUD node mutation must not churn settled SlidingIndicator"
    );

    // ToggleSwitch: swipe-right turns ON and updates AccessKit toggled state; Space turns OFF and reveals focus.
    h.simulate_drag(toggle, Vec2::new(24.0, 1.0));
    h.tick(1);
    assert!(h.get::<ToggleSwitchState>(toggle).is_on);
    assert_eq!(h.get::<A11yNode>(toggle).toggled, Some(A11yToggled::True));

    h.app
        .world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus_from_pointer(fm.as_mut(), &mut cmds, toggle);
        });
    h.app.world_mut().flush();
    send_key(&mut h.app, KeyCode::Space, Key::Space, true, false);
    h.tick(1);
    assert!(!h.get::<ToggleSwitchState>(toggle).is_on);
    assert_eq!(h.get::<A11yNode>(toggle).toggled, Some(A11yToggled::False));
    assert!(h.app.world().resource::<FocusManager>().focus_visible);

    // Tabs: has FocusAxisCapture::Horizontal, centered buttons, and syncs A11yNode.selected on FocusStepValue!
    assert_eq!(
        h.app.world().get::<FocusAxisCapture>(tabs).copied(),
        Some(FocusAxisCapture::Horizontal)
    );
    h.app.world_mut().write_message(FocusStepValue {
        target: tabs,
        delta: 1.0,
        fine: false,
    });
    h.tick(2);
    assert_eq!(h.get::<TabsState>(tabs).active, 1);

    let bar_ent = h.children(tabs).unwrap()[0];
    let mut selected_indices = Vec::new();
    for &child in h.children(bar_ent).unwrap() {
        if let Some(tb) = h.app.world().get::<TabButton>(child) {
            let node = h.app.world().get::<Node>(child).unwrap();
            assert_eq!(node.align_items, AlignItems::Center);
            assert_eq!(node.justify_content, JustifyContent::Center);
            if h.app
                .world()
                .get::<A11yNode>(child)
                .is_some_and(|a| a.is_selected)
            {
                selected_indices.push(tb.index);
            }
        }
    }
    assert_eq!(selected_indices, vec![1]);
}

#[test]
fn themed_style_suppresses_sticky_touch_hover_and_pointer_focus_wash() {
    use vut::{UiButton, focus::set_focus};

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();
    let mut btn = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            btn = UiButton::solid("Launch").spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();
    app.update();

    let rest_bg = app.world().get::<BackgroundColor>(btn).unwrap().0;

    // Desktop mouse hover applies hover_alpha state layer.
    *app.world_mut().resource_mut::<InputModality>() = InputModality::Pointer;
    app.world_mut().entity_mut(btn).insert(Interaction::Hovered);
    app.update();
    let hover_bg = app.world().get::<BackgroundColor>(btn).unwrap().0;
    assert_ne!(
        hover_bg, rest_bg,
        "Pointer hover must tint interactive button"
    );

    // Switching to Touch modality immediately strips lingering sticky hover tint.
    *app.world_mut().resource_mut::<InputModality>() = InputModality::Touch;
    app.update();
    assert_eq!(
        app.world().get::<BackgroundColor>(btn).unwrap().0,
        rest_bg,
        "Touch modality must suppress sticky ThemedStyle hover_alpha"
    );
    app.world_mut().entity_mut(btn).insert(Interaction::None);
    *app.world_mut().resource_mut::<InputModality>() = InputModality::Pointer;
    app.update();

    // Pointer-originated focus leaves zero focus_alpha wash; keyboard focus reveals it.
    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus_from_pointer(fm.as_mut(), &mut cmds, btn);
        });
    app.world_mut().flush();
    app.update();
    assert_eq!(
        app.world().get::<BackgroundColor>(btn).unwrap().0,
        rest_bg,
        "Pointer click focus must not leave focus_alpha wash"
    );

    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus(fm.as_mut(), &mut cmds, btn);
        });
    app.world_mut().flush();
    app.update();
    assert_ne!(
        app.world().get::<BackgroundColor>(btn).unwrap().0,
        rest_bg,
        "Keyboard :focus-visible must apply focus_alpha state layer"
    );
}

#[test]
fn range_slider_touch_capture_scroll_yield_double_tap_reset_and_keyboard() {
    use vut::{RangeSlider, RangeSliderState, Signal, widgets::modern::controls::RangeTrackMarker};

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    let env = VutEnvironment::default();

    let range_sig = app
        .world_mut()
        .spawn(Signal::new((20.0_f32, 80.0_f32)))
        .id();
    let mut scroll_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            scroll_ent = ScrollView::new()
                .children(
                    RangeSlider::new("Freq", 0.0, 100.0, 20.0, 80.0)
                        .default_range(25.0, 75.0)
                        .bind(range_sig),
                )
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let slider_ent = app
        .world_mut()
        .query_filtered::<Entity, With<RangeSliderState>>()
        .single(app.world())
        .expect("range slider");
    let track_ent = app
        .world_mut()
        .query_filtered::<Entity, With<RangeTrackMarker>>()
        .single(app.world())
        .expect("range track");

    app.world_mut().entity_mut(scroll_ent).insert((
        ComputedNode {
            size: Vec2::new(400.0, 400.0),
            content_size: Vec2::new(400.0, 1200.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(200.0, 200.0),
    ));
    app.world_mut().entity_mut(track_ent).insert((
        ComputedNode {
            size: Vec2::new(200.0, 24.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(150.0, 100.0), // [50..250, 88..112]
    ));

    // Horizontal drag near low thumb (x=90 => 20%) down to x=70 (10%) locks scroll & updates signal.
    send_touch(&mut app, 21, TouchPhase::Started, Vec2::new(90.0, 100.0));
    app.update();
    send_touch(&mut app, 21, TouchPhase::Moved, Vec2::new(78.0, 101.0));
    app.update();
    send_touch(&mut app, 21, TouchPhase::Moved, Vec2::new(70.0, 160.0));
    app.update();
    let st = *app.world().get::<RangeSliderState>(slider_ent).unwrap();
    assert!((st.low - 10.0).abs() < 0.5 && (st.high - 80.0).abs() < 0.5);
    assert_eq!(
        app.world()
            .get::<UnifiedScrollState>(scroll_ent)
            .unwrap()
            .offset_y,
        0.0
    );
    assert!(!app.world().resource::<FocusManager>().focus_visible);
    send_touch(&mut app, 21, TouchPhase::Ended, Vec2::new(70.0, 160.0));
    app.update();
    assert!(
        (app.world()
            .get::<Signal<(f32, f32)>>(range_sig)
            .unwrap()
            .value
            .0
            - 10.0)
            .abs()
            < 0.5
    );

    // Double-tap restores default_range (25..=75).
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(60));
    send_touch(&mut app, 22, TouchPhase::Started, Vec2::new(210.0, 100.0));
    app.update();
    send_touch(&mut app, 22, TouchPhase::Ended, Vec2::new(210.0, 100.0));
    app.update();
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(100));
    send_touch(&mut app, 23, TouchPhase::Started, Vec2::new(210.0, 100.0));
    app.update();
    send_touch(&mut app, 23, TouchPhase::Ended, Vec2::new(210.0, 100.0));
    app.update();
    let reset = *app.world().get::<RangeSliderState>(slider_ent).unwrap();
    assert_eq!((reset.low, reset.high), (25.0, 75.0));

    // Keyboard PageUp selects high thumb, ArrowRight advances by 2%, and reveals :focus-visible.
    send_key(&mut app, KeyCode::PageUp, Key::PageUp, true, false);
    send_key(&mut app, KeyCode::ArrowRight, Key::ArrowRight, true, false);
    app.update();
    let after_kb = *app.world().get::<RangeSliderState>(slider_ent).unwrap();
    assert!((after_kb.high - 77.0).abs() < 0.1);
    assert!(app.world().resource::<FocusManager>().focus_visible);
}

#[test]
fn segmented_contour_carousel_isolation_xypad_arena_and_compact_surface_skin() {
    use vut::{
        Carousel, CarouselState, SegmentedControl, SegmentedControlState,
        responsive::TextDirectionRes,
        surfaces::ContourSurface,
        touch::{TouchGestureArena, TouchGestureMessage},
        widgets::xy_pad::{XyPad, XyPadState},
    };
    use vut_core::{
        PointerIdKey, RgbaColor, ShapeContour, StylizedSurfaceSpec, SurfaceSkin, TextDirection,
    };

    // Compact boxed SurfaceSkin preserves identical serde wire encoding.
    let mut spec =
        StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon { chamfer_px: 6.0 });
    spec.fill = Some(RgbaColor::from_u8(48, 122, 255, 255));
    assert!(
        core::mem::size_of::<SurfaceSkin>() <= 48,
        "SurfaceSkin must stay compact: got {} B",
        core::mem::size_of::<SurfaceSkin>()
    );
    let skin = SurfaceSkin::stylized(spec.clone());
    let json = serde_json::to_string(&skin).expect("serialize skin");
    let decoded: SurfaceSkin = serde_json::from_str(&json).expect("deserialize skin");
    assert_eq!(decoded, skin);
    assert_eq!(decoded.as_stylized(), Some(&spec));

    // Contoured non-pill SegmentedControl + RTL keyboard navigation + :focus-visible reveal.
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));
    app.init_resource::<Touches>();
    app.add_systems(PreUpdate, bevy::input::touch::touch_screen_input_system);
    let env = VutEnvironment::default();
    let mut seg = Entity::PLACEHOLDER;
    let mut carousel = Entity::PLACEHOLDER;
    let mut pad = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            seg = SegmentedControl::new(&["Day", "Dusk", "Night"])
                .indicator_contour(spec)
                .spawn(root, &env);
            carousel = Carousel::new("Hero", 3).spawn(root, &env);
            pad = XyPad::new().spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    let has_contour_indicator = app
        .world()
        .get::<Children>(seg)
        .unwrap()
        .iter()
        .any(|c| app.world().get::<ContourSurface>(c).is_some());
    assert!(
        has_contour_indicator,
        "indicator_contour must spawn ContourSurface"
    );

    app.world_mut()
        .resource_scope(|world, mut fm: Mut<FocusManager>| {
            let mut cmds = world.commands();
            set_focus_from_pointer(fm.as_mut(), &mut cmds, seg);
        });
    app.world_mut().flush();
    *app.world_mut().resource_mut::<TextDirectionRes>() = TextDirectionRes(TextDirection::Rtl);
    send_key(&mut app, KeyCode::ArrowLeft, Key::ArrowLeft, true, false);
    app.update();
    assert_eq!(
        app.world()
            .get::<SegmentedControlState>(seg)
            .unwrap()
            .active,
        1
    );
    assert!(app.world().resource::<FocusManager>().focus_visible);

    // Carousel ignores a real fast horizontal touch flick started & owned by a sibling XyPad!
    *app.world_mut().resource_mut::<TextDirectionRes>() = TextDirectionRes(TextDirection::Ltr);
    app.world_mut().entity_mut(pad).insert((
        ComputedNode {
            size: Vec2::new(100.0, 100.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from_xy(350.0, 350.0), // [300..400, 300..400]
    ));
    send_touch(&mut app, 77, TouchPhase::Started, Vec2::new(390.0, 350.0));
    app.update();
    assert_eq!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(77)),
        Some(pad)
    );
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(Duration::from_millis(16));
    send_touch(&mut app, 77, TouchPhase::Moved, Vec2::new(250.0, 200.0));
    app.update();
    // XyPad tracks outside its bounds and clamps cleanly to (0.0, 1.0).
    let pad_st = app.world().get::<XyPadState>(pad).unwrap();
    assert!((pad_st.x - 0.0).abs() < 1e-4 && (pad_st.y - 1.0).abs() < 1e-4 && pad_st.is_dragging);
    // Finger lifts after a -8,750 px/s horizontal flick -> Carousel MUST remain on page 0!
    send_touch(&mut app, 77, TouchPhase::Ended, Vec2::new(250.0, 200.0));
    app.update();
    assert!(!app.world().get::<XyPadState>(pad).unwrap().is_dragging);
    assert_eq!(
        app.world()
            .get::<CarouselState>(carousel)
            .unwrap()
            .active_page,
        0,
        "Carousel must ignore horizontal swipe owned by sibling XyPad/Slider"
    );

    // Next frame: stale pointer-77 claim is swept cleanly, and an unclaimed horizontal swipe flips Carousel!
    app.update();
    assert!(
        !app.world()
            .resource::<TouchGestureArena>()
            .is_any_captured()
    );
    app.world_mut()
        .write_message(TouchGestureMessage::DragEnded {
            pointer: PointerIdKey(78),
            velocity: Vec2::new(-420.0, 0.0),
            vertical: false,
            position: Vec2::new(120.0, 120.0),
        });
    app.update();
    assert_eq!(
        app.world()
            .get::<CarouselState>(carousel)
            .unwrap()
            .active_page,
        1
    );
}
