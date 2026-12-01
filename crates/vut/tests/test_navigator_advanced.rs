//! Advanced integration tests for [`vut::Navigator`] and [`vut::SplitNavigator`].
//!
//! Covers:
//! 1. Nested `Navigator`s (`AppBar` back isolation, `Escape` inner-before-outer bubbling, deepest-ancestor edge-swipe tie-breaking)
//! 2. Adaptive `SplitNavigator` live `Stacked <-> SideBySide` resize handoff, lazy Master unmount, and scroll preservation
//! 3. Multi-tab `Navigator::with_tabs` + `NavigationBar` `bind_tab` two-way sync + `NavigationItemReselected` pop-to-root
//! 4. Unsaved-changes `NavigationPopGuard` (`guard_pop_signal`, `NavigationPopBlocked`, `HapticEvent::Warning`, `nav_pop_force`)
//! 5. Forward/redo stack (`nav_forward`, `MouseButton::Back`/`Forward`, `Alt+ArrowLeft`/`ArrowRight`) with scroll restoration
//! 6. Ambient `VutEnvironment` `RouteContext` (`env.get::<RouteContext>()`) without prop-drilling + nested shadowing
//! 7. `AccessKit` screen-title polite announcements (`A11yAnnouncer`), `A11yNodeFlags::HIDDEN` on exiting slots, and `RouteCodec` `Navigator::from_stack` deep-link hydration

use core::time::Duration;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput},
        mouse::MouseButtonInput,
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    time::TimeUpdateStrategy,
};
use vut::{
    A11yNode, AppBar, BodyText, Column, HapticRequest, HasModifier, Heading, IconGlyph, NavItem,
    NavigationBar, NavigationItemReselected, NavigationPopBlocked, Navigator, NavigatorCommandsExt,
    NavigatorState, Presence, RouteCodec, RouteContext, RouteSlot, RouteStack, ScrollState,
    ScrollView, SignalCommandsExt, SplitLayoutMode, SplitModeChanged, SplitNavigator, UiButton,
    ViewportMetricsRes, VutEnvironment, Widget, WidgetExt, WidgetNavigatorExt, WidgetScreenExt,
    testing::VutTestHarness, vut,
};
use vut_core::{HapticEvent, PresencePhase, ViewportMetrics};

const FRAME_DT_SECS: f32 = 1.0 / 60.0;
const SETTLE_FRAMES: usize = 50;

fn new_timed_harness() -> VutTestHarness {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            FRAME_DT_SECS,
        )));
    harness
}

fn tap_escape(harness: &mut VutTestHarness) {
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
}

fn click_mouse_nav(harness: &mut VutTestHarness, button: MouseButton) {
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<MouseButtonInput>>()
        .write(MouseButtonInput {
            button,
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
        });
    harness.tick(1);
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<MouseButtonInput>>()
        .write(MouseButtonInput {
            button,
            state: ButtonState::Released,
            window: Entity::PLACEHOLDER,
        });
}

fn emit_touch(harness: &mut VutTestHarness, id: u64, phase: TouchPhase, position: Vec2) {
    harness.app.world_mut().write_message(TouchInput {
        phase,
        position,
        window: Entity::PLACEHOLDER,
        force: None,
        id,
    });
}

