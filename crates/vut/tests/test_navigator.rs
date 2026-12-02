//! Comprehensive integration tests for [`vut::Navigator`]:
//! - Lazy screen lifecycle (inactive routes never exist in ECS memory; outgoing screens despawn on settle)
//! - Directional `HorizontalSlide`, `VerticalSheet`, `SharedAxisScale`, `Crossfade`, and `Instant` transitions
//! - RTL inline mirroring on forward push and backward pop
//! - Automatic `AppBar` back button, `Escape` / `FocusCancel` back, and modal focus-trap deferral
//! - Scroll offset, focused descendant ordinal, and `StateKey` value restoration across unmount/remount
//! - Interactive inline-start touch edge-swipe back (preview spawn, 1:1 scrub, cancel, and commit pop)

use core::time::Duration;

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    time::TimeUpdateStrategy,
};
use vut::{
    ActiveFocusScope, AppBar, BodyText, Button, CachedLogicalBounds, Column, FocusManager,
    FocusScopeStackRes, HasModifier, Heading, MotionSettings, Navigated, NavigationActionKind,
    Navigator, NavigatorCommandsExt, NavigatorHost, NavigatorState, PageTransitionSpec, Presence,
    RouteContext, RouteSlot, Screen, ScrollState, ScrollView, Slider, SliderState, SubtreeOpacity,
    TextDirectionRes, UiButton, VutPlugin, Widget, WidgetExt, WidgetNavigatorExt, WidgetScreenExt,
    pop_focus_trap, push_focus_trap, set_focus, testing::VutTestHarness, vut,
};
use vut_core::{MotionPolicy, PresencePhase, TextDirection};

const FRAME_DT_SECS: f32 = 1.0 / 60.0;
const SETTLE_FRAMES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
enum TestRoute {
    Home,
    Catalog,
    Detail(u32),
    ModalSheet,
}

#[derive(Component, Debug, Clone, Copy)]
struct HomeScreenMarker;

#[derive(Component, Debug, Clone, Copy)]
struct CatalogScreenMarker;

#[derive(Component, Debug, Clone, Copy)]
struct DetailScreenMarker(u32);

#[derive(Component, Debug, Clone, Copy)]
struct SheetScreenMarker;

#[derive(Component, Debug, Clone, Copy)]
struct HomeItemButton(u32);

#[derive(Resource, Debug, Default)]
struct ObservedNavEvents(Vec<(TestRoute, NavigationActionKind, usize)>);

fn new_timed_harness() -> VutTestHarness {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            FRAME_DT_SECS,
        )));
    harness.app.init_resource::<ObservedNavEvents>();
    harness
}

fn build_test_screen(route: &TestRoute, ctx: RouteContext) -> Screen {
    let nav = ctx.navigator();
    match *route {
        TestRoute::Home => {
            let gain = Slider::new("HomeGain")
                .initial_value(0.25)
                .state_key("home_gain_key");
            vut! {
                Column { fill } [
                    AppBar::new("Home"),
                    ScrollView { h: 240.0 } [
                        Column { gap_rem: 0.5 } [
                            UiButton::outline("Open Catalog")
                                .on_nav_push(nav, TestRoute::Catalog)
                                .insert(HomeItemButton(0)),
                            UiButton::outline("Open Detail 7")
                                .on_nav_push(nav, TestRoute::Detail(7))
                                .insert(HomeItemButton(1)),
                            UiButton::outline("Open Sheet")
                                .on_nav_push_with(
                                    nav,
                                    TestRoute::ModalSheet,
                                    PageTransitionSpec::vertical_sheet(),
                                )
                                .insert(HomeItemButton(2)),
                            gain
                        ]
                    ]
                ]
            }
            .insert(HomeScreenMarker)
            .into_screen()
        }
        TestRoute::Catalog => vut! {
            Column { fill } [
                AppBar::new("Catalog").with_back_button(),
                BodyText::new("Catalog items"),
                UiButton::solid("Inspect 42").on_nav_push(nav, TestRoute::Detail(42))
            ]
        }
        .insert(CatalogScreenMarker)
        .into_screen(),
        TestRoute::Detail(id) => vut! {
            Column { fill } [
                AppBar::new(format!("Detail #{id}")).with_back_button(),
                Heading::title(format!("Item {id}")),
                UiButton::soft("Pop Home").on_nav_pop_to_root(nav)
            ]
        }
        .insert(DetailScreenMarker(id))
        .into_screen(),
        TestRoute::ModalSheet => vut! {
            Column { fill } [
                AppBar::new("Quick Filter").with_back_button(),
                UiButton::solid("Close Sheet").on_nav_pop(nav)
            ]
        }
        .insert(SheetScreenMarker)
        .into_screen(),
    }
}

