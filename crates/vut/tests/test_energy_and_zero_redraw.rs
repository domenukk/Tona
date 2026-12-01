//! Zero-redraw energy efficiency integration suite (`PowerPacingPolicy::EventDriven`,
//! `RedrawReason`, equality-gated `Signal`/`Bind` wakes, occlusion-gated continuous animators,
//! `500 ms` caret/clock blink sleep, `reduced_motion` parking, and conditional see-through
//! backdrop invalidation).

use core::fmt::Write as _;
use std::time::{Duration, Instant};

use bevy::{
    prelude::*,
    window::{PrimaryWindow, RequestRedraw, WindowResolution},
    winit::{UpdateMode, WinitSettings},
};
use vut::{
    A11yPreferencesRes, ActiveTheme, AdaptiveScaffold, AnimatedVectorPlayer, AnimatedVectorView,
    BackdropActivity, BodyText, Column, FocusManager, GlassConfig, GlassSurface, GlassVibe, Grid,
    GridState, HasModifier, KeyframePlayer, MotionClockOverride, NavItem, RouteContext, Row,
    Screen, SegmentClockBlink, SegmentDisplay, SegmentDisplaySurface, SegmentedControl,
    ShimmerSurface, SignalCommandsExt, SignalWorldExt, Skeleton, Slider, Spinner, SpinnerState,
    SplitNavigator, SubWindow, Surface, SvgIcon, Tabs, TextInput, ToggleSwitch, ViewportMetricsRes,
    VutAppThrottler, VutEnvironment, Widget, WidgetBindExt, WidgetMotionExt, WidgetScreenExt,
    set_focus, testing::VutTestHarness, vector_animations,
    widgets::text_input::TextInputCursorMarker,
};
use vut_core::{
    GlassQuality, IconGlyph, KeyframeClip, MotionPose, PowerPacingPolicy, RedrawReason,
    tokens::presets,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum MailRoute {
    Inbox,
}

fn build_mail_master(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .children((BodyText::new("Inbox"), BodyText::new("Starred")))
        .into_screen()
}

fn build_mail_detail(_route: &MailRoute, _ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .children((BodyText::new("Select a thread"),))
        .into_screen()
}

#[derive(Resource, Debug, Clone)]
struct LiveSensorRes {
    shown_watts: u32,
    hidden_tick: u64,
}

fn configure_window(world: &mut World, logical_w: f32, logical_h: f32, scale_factor: f32) {
    let mut res = WindowResolution::default();
    res.set_scale_factor_override(Some(scale_factor));
    res.set(logical_w, logical_h);

    let mut q = world.query_filtered::<&mut Window, With<PrimaryWindow>>();
    if let Ok(mut win) = q.single_mut(world) {
        win.resolution = res;
    } else {
        world.spawn((
            Window {
                resolution: res,
                ..default()
            },
            PrimaryWindow,
        ));
    }
}

#[test]
fn event_driven_parks_at_zero_hz_with_zero_idle_change_ticks_and_fast_steady_step() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(VutAppThrottler::event_driven());
    harness
        .app
        .world_mut()
        .insert_resource(MotionClockOverride {
            fixed_dt_secs: Some(1.0 / 60.0),
        });
    configure_window(harness.app.world_mut(), 1280.0, 800.0, 1.0);

    let toggle_sig = harness.create_signal(true);
    let slider_sig = harness.create_signal(0.45_f32);
    let svg_mark = concat!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'>",
        "<path d='M4 12 L10 18 L20 6' stroke='currentColor' stroke-width='2' fill='none'/>",
        "</svg>"
    );

    let scaffold_body = Column::new().fill().gap(12.0).children((
        Row::new().gap(8.0).children((
            SegmentedControl::new(&["Day", "Week", "Month"]).initial(1),
            ToggleSwitch::new("Alerts").start_on(true).bind(toggle_sig),
            SvgIcon::new(svg_mark, 20.0),
        )),
        Tabs::new(&["Overview", "Energy", "Layout"])
            .start_index(0)
            .children((
                BodyText::new("Overview pane"),
                BodyText::new("Energy pane"),
                BodyText::new("Layout pane"),
            )),
        Slider::new("Gain").initial_value(0.45).bind(slider_sig),
        TextInput::new().placeholder("Filter items"),
        Grid::auto_fit(180.0).max_columns(4).children((
            Surface::glass(1)
                .h(64.0)
                .children((BodyText::new("Card A"),)),
            Surface::glass(1)
                .h(64.0)
                .children((BodyText::new("Card B"),)),
            Surface::glass(1)
                .h(64.0)
                .children((BodyText::new("Card C"),)),
        )),
        SplitNavigator::new(MailRoute::Inbox, build_mail_master, build_mail_detail),
    ));

    let items = vec![
        NavItem::vector(IconGlyph::Home, "Home"),
        NavItem::vector(IconGlyph::Search, "Search"),
        NavItem::vector(IconGlyph::Sliders, "Settings"),
    ];
    let _scaffold = harness.spawn(AdaptiveScaffold::new(items, scaffold_body));
    let drag_root = harness.app.world_mut().spawn(Node::default()).id();
    let _win = harness.spawn(
        SubWindow::new("Inspector", drag_root)
            .left(Val::Px(120.0))
            .top(Val::Px(90.0))
            .w(280.0)
            .h(200.0)
            .children((BodyText::new("Pinned"),)),
    );

    // Let initial layout, theme application, and `settle_frames` complete.
    harness.tick(6);

    {
        let w = harness.app.world();
        let throttler = w.resource::<VutAppThrottler>();
        assert_eq!(
            throttler.last_reason(),
            RedrawReason::Idle,
            "Settled rich UI must park immediately in EventDriven mode"
        );
        assert!(throttler.is_parked());

        let ws = w.resource::<WinitSettings>();
        let expected_park = UpdateMode::reactive_low_power(Duration::from_secs(60));
        assert_eq!(ws.focused_mode, expected_park);
        assert_eq!(ws.unfocused_mode, expected_park);
    }

    // Verify 30 consecutive idle frames cause ZERO resource or UI component change-tick churn.
    for frame in 0..30 {
        harness.app.world_mut().clear_trackers();
        harness.app.update();

        let w = harness.app.world_mut();
        assert!(
            !w.is_resource_changed::<VutAppThrottler>(),
            "VutAppThrottler mutated on idle frame {frame}"
        );
        assert!(
            !w.is_resource_changed::<WinitSettings>(),
            "WinitSettings mutated on idle frame {frame}"
        );
        assert!(
            !w.is_resource_changed::<ViewportMetricsRes>(),
            "ViewportMetricsRes mutated on idle frame {frame}"
        );
        assert!(
            !w.is_resource_changed::<ActiveTheme>(),
            "ActiveTheme mutated on idle frame {frame}"
        );
        assert!(
            !w.is_resource_changed::<BackdropActivity>(),
            "BackdropActivity mutated on idle frame {frame}"
        );

        let dirty_nodes = w.query_filtered::<Entity, Changed<Node>>().iter(w).count();
        let dirty_bgs = w
            .query_filtered::<Entity, Changed<BackgroundColor>>()
            .iter(w)
            .count();
        let dirty_tfs = w
            .query_filtered::<Entity, Changed<UiTransform>>()
            .iter(w)
            .count();
        let dirty_texts = w.query_filtered::<Entity, Changed<Text>>().iter(w).count();
        let dirty_glass = w
            .query_filtered::<Entity, Changed<GlassSurface>>()
            .iter(w)
            .count();
        let dirty_grids = w
            .query_filtered::<Entity, Changed<GridState>>()
            .iter(w)
            .count();
        assert_eq!(
            (
                dirty_nodes,
                dirty_bgs,
                dirty_tfs,
                dirty_texts,
                dirty_glass,
                dirty_grids
            ),
            (0, 0, 0, 0, 0, 0),
            "Zero UI components may churn on idle frame {frame}"
        );
    }

    let t0 = Instant::now();
    harness.tick(120);
    let per_tick_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / 120.0;
    println!(
        "[ENERGY BENCH] Full idle UI sweep cost (when woken): {per_tick_us:.1} us/tick (0 Hz when parked)"
    );
}