fn seed_bounds(harness: &mut VutTestHarness, ent: Entity, min: Vec2, size: Vec2) {
    harness
        .app
        .world_mut()
        .entity_mut(ent)
        .insert(vut::CachedLogicalBounds {
            min,
            max: min + size,
            center: min + size * 0.5,
            size,
            inverse_scale_factor: 1.0,
            valid: true,
        });
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OuterRoute {
    ShellHome,
    WorkspaceHost,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InnerRoute {
    Overview,
    InspectorStep(u32),
}

#[derive(Component, Debug, Clone, Copy)]
struct OuterHomeMarker;

#[derive(Component, Debug, Clone, Copy)]
struct InnerOverviewMarker;

#[derive(Component, Debug, Clone, Copy)]
struct InnerStepMarker;

#[derive(Component, Debug, Clone, Copy)]
struct InnerNavMarker;

#[derive(Component, Debug, Clone, Copy)]
struct OuterAppBarMarker;

#[derive(Component, Debug, Clone, Copy)]
struct InnerAppBarMarker;

#[test]
fn nested_navigators_app_bar_escape_and_edge_swipe_prefer_deepest_inner_navigator() {
    let mut harness = new_timed_harness();

    let outer_nav = harness.spawn(
        Navigator::new(OuterRoute::ShellHome, |route, outer_ctx| {
            let outer = outer_ctx.navigator();
            match *route {
                OuterRoute::ShellHome => vut! {
                    Column { fill } [
                        AppBar::new("Outer Shell"),
                        UiButton::solid("Enter Workspace").on_nav_push(outer, OuterRoute::WorkspaceHost)
                    ]
                }
                .insert(OuterHomeMarker)
                .into_screen(),
                OuterRoute::WorkspaceHost => {
                    let inner = Navigator::new(InnerRoute::Overview, |in_route, in_ctx| {
                        let inner_nav = in_ctx.navigator();
                        match *in_route {
                            InnerRoute::Overview => vut! {
                                Column { fill } [
                                    Heading::title("Inner Overview"),
                                    UiButton::solid("Step 1").on_nav_push(inner_nav, InnerRoute::InspectorStep(1))
                                ]
                            }
                            .insert(InnerOverviewMarker)
                            .into_screen(),
                            InnerRoute::InspectorStep(step) => {
                                let bar = AppBar::new(format!("Inner Step {step}"))
                                    .with_back_button()
                                    .insert(InnerAppBarMarker);
                                vut! {
                                    Column { fill } [
                                        bar,
                                        UiButton::soft("Next").on_nav_push(inner_nav, InnerRoute::InspectorStep(step + 1))
                                    ]
                                }
                                .insert(InnerStepMarker)
                                .into_screen()
                            }
                        }
                    })
                    .width(400.0)
                    .height(700.0)
                    .insert(InnerNavMarker);

                    let outer_bar = AppBar::new("Workspace Host")
                        .with_back_button()
                        .insert(OuterAppBarMarker);
                    vut! {
                        Column { fill } [
                            outer_bar,
                            inner
                        ]
                    }
                    .into_screen()
                }
            }
        })
        .width(400.0)
        .height(800.0),
    );
    harness.tick(2);

    // Push Outer -> WorkspaceHost, then push Inner -> Step(1) -> Step(2).
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(outer_nav, OuterRoute::WorkspaceHost);
    harness.tick(SETTLE_FRAMES);

    let inner_nav = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<InnerNavMarker>>()
        .single(harness.app.world())
        .expect("Inner navigator mounted");

    harness
        .app
        .world_mut()
        .commands()
        .nav_push(inner_nav, InnerRoute::InspectorStep(1));
    harness.tick(SETTLE_FRAMES);
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(inner_nav, InnerRoute::InspectorStep(2));
    harness.tick(SETTLE_FRAMES);

    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<InnerRoute>>(inner_nav)
            .map(NavigatorState::depth),
        Some(3)
    );

    // 1. AppBar back on InnerAppBar pops ONLY inner_nav (depth 3 -> 2); outer_nav stays at depth 2!
    let inner_bar_ent = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<InnerAppBarMarker>>()
        .single(harness.app.world())
        .expect("Inner AppBar entity");
    harness
        .app
        .world_mut()
        .write_message(vut::AppBarBackPressed {
            app_bar: inner_bar_ent,
        });
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<InnerRoute>>(inner_nav)
            .map(NavigatorState::current_route),
        Some(&InnerRoute::InspectorStep(1))
    );
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<OuterRoute>>(outer_nav)
            .map(NavigatorState::depth),
        Some(2)
    );

    // 2. Overlapping inline-start touch edge-swipe picks deepest (`inner_nav`) instead of `outer_nav`!
    for (ent, h) in [(outer_nav, 800.0_f32), (inner_nav, 700.0_f32)] {
        seed_bounds(&mut harness, ent, Vec2::ZERO, Vec2::new(400.0, h));
    }
    emit_touch(
        &mut harness,
        77,
        TouchPhase::Started,
        Vec2::new(10.0, 300.0),
    );
    harness.tick(1);
    emit_touch(&mut harness, 77, TouchPhase::Moved, Vec2::new(240.0, 302.0));
    harness.tick(2);
    emit_touch(&mut harness, 77, TouchPhase::Ended, Vec2::new(260.0, 302.0));
    harness.tick(SETTLE_FRAMES);

    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<InnerRoute>>(inner_nav)
            .map(NavigatorState::current_route),
        Some(&InnerRoute::Overview),
        "Edge-swipe popped the inner nested navigator first"
    );
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<OuterRoute>>(outer_nav)
            .map(NavigatorState::current_route),
        Some(&OuterRoute::WorkspaceHost),
        "Outer navigator remained untouched while inner navigator handled the edge-swipe"
    );

    // 3. Now inner_nav is at root (`can_pop == false`), so pressing Escape bubbles up and pops outer_nav!
    tap_escape(&mut harness);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<OuterRoute>>(outer_nav)
            .map(NavigatorState::current_route),
        Some(&OuterRoute::ShellHome)
    );
    assert_eq!(harness.count::<InnerNavMarker>(), 0);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MailRoute {
    Inbox,
    Thread(u32),
    Attachment(u32),
}