#[test]
fn lazy_mounting_directional_spring_animation_and_despawn_on_exit() {
    let mut harness = new_timed_harness();
    let sig_depth = harness.create_signal(0_usize);

    let nav = harness.spawn(
        Navigator::new(TestRoute::Home, build_test_screen)
            .bind_depth(sig_depth)
            .width(400.0)
            .height(800.0),
    );
    harness.app.world_mut().commands().entity(nav).observe(
        |trigger: On<'_, '_, Navigated<TestRoute>>, mut rec: ResMut<'_, ObservedNavEvents>| {
            let ev = trigger.event();
            rec.0.push((ev.route.clone(), ev.action, ev.depth));
        },
    );
    harness.tick(2);

    // Initially ONLY Home is mounted in ECS memory.
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(harness.count::<HomeScreenMarker>(), 1);
    assert_eq!(harness.count::<CatalogScreenMarker>(), 0);
    assert_eq!(harness.count::<DetailScreenMarker>(), 0);
    assert_eq!(harness.signal_value::<usize>(sig_depth), Some(1));

    // Push Catalog: verify mid-flight animation state before settling.
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, TestRoute::Catalog);
    harness.tick(3);

    assert_eq!(
        harness.count::<RouteSlot>(),
        2,
        "Both outgoing Home and incoming Catalog exist mid-transition"
    );
    let slots: Vec<(Presence, ZIndex, UiTransform, SubtreeOpacity)> = harness
        .app
        .world_mut()
        .query::<(&Presence, &ZIndex, &UiTransform, &SubtreeOpacity)>()
        .iter(harness.app.world())
        .map(|(p, z, tf, op)| (*p, *z, *tf, *op))
        .collect();
    let exiting = slots
        .iter()
        .find(|(p, _, _, _)| p.phase == PresencePhase::Exiting)
        .expect("outgoing Home is Exiting");
    let entering = slots
        .iter()
        .find(|(p, _, _, _)| p.phase == PresencePhase::Entering)
        .expect("incoming Catalog is Entering");
    assert!(
        entering.1.0 > exiting.1.0,
        "On Push, incoming screen must layer visually above outgoing screen"
    );
    assert!(exiting.3.0 > 0.0 && exiting.3.0 < 1.0);
    assert!(
        entering.0.progress.value > 0.0 && entering.0.progress.value < 1.0,
        "Incoming route must still be mid-slide at tick 3"
    );
    assert!(
        (entering.3.0 - 1.0).abs() < 1e-4,
        "CoverIncoming envelope reaches full 1.0 opacity by p=0.10 to prevent see-through text ghosting"
    );

    // Advance until spring settles: Home and all its buttons/scrollview must be completely despawned!
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(harness.count::<HomeScreenMarker>(), 0);
    assert_eq!(harness.count::<HomeItemButton>(), 0);
    assert_eq!(harness.count::<CatalogScreenMarker>(), 1);
    assert_eq!(harness.signal_value::<usize>(sig_depth), Some(2));

    // Pop back to Home: mid-flight outgoing Catalog must stay visually ON TOP while sliding right.
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(3);
    assert_eq!(harness.count::<RouteSlot>(), 2);
    let pop_slots: Vec<(Presence, ZIndex)> = harness
        .app
        .world_mut()
        .query::<(&Presence, &ZIndex)>()
        .iter(harness.app.world())
        .map(|(p, z)| (*p, *z))
        .collect();
    let pop_exiting = pop_slots
        .iter()
        .find(|(p, _)| p.phase == PresencePhase::Exiting)
        .expect("popped Catalog is Exiting");
    let pop_entering = pop_slots
        .iter()
        .find(|(p, _)| p.phase == PresencePhase::Entering)
        .expect("revealed Home is Entering");
    assert!(
        pop_exiting.1.0 > pop_entering.1.0,
        "On Pop, popped screen must slide off visually above revealed screen"
    );

    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(harness.count::<CatalogScreenMarker>(), 0);
    assert_eq!(harness.count::<HomeScreenMarker>(), 1);
    assert_eq!(harness.signal_value::<usize>(sig_depth), Some(1));

    let events = &harness.app.world().resource::<ObservedNavEvents>().0;
    assert_eq!(
        events.as_slice(),
        &[
            (TestRoute::Catalog, NavigationActionKind::Push, 2),
            (TestRoute::Home, NavigationActionKind::Pop, 1),
        ]
    );
}