#[test]
fn reactive_data_wakes_strictly_on_value_change_and_ignores_equal_updates() {
    let mut harness = VutTestHarness::new_full();
    let mut ev_throttler = VutAppThrottler::event_driven();
    ev_throttler.set_policy(PowerPacingPolicy::EventDriven {
        settle_frames: 2,
        max_sleep_ms: 60_000,
    });
    harness.app.world_mut().insert_resource(ev_throttler);
    harness.app.world_mut().insert_resource(LiveSensorRes {
        shown_watts: 14,
        hidden_tick: 0,
    });
    configure_window(harness.app.world_mut(), 1024.0, 768.0, 1.0);

    let count_sig = harness.app.world_mut().spawn_signal(42_i32);
    let label_ent = harness.spawn(
        BodyText::new("0 W").text_from_res(|r: &LiveSensorRes, out| {
            write!(out, "{} W", r.shown_watts).expect("write to String is infallible");
        }),
    );
    harness.tick(5);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle
    );

    // 1. Equal signal write (42 -> 42): zero wake, zero RequestRedraw!
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<RequestRedraw>>()
        .clear();
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(count_sig, 42_i32);
    harness.app.world_mut().flush();
    assert_eq!(
        harness
            .app
            .world()
            .resource::<Messages<RequestRedraw>>()
            .len(),
        0,
        "No-op signal write must not emit RequestRedraw"
    );
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle,
        "No-op signal write must leave throttler parked at Idle"
    );

    // 2. Resource mutation leaving projected string identical ("14 W" -> "14 W"): zero wake!
    harness.app.world_mut().clear_trackers();
    harness
        .app
        .world_mut()
        .resource_mut::<LiveSensorRes>()
        .hidden_tick = 99;
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle,
        "Resource mutation with unchanged formatted output must not wake throttler"
    );

    // 3. Real signal change (42 -> 43): emits RequestRedraw, wakes DataChanged, settles x1, re-parks!
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<RequestRedraw>>()
        .clear();
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(count_sig, 43_i32);
    harness.app.world_mut().flush();
    assert!(
        !harness
            .app
            .world()
            .resource::<Messages<RequestRedraw>>()
            .is_empty(),
        "Real signal change while parked must emit RequestRedraw"
    );
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::DataChanged
    );
    assert_eq!(
        harness.app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::Continuous
    );
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Settling
    );
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle,
        "Must immediately return to 0 Hz sleep after exact settle_frames"
    );

    // 4. Real projected resource change ("14 W" -> "9 W"): updates Text, wakes DataChanged, re-parks!
    harness
        .app
        .world_mut()
        .resource_mut::<LiveSensorRes>()
        .shown_watts = 9;
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .get::<Text>(label_ent)
            .map(|t| t.0.as_str()),
        Some("9 W")
    );
    let r0 = harness
        .app
        .world()
        .resource::<VutAppThrottler>()
        .last_reason();
    harness.tick(1);
    let r1 = harness
        .app
        .world()
        .resource::<VutAppThrottler>()
        .last_reason();
    assert!(
        r0 == RedrawReason::DataChanged || r1 == RedrawReason::DataChanged,
        "Expected DataChanged wake on resource lens change, saw ({r0:?}, {r1:?})"
    );
    harness.tick(3);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle
    );
}