#[derive(Component, Debug, Clone, Copy)]
struct MailMasterMarker;

#[derive(Component, Debug, Clone, Copy)]
struct MailDetailMarker {
    id: u32,
    can_pop: bool,
}

#[derive(Resource, Debug, Default)]
struct ObservedSplitModes(Vec<SplitLayoutMode>);

#[test]
fn split_navigator_live_resize_handoff_master_lazy_unmount_and_scroll_preservation() {
    let mut harness = new_timed_harness();
    harness.app.init_resource::<ObservedSplitModes>();
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            390.0, 800.0, 1.0,
        )));

    let split_nav = harness.spawn(
        SplitNavigator::new(
            MailRoute::Inbox,
            |ctx| {
                let nav = ctx.navigator();
                vut! {
                    Column { fill } [
                        AppBar::new("Inbox"),
                        ScrollView { h: 240.0 } [
                            Column { gap_rem: 0.5 } [
                                UiButton::outline("Thread 1").on_nav_push_dedup(nav, MailRoute::Thread(1)),
                                UiButton::outline("Thread 2").on_nav_push_dedup(nav, MailRoute::Thread(2))
                            ]
                        ]
                    ]
                }
                .insert(MailMasterMarker)
                .into_screen()
            },
            |route, ctx| {
                let nav = ctx.navigator();
                match *route {
                    MailRoute::Inbox => vut! {
                        Column { fill } [
                            Heading::title("Select a Conversation")
                        ]
                    }
                    .into_screen(),
                    MailRoute::Thread(id) => vut! {
                        Column { fill } [
                            AppBar::new(format!("Thread #{id}")),
                            UiButton::soft("Open Attachment").on_nav_push(nav, MailRoute::Attachment(id))
                        ]
                    }
                    .insert(MailDetailMarker {
                        id,
                        can_pop: ctx.can_pop(),
                    })
                    .into_screen(),
                    MailRoute::Attachment(id) => vut! {
                        Column { fill } [
                            AppBar::new(format!("Attachment #{id}")).with_back_button()
                        ]
                    }
                    .insert(MailDetailMarker {
                        id: id + 100,
                        can_pop: ctx.can_pop(),
                    })
                    .into_screen(),
                }
            },
        )
        .breakpoint_px(720.0),
    );
    harness
        .app
        .world_mut()
        .commands()
        .entity(split_nav)
        .observe(
            |t: On<'_, '_, SplitModeChanged>, mut modes: ResMut<'_, ObservedSplitModes>| {
                modes.0.push(t.mode);
            },
        );
    harness.tick(3);

    // Narrow mobile (390 px): Stacked mode, 1 Master mounted.
    assert_eq!(harness.count::<MailMasterMarker>(), 1);
    assert_eq!(harness.count::<MailDetailMarker>(), 0);

    // Push Thread(1) on mobile: Master list unmounts, Thread(1) mounts with `can_pop == true`!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_nav, MailRoute::Thread(1));
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness.count::<MailMasterMarker>(),
        0,
        "Master list despawned on narrow mobile push"
    );
    let mobile_detail = harness
        .app
        .world_mut()
        .query::<&MailDetailMarker>()
        .single(harness.app.world())
        .copied()
        .expect("Mobile detail mounted");
    assert_eq!(mobile_detail.id, 1);
    assert!(mobile_detail.can_pop);

    // Resize window live to 1100 px desktop: SideBySide mounts Master alongside Thread(1) (`can_pop == false`)!
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            1100.0, 800.0, 1.0,
        )));
    harness.tick(3);

    assert_eq!(harness.count::<MailMasterMarker>(), 1);
    let desktop_detail = harness
        .app
        .world_mut()
        .query::<&MailDetailMarker>()
        .single(harness.app.world())
        .copied()
        .expect("Desktop detail mounted");
    assert_eq!(desktop_detail.id, 1);
    assert!(
        !desktop_detail.can_pop,
        "Top-level SideBySide detail hides redundant mobile Back button"
    );

    // Scroll Master pane on desktop to 145 px, then resize back to 390 px mobile -> Master saves scroll & despawns!
    for mut sc in harness
        .app
        .world_mut()
        .query::<&mut ScrollState>()
        .iter_mut(harness.app.world_mut())
    {
        sc.offset_y = 145.0;
    }
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            390.0, 800.0, 1.0,
        )));
    harness.tick(3);
    assert_eq!(harness.count::<MailMasterMarker>(), 0);
    assert_eq!(
        harness.app.world().resource::<ObservedSplitModes>().0,
        vec![SplitLayoutMode::SideBySide, SplitLayoutMode::Stacked]
    );

    // Pop Thread(1) on mobile -> returns to Inbox Master and restores scroll_offset_y == 145.0!
    harness.app.world_mut().commands().nav_pop(split_nav);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<MailMasterMarker>(), 1);
    let restored_scroll = harness
        .app
        .world_mut()
        .query::<&ScrollState>()
        .single(harness.app.world())
        .map_or(0.0, |s| s.offset_y);
    assert!((restored_scroll - 145.0).abs() < 1e-3);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TabRoute {
    FeedRoot,
    FeedPost(u32),
    SearchRoot,
    ProfileRoot,
}