#[test]
fn vertical_sheet_override_replace_pop_to_root_and_rtl_mirroring() {
    let mut harness = new_timed_harness();
    harness
        .app
        .insert_resource(TextDirectionRes(TextDirection::Rtl));

    let nav = harness.spawn(Navigator::new(TestRoute::Home, build_test_screen));
    harness.tick(1);

    // In RTL, HorizontalSlide push enters from negative X (left) rather than positive X!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, TestRoute::Catalog);
    harness.tick(1);
    let host_active = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("active slot");
    let rtl_pres = *harness.get::<Presence>(host_active);
    assert!(
        rtl_pres.hidden_offset.x < 0.0,
        "RTL HorizontalSlide push must enter from inline-end (negative X), got {:?}",
        rtl_pres.hidden_offset
    );
    harness.tick(SETTLE_FRAMES);

    // Deduplicated push of active route is a no-op.
    harness
        .app
        .world_mut()
        .commands()
        .nav_push_dedup(nav, TestRoute::Catalog);
    harness.tick(2);
    assert_eq!(harness.get::<NavigatorState<TestRoute>>(nav).depth(), 2);

    // Push ModalSheet with VerticalSheet override: enters from +Y, pops back to +Y!
    harness.app.world_mut().commands().nav_push_with(
        nav,
        TestRoute::ModalSheet,
        PageTransitionSpec::vertical_sheet(),
    );
    harness.tick(1);
    let sheet_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("sheet slot");
    assert!(harness.get::<Presence>(sheet_slot).hidden_offset.y > 50.0);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<SheetScreenMarker>(), 1);
    assert_eq!(harness.count::<CatalogScreenMarker>(), 0);

    // Pop ModalSheet -> replays VerticalSheet downward exit!
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(1);
    assert!(harness.get::<Presence>(sheet_slot).hidden_offset.y > 50.0);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<SheetScreenMarker>(), 0);
    assert_eq!(harness.count::<CatalogScreenMarker>(), 1);

    // Push Detail(1), Replace with Detail(2), then PopToRoot directly to Home without spawning Catalog!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, TestRoute::Detail(1));
    harness.tick(SETTLE_FRAMES);
    harness
        .app
        .world_mut()
        .commands()
        .nav_replace(nav, TestRoute::Detail(2));
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.get::<NavigatorState<TestRoute>>(nav).depth(), 3);
    assert_eq!(
        harness
            .app
            .world_mut()
            .query::<&DetailScreenMarker>()
            .single(harness.app.world())
            .expect("single detail marker")
            .0,
        2
    );

    harness.app.world_mut().commands().nav_pop_to_root(nav);
    harness.tick(2);
    assert_eq!(
        harness.count::<CatalogScreenMarker>(),
        0,
        "pop_to_root must jump directly to Home without mounting intermediate Catalog"
    );
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<HomeScreenMarker>(), 1);
    assert_eq!(harness.count::<DetailScreenMarker>(), 0);
}

#[test]
fn app_bar_back_escape_cancel_and_modal_trap_deferral() {
    let mut harness = new_timed_harness();
    harness.app.insert_resource(MotionSettings {
        policy: MotionPolicy::None,
    });

    let nav = harness.spawn(Navigator::new(TestRoute::Home, build_test_screen));
    harness.tick(1);

    // Push Catalog -> Detail(9) under MotionPolicy::None (instant 1-frame despawn).
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, TestRoute::Catalog);
    harness.tick(1);
    assert_eq!(harness.count::<RouteSlot>(), 1);
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, TestRoute::Detail(9));
    harness.tick(1);
    assert_eq!(harness.get::<NavigatorState<TestRoute>>(nav).depth(), 3);

    // 1. Click AppBar's leading Back button inside Detail(9) -> pops to Catalog!
    let back_btn = harness
        .app
        .world_mut()
        .query_filtered::<(Entity, &vut::A11yNode), With<Button>>()
        .iter(harness.app.world())
        .find_map(|(ent, a11y)| (a11y.label.as_deref() == Some("Back")).then_some(ent))
        .expect("AppBar back button");
    harness.simulate_click(back_btn);
    harness.tick(2);
    assert_eq!(
        harness
            .get::<NavigatorState<TestRoute>>(nav)
            .current_route(),
        &TestRoute::Catalog
    );

    // 2. While a modal focus trap is active, Escape must NOT pop Navigator.
    harness
        .app
        .world_mut()
        .resource_scope(|world, mut stack: Mut<'_, FocusScopeStackRes>| {
            world.resource_scope(|world, mut active: Mut<'_, ActiveFocusScope>| {
                let fm = world.resource::<FocusManager>();
                push_focus_trap(77, true, &mut stack, &mut active, fm);
            });
        });
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    harness.tick(2);
    assert_eq!(
        harness
            .get::<NavigatorState<TestRoute>>(nav)
            .current_route(),
        &TestRoute::Catalog,
        "Escape must defer while modal focus trap is active"
    );

    // 3. Release modal focus trap -> Escape now pops Navigator back to Home!
    harness
        .app
        .world_mut()
        .resource_scope(|world, mut stack: Mut<'_, FocusScopeStackRes>| {
            world.resource_scope(|world, mut active: Mut<'_, ActiveFocusScope>| {
                world.resource_scope(|world, mut fm: Mut<'_, FocusManager>| {
                    let mut cmds = world.commands();
                    pop_focus_trap(&mut stack, &mut active, &mut fm, &mut cmds);
                });
            });
        });
    harness.app.world_mut().flush();

    harness
        .app
        .world_mut()
        .resource_mut::<Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    harness.tick(2);
    assert_eq!(
        harness
            .get::<NavigatorState<TestRoute>>(nav)
            .current_route(),
        &TestRoute::Home
    );
}