#[test]
fn occluded_animations_and_flat_theme_glass_vibes_sleep_at_zero_hz() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(VutAppThrottler::event_driven());
    *harness.app.world_mut().resource_mut::<ActiveTheme>() =
        ActiveTheme::new(presets::frosted_dark());
    harness
        .app
        .world_mut()
        .insert_resource(MotionClockOverride {
            fixed_dt_secs: Some(1.0 / 60.0),
        });
    configure_window(harness.app.world_mut(), 1024.0, 768.0, 1.0);

    let loop_clip = KeyframeClip::ping_pong(1.2)
        .at(0.0, MotionPose::IDENTITY, vut_core::EaseCurve::SineInOut)
        .at(
            1.0,
            MotionPose::IDENTITY.offset(0.0, -6.0),
            vut_core::EaseCurve::SineInOut,
        );
    let anim_vec = vector_animations::spinner_arc();

    let env = VutEnvironment::default();
    let root = harness.app.world_mut().spawn(Node::default()).id();
    let mut spinner_ent = Entity::PLACEHOLDER;
    let mut skeleton_ent = Entity::PLACEHOLDER;
    let mut vec_ent = Entity::PLACEHOLDER;
    let mut kf_ent = Entity::PLACEHOLDER;
    let mut vibe_ent = Entity::PLACEHOLDER;
    let mut clock_ent = Entity::PLACEHOLDER;

    harness
        .app
        .world_mut()
        .commands()
        .entity(root)
        .with_children(|p| {
            spinner_ent = Spinner::default().spawn(p, &env);
            skeleton_ent = Skeleton::rect(Val::Px(120.0), Val::Px(18.0)).spawn(p, &env);
            vec_ent = AnimatedVectorView::new(anim_vec)
                .square(32.0)
                .spawn(p, &env);
            kf_ent = Surface::new()
                .w(40.0)
                .h(40.0)
                .keyframes(loop_clip)
                .spawn(p, &env);
            vibe_ent = Surface::glass(2).w(80.0).h(40.0).spawn(p, &env);
            clock_ent = SegmentDisplay::clock(12, 30).spawn(p, &env);
        });
    harness.app.world_mut().flush();
    for ent in [
        spinner_ent,
        skeleton_ent,
        vec_ent,
        kf_ent,
        vibe_ent,
        clock_ent,
    ] {
        harness
            .app
            .world_mut()
            .get_mut::<Node>(ent)
            .unwrap()
            .display = Display::None;
    }
    harness
        .app
        .world_mut()
        .entity_mut(vibe_ent)
        .insert(GlassVibe::caustic_shimmer());

    harness.tick(5);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle,
        "All 6 hidden continuous animators must allow 0 Hz sleep"
    );

    // Zero mutations on any occluded animator over 10 ticks.
    for _ in 0..10 {
        harness.app.world_mut().clear_trackers();
        harness.app.update();
        let w = harness.app.world();
        assert!(
            !w.entity(spinner_ent)
                .get_ref::<SpinnerState>()
                .unwrap()
                .is_changed()
        );
        assert!(
            !w.entity(skeleton_ent)
                .get_ref::<ShimmerSurface>()
                .unwrap()
                .is_changed()
        );
        assert!(
            !w.entity(vec_ent)
                .get_ref::<AnimatedVectorPlayer>()
                .unwrap()
                .is_changed()
        );
        assert!(
            !w.entity(kf_ent)
                .get_ref::<KeyframePlayer>()
                .unwrap()
                .is_changed()
        );
        assert!(
            !w.entity(vibe_ent)
                .get_ref::<GlassVibe>()
                .unwrap()
                .is_changed()
        );
        assert!(
            !w.entity(clock_ent)
                .get_ref::<SegmentClockBlink>()
                .unwrap()
                .is_changed()
        );
        assert!(
            !w.entity(clock_ent)
                .get_ref::<SegmentDisplaySurface>()
                .unwrap()
                .is_changed()
        );
    }

    // Unhide the spinner -> immediately wakes to Continuous `Animation` and rotates on GPU!
    harness
        .app
        .world_mut()
        .get_mut::<Node>(spinner_ent)
        .unwrap()
        .display = Display::Flex;
    harness.tick(1);
    harness.app.world_mut().clear_trackers();
    harness
        .app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(32));
    harness.app.world_mut().run_schedule(Update);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Animation
    );
    assert!(
        harness
            .app
            .world()
            .entity(spinner_ent)
            .get_ref::<SpinnerState>()
            .unwrap()
            .is_changed()
    );

    // Hide spinner, unhide GlassVibe, then switch to flat opaque theme -> must sleep at 0 Hz!
    harness
        .app
        .world_mut()
        .get_mut::<Node>(spinner_ent)
        .unwrap()
        .display = Display::None;
    harness
        .app
        .world_mut()
        .get_mut::<Node>(vibe_ent)
        .unwrap()
        .display = Display::Flex;
    harness.tick(2);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Animation
    );
    *harness.app.world_mut().resource_mut::<ActiveTheme>() =
        ActiveTheme::new(presets::editorial_light());
    harness.tick(5);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle,
        "GlassVibe on a theme-flat surface must stop ticking and sleep at 0 Hz"
    );
}