#[test]
fn multi_tab_stacks_preserve_independent_depth_and_reselect_pops_to_root() {
    let mut harness = new_timed_harness();
    let sig_tab = harness.create_signal(0_usize);

    let bar = harness.spawn(
        NavigationBar::new(vec![
            NavItem::vector(IconGlyph::Layers, "Feed"),
            NavItem::vector(IconGlyph::Search, "Search"),
            NavItem::vector(IconGlyph::Check, "Profile"),
        ])
        .bind(sig_tab),
    );
    let nav = harness.spawn(
        Navigator::with_tabs(
            TabRoute::FeedRoot,
            [TabRoute::SearchRoot, TabRoute::ProfileRoot],
            |route, _ctx| match *route {
                TabRoute::FeedRoot => Heading::title("Feed Root").into_screen(),
                TabRoute::FeedPost(id) => Heading::title(format!("Post {id}")).into_screen(),
                TabRoute::SearchRoot => Heading::title("Search Root").into_screen(),
                TabRoute::ProfileRoot => Heading::title("Profile Root").into_screen(),
            },
        )
        .bind_tab(sig_tab),
    );
    harness.tick(2);

    // Push FeedPost(42) on Tab 0 -> depth == 2.
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, TabRoute::FeedPost(42));
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<TabRoute>>(nav)
            .map(NavigatorState::depth),
        Some(2)
    );

    // Switch to Tab 1 via bound signal -> SearchRoot mounted, only 1 RouteSlot in ECS!
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(sig_tab, 1_usize);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<TabRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&TabRoute::SearchRoot)
    );

    // Switch back to Tab 0 imperatively via `nav_select_tab(0)` -> FeedPost(42) preserved at depth 2!
    harness.app.world_mut().commands().nav_select_tab(nav, 0);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.signal_value::<usize>(sig_tab), Some(0));
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<TabRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&TabRoute::FeedPost(42))
    );

    // Re-tapping already-active Tab 0 on NavigationBar emits NavigationItemReselected -> pops Tab 0 to FeedRoot!
    harness
        .app
        .world_mut()
        .write_message(NavigationItemReselected {
            owner: bar,
            index: 0,
            bind: Some(sig_tab),
        });
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<TabRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&TabRoute::FeedRoot)
    );
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<TabRoute>>(nav)
            .map(NavigatorState::depth),
        Some(1)
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GuardRoute {
    Dashboard,
    UnsavedEditor,
}

#[derive(Resource, Debug, Default)]
struct BlockedCounter(usize);