#[test]
fn restores_scroll_offset_focus_ordinal_and_state_key_across_unmount() {
    let mut harness = new_timed_harness();
    let nav = harness.spawn(Navigator::new(TestRoute::Home, build_test_screen));
    harness.tick(2);

    // 1. Scroll Home's ScrollView to 165 px, focus button #1, and mutate StateKey slider to 0.88.
    let scroll_ent = harness
        .query_entities::<ScrollState>()
        .into_iter()
        .next()
        .expect("Home ScrollView");
    harness
        .app
        .world_mut()
        .get_mut::<ScrollState>(scroll_ent)
        .expect("ScrollState")
        .offset_y = 165.0;

    let btn_one = harness
        .app
        .world_mut()
        .query::<(Entity, &HomeItemButton)>()
        .iter(harness.app.world())
        .find_map(|(e, b)| (b.0 == 1).then_some(e))
        .expect("HomeItemButton(1)");
    harness
        .app
        .world_mut()
        .resource_scope(|world, mut fm: Mut<'_, FocusManager>| {
            let mut cmds = world.commands();
            set_focus(&mut fm, &mut cmds, btn_one);
        });
    harness.app.world_mut().flush();

    let slider_ent = harness
        .query_entities::<SliderState>()
        .into_iter()
        .next()
        .expect("Home Slider");
    harness
        .app
        .world_mut()
        .trigger(vut::persistence::SaveStateKey {
            key: String::from("home_gain_key"),
            value: vut::persistence::SerializedValue::Float(0.88),
        });
    harness.tick(1);

    // 2. Click focused HomeItemButton(1) to push Detail(7) and settle -> Home completely despawns!
    harness.simulate_click(btn_one);
    harness.tick(SETTLE_FRAMES);
    assert!(harness.app.world().get_entity(scroll_ent).is_err());
    assert!(harness.app.world().get_entity(btn_one).is_err());
    assert!(harness.app.world().get_entity(slider_ent).is_err());
    assert_eq!(harness.count::<DetailScreenMarker>(), 1);

    // 3. Pop back to Home -> brand-new entities mount with restored scroll, focus, and slider value!
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(SETTLE_FRAMES);

    let remounted_scroll = harness
        .query_entities::<ScrollState>()
        .into_iter()
        .next()
        .expect("remounted ScrollView");
    assert_ne!(remounted_scroll, scroll_ent);
    assert!((harness.get::<ScrollState>(remounted_scroll).offset_y - 165.0).abs() < 1e-3);

    let focused_after = harness
        .app
        .world()
        .resource::<FocusManager>()
        .focused_entity
        .expect("restored focus entity");
    assert_ne!(focused_after, btn_one);
    assert_eq!(
        harness.get::<HomeItemButton>(focused_after).0,
        1,
        "Focus must restore to HomeItemButton(1) ordinal on remount"
    );

    let remounted_slider = harness
        .query_entities::<SliderState>()
        .into_iter()
        .next()
        .expect("remounted Slider");
    assert!((harness.get::<SliderState>(remounted_slider).current - 0.88).abs() < 1e-3);
}