#[test]
fn low_rate_caret_and_segment_clock_sleep_at_500ms_and_park_under_reduced_motion() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(VutAppThrottler::event_driven());
    configure_window(harness.app.world_mut(), 800.0, 600.0, 1.0);

    let input_ent = harness.spawn(TextInput::new().initial_value("hello"));
    harness.tick(5);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle
    );

    // Focus visible TextInput -> low-rate 500 ms sleep (not 60 Hz Continuous!), solid 1.0 initial caret.
    {
        let mut fm = FocusManager::default();
        let mut commands = harness.app.world_mut().commands();
        set_focus(&mut fm, &mut commands, input_ent);
        harness.app.world_mut().flush();
        harness.app.world_mut().insert_resource(fm);
    }
    harness.tick(4);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::LowRateTimer { next_wake_ms: 500 }
    );
    assert_eq!(
        harness.app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::reactive_low_power(Duration::from_millis(500))
    );

    let cursor_alpha = |app: &mut App| -> f32 {
        let w = app.world_mut();
        w.query_filtered::<&BackgroundColor, With<TextInputCursorMarker>>()
            .single(w)
            .expect("cursor")
            .0
            .to_srgba()
            .alpha
    };
    assert!(
        (cursor_alpha(&mut harness.app) - 1.0).abs() < 1e-3,
        "Caret must start immediately visible on focus"
    );

    // Simulate a 500 ms OS low-power timer wakeup -> caret toggles cleanly to 0.0!
    harness
        .app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(520));
    harness.app.world_mut().run_schedule(Update);
    assert!(
        cursor_alpha(&mut harness.app) < 1e-3,
        "Caret must toggle off after 500 ms low-rate wakeup"
    );

    // Reduced motion holds caret solid at 1.0 and parks throttler at 0 Hz Idle!
    harness
        .app
        .world_mut()
        .resource_mut::<A11yPreferencesRes>()
        .0
        .reduced_motion = true;
    harness.tick(4);
    assert!((cursor_alpha(&mut harness.app) - 1.0).abs() < 1e-3);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle
    );

    // Re-enable full motion, unfocus input, mount visible 1 Hz SegmentDisplay clock -> 500 ms wake!
    harness
        .app
        .world_mut()
        .resource_mut::<A11yPreferencesRes>()
        .0
        .reduced_motion = false;
    harness
        .app
        .world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = None;
    let clock = harness.spawn(SegmentDisplay::clock(9, 41));
    harness.tick(5);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::LowRateTimer { next_wake_ms: 500 }
    );
    harness
        .app
        .world_mut()
        .get_mut::<SegmentClockBlink>(clock)
        .unwrap()
        .phase_secs = 0.0;
    harness
        .app
        .world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(500));
    harness.app.world_mut().run_schedule(Update);
    let dimmed = harness
        .app
        .world()
        .get::<SegmentDisplaySurface>(clock)
        .unwrap()
        .spec
        .colon_alpha;
    assert!(
        dimmed < 0.25,
        "Clock colon must toggle cleanly on a single 500 ms wakeup (got {dimmed})"
    );
}