#[test]
fn pop_guard_blocks_pop_escape_and_edge_swipe_emitting_warning_haptic_until_forced_or_cleared() {
    let mut harness = new_timed_harness();
    harness.app.init_resource::<BlockedCounter>();
    let sig_dirty = harness.create_signal(true);

    let nav = harness.spawn(
        Navigator::new(GuardRoute::Dashboard, move |route, _ctx| match *route {
            GuardRoute::Dashboard => Heading::title("Dashboard").into_screen(),
            GuardRoute::UnsavedEditor => vut! {
                Column { fill } [
                    AppBar::new("Editor").with_back_button(),
                    BodyText::new("Dirty form")
                ]
            }
            .guard_pop_signal(true, sig_dirty)
            .into_screen(),
        })
        .width(400.0)
        .height(800.0),
    );
    harness.app.world_mut().commands().entity(nav).observe(
        |_t: On<'_, '_, NavigationPopBlocked>, mut cnt: ResMut<'_, BlockedCounter>| {
            cnt.0 += 1;
        },
    );
    harness.tick(2);

    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, GuardRoute::UnsavedEditor);
    harness.tick(SETTLE_FRAMES);

    // 1. Normal nav_pop, Escape, and edge-swipe are all blocked!
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(2);
    tap_escape(&mut harness);
    harness.tick(2);

    emit_touch(&mut harness, 5, TouchPhase::Started, Vec2::new(8.0, 200.0));
    harness.tick(1);
    emit_touch(&mut harness, 5, TouchPhase::Moved, Vec2::new(120.0, 200.0));
    harness.tick(2);

    assert_eq!(harness.app.world().resource::<BlockedCounter>().0, 3);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<GuardRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&GuardRoute::UnsavedEditor)
    );
    let haptics: Vec<HapticRequest> = harness
        .app
        .world_mut()
        .resource_mut::<Messages<HapticRequest>>()
        .drain()
        .collect();
    assert!(
        haptics.iter().any(|h| h.0 == HapticEvent::Warning),
        "Blocked pop emitted HapticEvent::Warning"
    );

    // 2. `nav_pop_force` bypasses the guard when the user confirms discard!
    harness.app.world_mut().commands().nav_pop_force(nav);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<GuardRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&GuardRoute::Dashboard)
    );

    // 3. Re-enter via forward, clear `sig_dirty = false`, and verify standard `nav_pop` now succeeds!
    harness.app.world_mut().commands().nav_forward(nav);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<GuardRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&GuardRoute::UnsavedEditor)
    );
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(sig_dirty, false);
    harness.tick(2);
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<GuardRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&GuardRoute::Dashboard)
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DeepRoute {
    Home,
    Catalog,
    Item(u32),
}

impl RouteCodec for DeepRoute {
    fn to_route_segment(&self) -> String {
        match *self {
            Self::Home => String::from("root"),
            Self::Catalog => String::from("catalog"),
            Self::Item(id) => format!("item:{id}"),
        }
    }

    fn from_route_segment(segment: &str) -> Option<Self> {
        match segment {
            "root" => Some(Self::Home),
            "catalog" => Some(Self::Catalog),
            rest => rest
                .strip_prefix("item:")
                .and_then(|s| match s.parse::<u32>() {
                    Ok(id) => Some(Self::Item(id)),
                    Err(err) => {
                        tracing::debug!(segment, ?err, "Invalid item route id");
                        None
                    }
                }),
        }
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct AmbientCtxProbe(Option<RouteContext>);

#[derive(Debug)]
struct AmbientProbeWidget;

impl Widget for AmbientProbeWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let found = env.get::<RouteContext>().copied();
        parent.spawn((Node::default(), AmbientCtxProbe(found))).id()
    }
}