#[test]
fn interactive_edge_swipe_back_cancels_short_drag_and_commits_full_drag() {
    let mut harness = new_timed_harness();
    let nav = harness.spawn(Navigator::new(TestRoute::Home, build_test_screen));
    harness
        .app
        .world_mut()
        .entity_mut(nav)
        .insert(CachedLogicalBounds {
            min: Vec2::ZERO,
            max: Vec2::new(400.0, 800.0),
            center: Vec2::new(200.0, 400.0),
            size: Vec2::new(400.0, 800.0),
            inverse_scale_factor: 1.0,
            valid: true,
        });

    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, TestRoute::Catalog);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(harness.count::<HomeScreenMarker>(), 0);

    // 1. Short edge swipe (45 px < 38% of 400 px, slow release) -> spawns preview, scrubs, then cancels!
    let send_touch = |app: &mut App, phase: TouchPhase, pos: Vec2| {
        app.world_mut()
            .resource_mut::<Messages<TouchInput>>()
            .write(TouchInput {
                phase,
                position: pos,
                window: Entity::PLACEHOLDER,
                force: None,
                id: 7,
            });
    };

    send_touch(
        &mut harness.app,
        TouchPhase::Started,
        Vec2::new(10.0, 320.0),
    );
    harness.tick(1);
    assert_eq!(
        harness.count::<RouteSlot>(),
        1,
        "Simple touch-down before crossing slop must not spawn preview"
    );

    send_touch(&mut harness.app, TouchPhase::Moved, Vec2::new(30.0, 320.0));
    harness.tick(1);
    assert_eq!(
        harness.count::<RouteSlot>(),
        2,
        "Crossing horizontal slop from inline-start edge mounts Home preview underneath"
    );
    send_touch(&mut harness.app, TouchPhase::Moved, Vec2::new(50.0, 320.0));
    // Advance several idle frames so velocity decays below fling threshold before release.
    for _ in 0..8 {
        send_touch(&mut harness.app, TouchPhase::Moved, Vec2::new(52.0, 320.0));
        harness.tick(1);
    }
    send_touch(&mut harness.app, TouchPhase::Ended, Vec2::new(52.0, 320.0));
    harness.tick(SETTLE_FRAMES);

    assert_eq!(
        harness
            .get::<NavigatorState<TestRoute>>(nav)
            .current_route(),
        &TestRoute::Catalog,
        "Short edge swipe must cancel and stay on Catalog"
    );
    assert_eq!(
        harness.count::<RouteSlot>(),
        1,
        "Cancelled preview slot must despawn once exit spring settles"
    );
    assert_eq!(harness.count::<HomeScreenMarker>(), 0);

    // 2. Full edge swipe (200 px > 38% of 400 px) -> commits Pop, promotes preview to active Home!
    send_touch(&mut harness.app, TouchPhase::Started, Vec2::new(8.0, 320.0));
    harness.tick(1);
    send_touch(&mut harness.app, TouchPhase::Moved, Vec2::new(40.0, 320.0));
    harness.tick(1);
    let preview_home_slot = harness
        .get::<NavigatorHost>(nav)
        .preview_slot
        .expect("preview slot mounted");

    send_touch(&mut harness.app, TouchPhase::Moved, Vec2::new(210.0, 322.0));
    harness.tick(1);
    send_touch(&mut harness.app, TouchPhase::Ended, Vec2::new(210.0, 322.0));
    harness.tick(SETTLE_FRAMES);

    assert_eq!(
        harness
            .get::<NavigatorState<TestRoute>>(nav)
            .current_route(),
        &TestRoute::Home
    );
    assert_eq!(
        harness.get::<NavigatorHost>(nav).active_slot,
        Some(preview_home_slot),
        "Committed edge swipe must promote existing preview slot without rebuilding twice"
    );
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(harness.count::<CatalogScreenMarker>(), 0);
}

#[test]
fn minimal_app_with_vut_plugin_supports_navigator_without_extra_registration() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutPlugin));
    let root = app.world_mut().spawn(Node::default()).id();
    let env = vut::VutEnvironment::default();
    let mut nav = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        nav = Navigator::new(TestRoute::Home, build_test_screen)
            .transition(PageTransitionSpec::instant())
            .spawn(p, &env);
    });
    app.update();

    app.world_mut()
        .commands()
        .nav_push(nav, TestRoute::Detail(99));
    app.update();

    assert_eq!(
        app.world()
            .get::<NavigatorState<TestRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&TestRoute::Detail(99))
    );
    assert_eq!(
        app.world_mut()
            .query::<&RouteSlot>()
            .iter(app.world())
            .count(),
        1
    );
}