#[test]
fn see_through_backdrop_wakes_only_when_visible_and_skips_ui_only_mutations() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(VutAppThrottler::event_driven());
    *harness.app.world_mut().resource_mut::<ActiveTheme>() =
        ActiveTheme::new(presets::frosted_dark());
    configure_window(harness.app.world_mut(), 1280.0, 720.0, 1.0);

    let glass_panel = harness.spawn(Surface::glass(2).w(300.0).h(180.0));
    let ui_label = harness.spawn(BodyText::new("Overlay"));
    let scene_actor = harness
        .app
        .world_mut()
        .spawn((Transform::default(), GlobalTransform::default()))
        .id();
    harness.tick(5);

    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle
    );
    let gen_settled = harness
        .app
        .world()
        .resource::<BackdropActivity>()
        .generation();

    // 1. UI-only text/node mutation MUST NOT bump BackdropActivity::generation (zero Kawase re-blur).
    harness.app.world_mut().get_mut::<Text>(ui_label).unwrap().0 = String::from("Updated UI");
    harness
        .app
        .world_mut()
        .get_mut::<Node>(ui_label)
        .unwrap()
        .left = Val::Px(12.0);
    harness.tick(2);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<BackdropActivity>()
            .generation(),
        gen_settled,
        "UI-only mutations must leave cached backdrop blur pyramid untouched"
    );

    // 2. Underlying non-UI scene entity moves while frosted glass is visible -> bumps gen & wakes!
    *harness
        .app
        .world_mut()
        .get_mut::<GlobalTransform>(scene_actor)
        .unwrap() = GlobalTransform::from_xyz(15.0, 0.0, 0.0);
    harness.tick(1);
    let gen_after_scene = harness
        .app
        .world()
        .resource::<BackdropActivity>()
        .generation();
    assert!(
        gen_after_scene > gen_settled,
        "Moving a non-UI 2D/3D entity must bump BackdropActivity::generation"
    );
    let r0 = harness
        .app
        .world()
        .resource::<VutAppThrottler>()
        .last_reason();
    harness.tick(1);
    let r1 = harness
        .app
        .world()
        .resource::<VutAppThrottler>()
        .last_reason();
    assert!(
        r0 == RedrawReason::SeeThroughBackdrop || r1 == RedrawReason::SeeThroughBackdrop,
        "Visible glass over a redrawn backdrop must wake with SeeThroughBackdrop, got ({r0:?}, {r1:?})"
    );
    harness.tick(4);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle
    );

    // 3. Hide glass panel -> underlying backdrop redraw MUST NOT wake UI!
    harness
        .app
        .world_mut()
        .get_mut::<Node>(glass_panel)
        .unwrap()
        .display = Display::None;
    harness.tick(3);
    harness
        .app
        .world_mut()
        .resource_mut::<BackdropActivity>()
        .mark_dirty();
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle,
        "Hidden glass surface must not trigger redraws when backdrop changes"
    );

    // 4. Show glass panel, enforce OpaqueFallback -> backdrop redraw stays Idle!
    harness
        .app
        .world_mut()
        .get_mut::<Node>(glass_panel)
        .unwrap()
        .display = Display::Flex;
    harness
        .app
        .world_mut()
        .resource_mut::<GlassConfig>()
        .quality = GlassQuality::OpaqueFallback;
    harness.tick(4);
    harness
        .app
        .world_mut()
        .resource_mut::<BackdropActivity>()
        .mark_dirty();
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle,
        "OpaqueFallback glass must not wake on backdrop updates"
    );

    // 5. Explicit `.see_through()` translucent viewport wakes on backdrop redraw, unless reduced_transparency.
    let _cutout = harness.spawn(Row::new().w(200.0).h(120.0).see_through());
    harness.tick(3);
    harness
        .app
        .world_mut()
        .resource_mut::<BackdropActivity>()
        .mark_dirty();
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::SeeThroughBackdrop
    );
    harness.tick(4);
    harness
        .app
        .world_mut()
        .resource_mut::<A11yPreferencesRes>()
        .0
        .reduced_transparency = true;
    harness.tick(4);
    harness
        .app
        .world_mut()
        .resource_mut::<BackdropActivity>()
        .mark_dirty();
    harness.tick(1);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutAppThrottler>()
            .last_reason(),
        RedrawReason::Idle
    );
}