#[test]
fn forward_history_mouse_buttons_ambient_env_a11y_announcements_and_deep_link_hydration() {
    let mut harness = new_timed_harness();
    let sig_can_pop = harness.create_signal(false);
    let sig_can_fwd = harness.create_signal(false);

    let hydrated =
        RouteStack::<DeepRoute>::decode_uri_path("/root/catalog/item:77").expect("valid deep link");
    let nav = harness.spawn(
        Navigator::from_stack(hydrated, |route, _ctx| match *route {
            DeepRoute::Home => Heading::title("Home Screen").into_screen(),
            DeepRoute::Catalog => vut! {
                Column { fill } [
                    Heading::title("Catalog Screen"),
                    ScrollView { h: 200.0 } [
                        BodyText::new("Scrollable catalog")
                    ]
                ]
            }
            .into_screen(),
            DeepRoute::Item(id) => vut! {
                Column { fill } [
                    Heading::title(format!("Item {id} Screen")),
                    AmbientProbeWidget
                ]
            }
            .into_screen(),
        })
        .bind_can_pop(sig_can_pop)
        .bind_can_forward(sig_can_fwd),
    );
    harness.tick(2);

    // 1. Deep-link hydration mounted ONLY Item(77) (`1` RouteSlot, depth == 3, `can_pop == true`).
    assert_eq!(harness.count::<RouteSlot>(), 1);
    assert_eq!(harness.signal_value::<bool>(sig_can_pop), Some(true));
    assert_eq!(harness.signal_value::<bool>(sig_can_fwd), Some(false));

    // 2. Ambient `env.get::<RouteContext>()` injected automatically without prop-drilling!
    let probe = harness
        .app
        .world_mut()
        .query::<&AmbientCtxProbe>()
        .single(harness.app.world())
        .copied()
        .expect("AmbientProbeWidget mounted");
    let ambient_ctx = probe.0.expect("RouteContext present in VutEnvironment");
    assert_eq!(ambient_ctx.navigator(), nav);
    assert_eq!(ambient_ctx.depth(), 3);
    assert!(ambient_ctx.can_pop());

    // 3. MouseButton::Back pops to Catalog; check exiting slot has A11yNode.is_hidden() == true mid-flight!
    click_mouse_nav(&mut harness, MouseButton::Back);
    harness.tick(2);

    let hidden_exiting_count = harness
        .app
        .world_mut()
        .query::<(&RouteSlot, &Presence, &A11yNode)>()
        .iter(harness.app.world())
        .filter(|(_, pres, a11y)| pres.phase == PresencePhase::Exiting && a11y.is_hidden())
        .count();
    assert_eq!(
        hidden_exiting_count, 1,
        "Exiting RouteSlot is marked aria-hidden so screen readers ignore outgoing screens"
    );

    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.signal_value::<bool>(sig_can_fwd), Some(true));
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<DeepRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&DeepRoute::Catalog)
    );

    // Scroll Catalog to 88 px, pop to Home, then go forward twice via MouseButton::Forward!
    for mut sc in harness
        .app
        .world_mut()
        .query::<&mut ScrollState>()
        .iter_mut(harness.app.world_mut())
    {
        sc.offset_y = 88.0;
    }
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<DeepRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&DeepRoute::Home)
    );

    // MouseButton::Forward -> Catalog (with scroll_offset_y == 88.0 restored!)
    click_mouse_nav(&mut harness, MouseButton::Forward);
    harness.tick(SETTLE_FRAMES);

    let catalog_scroll = harness
        .app
        .world_mut()
        .query::<&ScrollState>()
        .single(harness.app.world())
        .map_or(0.0, |s| s.offset_y);
    assert!((catalog_scroll - 88.0).abs() < 1e-3);

    // Alt + ArrowRight -> Item(77), and verify AccessKit live-region announced "Item 77 Screen"!
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::AltLeft,
            logical_key: Key::Alt,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::ArrowRight,
            logical_key: Key::ArrowRight,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    harness.tick(2);
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::ArrowRight,
            logical_key: Key::ArrowRight,
            state: ButtonState::Released,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    harness
        .app
        .world_mut()
        .resource_mut::<Messages<KeyboardInput>>()
        .write(KeyboardInput {
            key_code: KeyCode::AltLeft,
            logical_key: Key::Alt,
            state: ButtonState::Released,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    harness.tick(SETTLE_FRAMES);

    assert_eq!(
        harness
            .app
            .world()
            .get::<NavigatorState<DeepRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&DeepRoute::Item(77))
    );
    assert_eq!(harness.signal_value::<bool>(sig_can_fwd), Some(false));

    // Verify A11yLiveRegionNode received the polite announcement!
    let live_values: Vec<String> = harness
        .app
        .world_mut()
        .query_filtered::<&bevy::a11y::AccessibilityNode, With<vut::accessibility::A11yLiveRegionNode>>()
        .iter(harness.app.world())
        .filter_map(|ak| ak.0.value().map(String::from))
        .collect();
    assert!(
        live_values.iter().any(|v| v.contains("Item 77 Screen")),
        "Expected AccessKit live region to announce 'Item 77 Screen', got {live_values:?}"
    );
}

#[test]
fn stacked_split_edge_swipe_commit_preserves_master_scroll() {
    let mut harness = new_timed_harness();
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            1100.0, 800.0, 1.0,
        )));

    // 1. Spawn SplitNavigator in SideBySide (1100 px), set distinct Master (195 px) and Root-Detail (80 px) scrolls.
    let split_nav = harness.spawn(
        SplitNavigator::new(
            MailRoute::Inbox,
            |ctx| {
                let nav = ctx.navigator();
                vut! {
                    Column { fill } [
                        AppBar::new("Inbox Master"),
                        ScrollView { h: 240.0 } [
                            Column { h: 800.0 } [
                                UiButton::outline("Open Thread 1").on_nav_push(nav, MailRoute::Thread(1))
                            ]
                        ]
                    ]
                }
                .insert(MailMasterMarker)
                .into_screen()
            },
            |route, _ctx| match *route {
                MailRoute::Inbox => vut! {
                    Column { fill } [
                        Heading::title("Empty Detail"),
                        ScrollView { h: 240.0 } [
                            Column { h: 800.0 } [
                                BodyText::new("Root detail placeholder")
                            ]
                        ]
                    ]
                }
                .into_screen(),
                MailRoute::Thread(id) | MailRoute::Attachment(id) => vut! {
                    Column { fill } [
                        AppBar::new(format!("Thread #{id}")).with_back_button()
                    ]
                }
                .into_screen(),
            },
        )
        .breakpoint_px(720.0),
    );
    harness.tick(3);

    // Master pane ScrollState is the first child under SplitNavigatorMasterPane; Root-Detail is second.
    let split_host = harness
        .app
        .world()
        .get::<vut::SplitNavigatorHost>(split_nav)
        .cloned()
        .expect("SplitNavigatorHost");
    let master_slot = split_host.master_slot.expect("SideBySide master_slot");
    let detail_slot = harness
        .app
        .world()
        .get::<vut::NavigatorHost>(split_nav)
        .and_then(|h| h.active_slot)
        .expect("SideBySide detail_slot");

    let mut scroll_entities: Vec<(Entity, Entity)> = Vec::new();
    for (sc_ent, _) in harness
        .app
        .world_mut()
        .query::<(Entity, &ScrollState)>()
        .iter(harness.app.world())
    {
        let mut cur = Some(sc_ent);
        while let Some(e) = cur {
            if e == master_slot || e == detail_slot {
                scroll_entities.push((sc_ent, e));
                break;
            }
            cur = harness
                .app
                .world()
                .get::<bevy::ecs::hierarchy::ChildOf>(e)
                .map(|p| p.0);
        }
    }
    assert_eq!(scroll_entities.len(), 2);
    for (sc_ent, owner_slot) in scroll_entities {
        if let Some(mut sc) = harness.app.world_mut().get_mut::<ScrollState>(sc_ent) {
            sc.offset_y = if owner_slot == master_slot {
                195.0
            } else {
                80.0
            };
        }
    }

    // Narrow to Stacked (390 px), push Thread(1), then perform an edge-swipe CommitPop back to depth 1!
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            390.0, 800.0, 1.0,
        )));
    harness.tick(3);
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_nav, MailRoute::Thread(1));
    harness.tick(SETTLE_FRAMES);

    for ent in [split_nav, split_host.detail_pane] {
        seed_bounds(&mut harness, ent, Vec2::ZERO, Vec2::new(390.0, 800.0));
    }
    emit_touch(&mut harness, 91, TouchPhase::Started, Vec2::new(8.0, 320.0));
    harness.tick(1);
    emit_touch(&mut harness, 91, TouchPhase::Moved, Vec2::new(250.0, 322.0));
    harness.tick(2);
    emit_touch(&mut harness, 91, TouchPhase::Ended, Vec2::new(280.0, 322.0));
    harness.tick(SETTLE_FRAMES);

    let stacked_master_scroll = harness
        .app
        .world_mut()
        .query::<&ScrollState>()
        .single(harness.app.world())
        .map_or(0.0, |s| s.offset_y);
    assert!(
        (stacked_master_scroll - 195.0).abs() < 1e-3,
        "Edge-swipe CommitPop in Stacked mode must preserve Master scroll (195.0), got {stacked_master_scroll}"
    );
}
