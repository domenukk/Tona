//! Stress and advanced-feature integration tests for [`vut::Navigator`] and [`vut::SplitNavigator`].
//!
//! Covers:
//! 1. Rapid mid-flight transition interruption & 60-step burst stress (smooth mirror reversal, bounded `ZIndex`, zero leaked `RouteSlot`s)
//! 2. Cross-screen shared-element [`HeroTag`] FLIP translation + scale spring morphing
//! 3. Typed child-to-parent [`RouteResult<T>`] (`nav_pop_with_result` / `on_nav_pop_with_result`) gated on pop-guard clearance
//! 4. Interactive [`Breadcrumb::bind_navigator`] pop-to-depth, [`VutState::routes`] live persistence + hydration, and [`RouteContext::scoped_state_key`]
//! 5. [`SplitNavigator`] builder parity, draggable [`SplitMasterResizeHandle`] (LTR & RTL), `SideBySide` `depth == 2` vs `depth == 3` swipe gating, and [`VutAppThrottler`] instant-navigation wake

use core::time::Duration;

use bevy::{
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
    time::TimeUpdateStrategy,
};
use vut::{
    Button, CachedLogicalBounds, Column, HasModifier, Heading, NavItem, NavigationBar,
    NavigationState, Navigator, NavigatorCommandsExt, NavigatorHost, NavigatorState,
    PageTransitionSpec, Presence, RouteCodec, RouteResult, RouteSlot, ScrollState, ScrollView,
    SignalCommandsExt, Slider, SliderState, SplitLayoutMode, SplitMasterResizeHandle,
    SplitNavigator, SplitNavigatorHost, SpringTransform, TextDirectionRes, TextInput, UiButton,
    ViewportMetricsRes, VutState, WidgetBindExt, WidgetExt, WidgetNavigatorExt, WidgetScreenExt,
    testing::VutTestHarness,
    vut,
    widgets::{breadcrumb::Breadcrumb, toggle_switch::ToggleSwitch},
};
use vut_core::{PresencePhase, TextDirection, ViewportMetrics};

const FRAME_DT_SECS: f32 = 1.0 / 60.0;
const SETTLE_FRAMES: usize = 55;

fn new_timed_harness() -> VutTestHarness {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            FRAME_DT_SECS,
        )));
    harness
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BurstRoute {
    TabRoot(u8),
    Drill(u32),
    Sheet(u32),
}

#[test]
fn rapid_mid_flight_interruption_reverses_smoothly_and_60_step_spam_leaks_zero_slots() {
    let mut harness = new_timed_harness();

    let nav = harness.spawn(
        Navigator::with_tabs(
            BurstRoute::TabRoot(0),
            [BurstRoute::TabRoot(1), BurstRoute::TabRoot(2)],
            |route, _ctx| match *route {
                BurstRoute::TabRoot(t) => Heading::title(format!("Tab {t}")).into_screen(),
                BurstRoute::Drill(n) => Heading::title(format!("Drill {n}")).into_screen(),
                BurstRoute::Sheet(n) => Heading::title(format!("Sheet {n}")).into_screen(),
            },
        )
        .max_depth(8)
        .width(420.0)
        .height(780.0),
    );
    harness.tick(2);

    // 1. Mid-flight interruption: push Drill(1), advance only 3 frames (~25-40% progress), then immediately Pop!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, BurstRoute::Drill(1));
    harness.tick(3);

    let pushed_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("pushed slot");
    let mid_push_progress = harness.get::<Presence>(pushed_slot).progress.value;
    assert!(
        (0.05..0.90).contains(&mid_push_progress),
        "Expected push to be mid-flight after 3 frames, got {mid_push_progress}"
    );

    harness.app.world_mut().commands().nav_pop(nav);
    harness.app.world_mut().flush();

    let returning_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("returning slot");
    let returning_start = harness.get::<Presence>(returning_slot).progress.value;
    assert!(
        returning_start > 0.10,
        "Returning screen must mirror interrupted push progress ({mid_push_progress}) instead of restarting at 0.0, got {returning_start}"
    );

    // 2. Fire 60 rapid interleaved navigation mutations every 1 frame without settling!
    for step in 0_u32..60 {
        match step % 7 {
            0 => harness
                .app
                .world_mut()
                .commands()
                .nav_push(nav, BurstRoute::Drill(step)),
            1 => harness.app.world_mut().commands().nav_push_with(
                nav,
                BurstRoute::Sheet(step),
                PageTransitionSpec::vertical_sheet(),
            ),
            2 => harness.app.world_mut().commands().nav_pop(nav),
            3 => harness.app.world_mut().commands().nav_forward(nav),
            4 => harness
                .app
                .world_mut()
                .commands()
                .nav_replace(nav, BurstRoute::Drill(step + 100)),
            5 => harness
                .app
                .world_mut()
                .commands()
                .nav_select_tab(nav, (step as usize) % 3),
            _ => harness.app.world_mut().commands().nav_pop_to_depth(nav, 2),
        }
        harness.tick(1);
    }

    // Settle springs completely and verify zero leaked RouteSlots and bounded ZIndex!
    harness.tick(SETTLE_FRAMES);
    assert_eq!(
        harness.count::<RouteSlot>(),
        1,
        "All 60 mid-flight interrupted outgoing slots must cleanly despawn once springs settle"
    );
    let (_, final_z, final_pres) = harness
        .app
        .world_mut()
        .query::<(&RouteSlot, &ZIndex, &Presence)>()
        .single(harness.app.world())
        .expect("single settled RouteSlot");
    assert_eq!(final_pres.phase, PresencePhase::Entered);
    assert!(final_z.0 < 200, "ZIndex stayed bounded: {}", final_z.0);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HeroRoute {
    Gallery,
    AlbumDetail,
}

#[derive(Component, Debug, Clone, Copy)]
struct SourceHeroCard;

#[derive(Component, Debug, Clone, Copy)]
struct TargetHeroBanner;

#[test]
fn hero_tag_shared_element_morphs_position_and_scale_across_routes() {
    let mut harness = new_timed_harness();

    let nav = harness.spawn(
        Navigator::new(HeroRoute::Gallery, |route, _ctx| match *route {
            HeroRoute::Gallery => vut! {
                Column { fill } [
                    Heading::title("Albums")
                        .hero_tag("album_cover_7")
                        .insert(SourceHeroCard)
                ]
            }
            .into_screen(),
            HeroRoute::AlbumDetail => vut! {
                Column { fill } [
                    Heading::display("Album #7")
                        .hero_tag("album_cover_7")
                        .insert(TargetHeroBanner)
                ]
            }
            .into_screen(),
        })
        .transition(PageTransitionSpec::crossfade()),
    );
    harness.tick(2);

    // Populate logical bounds on the outgoing Gallery hero card ([center=(80, 90), size=(80, 80)]).
    let src_hero = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<SourceHeroCard>>()
        .single(harness.app.world())
        .expect("source hero");
    harness
        .app
        .world_mut()
        .entity_mut(src_hero)
        .insert(CachedLogicalBounds {
            min: Vec2::new(40.0, 50.0),
            max: Vec2::new(120.0, 130.0),
            center: Vec2::new(80.0, 90.0),
            size: Vec2::new(80.0, 80.0),
            inverse_scale_factor: 1.0,
            valid: true,
        });

    // Push AlbumDetail and populate destination hero banner bounds ([center=(240, 260), size=(160, 160)]).
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, HeroRoute::AlbumDetail);
    harness.app.world_mut().flush();

    let dst_hero = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<TargetHeroBanner>>()
        .single(harness.app.world())
        .expect("target hero");
    harness
        .app
        .world_mut()
        .entity_mut(dst_hero)
        .insert(CachedLogicalBounds {
            min: Vec2::new(160.0, 180.0),
            max: Vec2::new(320.0, 340.0),
            center: Vec2::new(240.0, 260.0),
            size: Vec2::new(160.0, 160.0),
            inverse_scale_factor: 1.0,
            valid: true,
        });

    harness.tick(1);
    let hero_spring = *harness.get::<SpringTransform>(dst_hero);
    assert!(
        hero_spring.tx.value < -100.0 && hero_spring.ty.value < -100.0,
        "Incoming hero starts translated from outgoing hero rect: {:?}",
        (hero_spring.tx.value, hero_spring.ty.value)
    );
    assert!(
        (hero_spring.scale.value - 0.5).abs() < 0.15,
        "Incoming 160px hero starts scaled near 0.5x from 80px source: {}",
        hero_spring.scale.value
    );

    harness.tick(SETTLE_FRAMES);
    let settled_spring = *harness.get::<SpringTransform>(dst_hero);
    assert!(settled_spring.is_settled());
    assert!((settled_spring.scale.value - 1.0).abs() < 1e-2);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PickerRoute {
    TrackForm,
    ChooseSynthPreset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChosenSynthPreset(u32);

#[derive(Component, Debug, Clone, Copy)]
struct PickButtonMarker;

#[derive(Resource, Debug, Default)]
struct ReceivedPresets(Vec<ChosenSynthPreset>);

#[test]
fn route_result_delivers_typed_payload_only_when_pop_succeeds() {
    let mut harness = new_timed_harness();
    harness.app.init_resource::<ReceivedPresets>();
    let sig_locked = harness.create_signal(true);

    let nav = harness.spawn(Navigator::new(PickerRoute::TrackForm, move |route, ctx| {
        let nav = ctx.navigator();
        match *route {
            PickerRoute::TrackForm => Heading::title("Track Form").into_screen(),
            PickerRoute::ChooseSynthPreset => vut! {
                Column { fill } [
                    Heading::title("Choose Synth"),
                    UiButton::solid("Select Juno Pad #42")
                        .on_nav_pop_with_result(nav, ChosenSynthPreset(42))
                        .insert(PickButtonMarker)
                ]
            }
            .guard_pop_signal(true, sig_locked)
            .into_screen(),
        }
    }));
    harness.app.world_mut().commands().entity(nav).observe(
        |t: On<'_, '_, RouteResult<ChosenSynthPreset>>, mut rec: ResMut<'_, ReceivedPresets>| {
            rec.0.push(t.value);
        },
    );
    harness.tick(2);

    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, PickerRoute::ChooseSynthPreset);
    harness.tick(SETTLE_FRAMES);

    let btn = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<PickButtonMarker>>()
        .single(harness.app.world())
        .expect("pick button");

    // 1. While pop guard is active (`sig_locked == true`), clicking must NOT emit RouteResult!
    harness.simulate_click(btn);
    harness.tick(4);
    assert!(
        harness
            .app
            .world()
            .resource::<ReceivedPresets>()
            .0
            .is_empty(),
        "Blocked pop must never emit RouteResult"
    );
    assert_eq!(
        harness
            .get::<NavigatorState<PickerRoute>>(nav)
            .current_route(),
        &PickerRoute::ChooseSynthPreset
    );

    // 2. Clear guard (`sig_locked = false`) -> clicking pops to TrackForm AND delivers ChosenSynthPreset(42)!
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(sig_locked, false);
    harness.tick(2);
    harness.simulate_click(btn);
    harness.tick(SETTLE_FRAMES);

    assert_eq!(
        harness
            .get::<NavigatorState<PickerRoute>>(nav)
            .current_route(),
        &PickerRoute::TrackForm
    );
    assert_eq!(
        harness.app.world().resource::<ReceivedPresets>().0,
        vec![ChosenSynthPreset(42)]
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FolderRoute {
    WorkspaceRoot,
    Folder(u32),
}

impl RouteCodec for FolderRoute {
    fn to_route_segment(&self) -> String {
        match *self {
            Self::WorkspaceRoot => String::from("workspace"),
            Self::Folder(id) => format!("folder:{id}"),
        }
    }

    fn from_route_segment(segment: &str) -> Option<Self> {
        match segment {
            "workspace" => Some(Self::WorkspaceRoot),
            rest => rest
                .strip_prefix("folder:")
                .and_then(|s| match s.parse::<u32>() {
                    Ok(id) => Some(Self::Folder(id)),
                    Err(err) => {
                        tracing::debug!(segment, ?err, "invalid folder id");
                        None
                    }
                }),
        }
    }
}

#[test]
fn interactive_breadcrumb_pop_to_depth_persisted_vut_state_and_scoped_state_keys() {
    let mut harness = new_timed_harness();

    let nav = harness.spawn(
        Navigator::new(FolderRoute::WorkspaceRoot, |_route, ctx| {
            const ALL_SEGMENTS: [&str; 4] = ["Workspace", "Samples", "Drums", "Kicks"];
            let nav = ctx.navigator();
            let bc = Breadcrumb::new(&ALL_SEGMENTS[..ctx.depth().min(ALL_SEGMENTS.len())])
                .bind_navigator(nav);
            // Scoped key ensures even repeated Folder routes never collide in VutState.values!
            let level = Slider::new("FolderGain")
                .initial_value(0.2)
                .state_key(ctx.scoped_state_key("gain"));
            vut! {
                Column { fill } [
                    bc,
                    level
                ]
            }
            .into_screen()
        })
        .persist_routes("browser_nav"),
    );
    harness.tick(2);

    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutState>()
            .routes
            .get("browser_nav")
            .map(String::as_str),
        Some("/workspace")
    );

    // Drill down to depth 4: Workspace -> Folder(1) -> Folder(2) -> Folder(1) (same route variant twice!).
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, FolderRoute::Folder(1));
    harness.tick(SETTLE_FRAMES);

    // Mutate slider at depth 2 (`entry_id == 2`) to 0.85.
    {
        let slider_d2 = harness
            .app
            .world_mut()
            .query_filtered::<Entity, With<SliderState>>()
            .single(harness.app.world())
            .expect("depth 2 slider");
        let key_d2 = harness.get::<vut::StateKey>(slider_d2).0.clone();
        harness
            .app
            .world_mut()
            .trigger(vut::persistence::SaveStateKey {
                key: key_d2,
                value: vut::persistence::SerializedValue::Float(0.85),
            });
        harness
            .app
            .world_mut()
            .get_mut::<SliderState>(slider_d2)
            .expect("slider state")
            .current = 0.85;
    }

    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, FolderRoute::Folder(2));
    harness.tick(SETTLE_FRAMES);
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, FolderRoute::Folder(1));
    harness.tick(SETTLE_FRAMES);

    // Depth 4 is ALSO `FolderRoute::Folder(1)`, yet `scoped_state_key` keeps its slider at 0.2!
    let slider_d4_val = harness
        .app
        .world_mut()
        .query::<&SliderState>()
        .single(harness.app.world())
        .expect("depth 4 slider")
        .current;
    assert!(
        (slider_d4_val - 0.2).abs() < 1e-3,
        "Second instance of Folder(1) must have an isolated scoped StateKey, got {slider_d4_val}"
    );
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutState>()
            .routes
            .get("browser_nav")
            .map(String::as_str),
        Some("/workspace/folder:1/folder:2/folder:1")
    );

    // Click the "Samples" Breadcrumb button (segment index 1 -> target_depth == 2)!
    let samples_btn = harness
        .app
        .world_mut()
        .query_filtered::<(Entity, &vut::A11yNode), With<Button>>()
        .iter(harness.app.world())
        .find_map(|(ent, a11y)| (a11y.label.as_deref() == Some("Samples")).then_some(ent))
        .expect("Samples breadcrumb button");
    harness.simulate_click(samples_btn);
    harness.tick(SETTLE_FRAMES);

    assert_eq!(harness.get::<NavigatorState<FolderRoute>>(nav).depth(), 2);
    assert!(
        harness
            .get::<NavigatorState<FolderRoute>>(nav)
            .can_go_forward()
    );
    let restored_d2_val = harness
        .app
        .world_mut()
        .query::<&SliderState>()
        .single(harness.app.world())
        .expect("restored depth 2 slider")
        .current;
    assert!(
        (restored_d2_val - 0.85).abs() < 1e-3,
        "Depth 2 Folder(1) restored its own scoped StateKey value 0.85, got {restored_d2_val}"
    );

    // Verify `Navigator::from_persisted_or` hydrates a brand-new Navigator directly from `VutState`!
    let saved_state = harness.app.world().resource::<VutState>().clone();
    let hydrated_nav = harness.spawn(Navigator::from_persisted_or(
        &saved_state,
        "browser_nav",
        FolderRoute::WorkspaceRoot,
        |route, _ctx| Heading::title(format!("{route:?}")).into_screen(),
    ));
    harness.tick(2);
    assert_eq!(
        harness
            .get::<NavigatorState<FolderRoute>>(hydrated_nav)
            .current_route(),
        &FolderRoute::Folder(1)
    );
    assert_eq!(
        harness
            .get::<NavigatorState<FolderRoute>>(hydrated_nav)
            .depth(),
        2
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StudioSplitRoute {
    RootList,
    ItemDetail(u32),
    SubInspector(u32),
}

#[test]
fn split_navigator_resizable_master_side_by_side_swipe_gating_and_throttler_wake() {
    let mut harness = new_timed_harness();
    #[cfg(feature = "throttler")]
    harness.app.init_resource::<vut::VutAppThrottler>();
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            1200.0, 800.0, 1.0,
        )));

    let sig_can_pop = harness.create_signal(false);
    let sig_can_fwd = harness.create_signal(false);

    let split_nav = harness.spawn(
        SplitNavigator::new(
            StudioSplitRoute::RootList,
            |_ctx| Heading::title("Master").into_screen(),
            |route, _ctx| Heading::title(format!("{route:?}")).into_screen(),
        )
        .initial_mode(SplitLayoutMode::SideBySide)
        .master_width_px(300.0)
        .master_width_bounds(220.0, 440.0)
        .bind_can_pop(sig_can_pop)
        .bind_can_forward(sig_can_fwd)
        .transition(PageTransitionSpec::instant()),
    );
    harness.tick(2);

    // 1. Drag SplitMasterResizeHandle in LTR (+90 px -> 390 px, then +200 px -> clamped at 440 px) and RTL!
    let handle = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<SplitMasterResizeHandle>>()
        .single(harness.app.world())
        .expect("SplitMasterResizeHandle");
    harness.simulate_drag(handle, Vec2::new(90.0, 0.0));
    assert!((harness.get::<SplitNavigatorHost>(split_nav).master_width_px - 390.0).abs() < 1e-3);
    harness.simulate_drag(handle, Vec2::new(200.0, 0.0));
    assert!((harness.get::<SplitNavigatorHost>(split_nav).master_width_px - 440.0).abs() < 1e-3);

    harness
        .app
        .insert_resource(TextDirectionRes(TextDirection::Rtl));
    harness.simulate_drag(handle, Vec2::new(100.0, 0.0));
    assert!(
        (harness.get::<SplitNavigatorHost>(split_nav).master_width_px - 340.0).abs() < 1e-3,
        "In RTL, dragging +X shrinks inline-start Master column"
    );
    harness
        .app
        .insert_resource(TextDirectionRes(TextDirection::Ltr));
    harness.tick(1);

    // 2. Wake sleeping VutAppThrottler on programmatic Instant navigation!
    #[cfg(feature = "throttler")]
    {
        harness
            .app
            .world_mut()
            .resource_mut::<vut::VutAppThrottler>()
            .idle_timer_secs = 15.0;
    }
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_nav, StudioSplitRoute::ItemDetail(1));
    harness.app.world_mut().flush();
    #[cfg(feature = "throttler")]
    assert!(
        harness
            .app
            .world()
            .resource::<vut::VutAppThrottler>()
            .idle_timer_secs
            < 1e-4,
        "Programmatic Instant navigation must wake sleeping VutAppThrottler immediately"
    );
    harness.tick(2);
    assert_eq!(harness.signal_value::<bool>(sig_can_pop), Some(true));

    // 3. In SideBySide mode at depth == 2, edge-swipe on Detail pane must NOT scrub to empty placeholder!
    let detail_pane = harness.get::<SplitNavigatorHost>(split_nav).detail_pane;
    harness
        .app
        .world_mut()
        .entity_mut(detail_pane)
        .insert(CachedLogicalBounds {
            min: Vec2::new(340.0, 0.0),
            max: Vec2::new(1200.0, 800.0),
            center: Vec2::new(770.0, 400.0),
            size: Vec2::new(860.0, 800.0),
            inverse_scale_factor: 1.0,
            valid: true,
        });
    let send_touch = |app: &mut App, phase: TouchPhase, x: f32| {
        app.world_mut().write_message(TouchInput {
            phase,
            position: Vec2::new(x, 300.0),
            window: Entity::PLACEHOLDER,
            force: None,
            id: 21,
        });
    };
    send_touch(&mut harness.app, TouchPhase::Started, 348.0);
    harness.tick(1);
    send_touch(&mut harness.app, TouchPhase::Moved, 760.0);
    harness.tick(1);
    send_touch(&mut harness.app, TouchPhase::Ended, 760.0);
    harness.tick(2);
    assert_eq!(
        harness
            .get::<NavigatorState<StudioSplitRoute>>(split_nav)
            .current_route(),
        &StudioSplitRoute::ItemDetail(1),
        "SideBySide depth == 2 must not edge-swipe back to empty placeholder"
    );

    // Push SubInspector(1) (`depth == 3`) -> now edge-swipe inside Detail pane DOES pop back to ItemDetail(1)!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_nav, StudioSplitRoute::SubInspector(1));
    harness.tick(2);
    send_touch(&mut harness.app, TouchPhase::Started, 348.0);
    harness.tick(1);
    send_touch(&mut harness.app, TouchPhase::Moved, 780.0);
    harness.tick(1);
    send_touch(&mut harness.app, TouchPhase::Ended, 780.0);
    harness.tick(2);
    assert_eq!(
        harness
            .get::<NavigatorState<StudioSplitRoute>>(split_nav)
            .current_route(),
        &StudioSplitRoute::ItemDetail(1),
        "SideBySide sub-detail (depth >= 3) pops cleanly on edge-swipe"
    );
    assert_eq!(harness.signal_value::<bool>(sig_can_fwd), Some(true));
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MultiTabSplitRoute {
    SessionsRoot,
    SessionDetail(u8),
    MatrixRoot,
}

impl RouteCodec for MultiTabSplitRoute {
    fn to_route_segment(&self) -> String {
        let mut out = String::new();
        self.write_route_segment(&mut out);
        out
    }

    fn write_route_segment(&self, out: &mut String) {
        use core::fmt::Write as _;
        match *self {
            Self::SessionsRoot => out.push_str("sessions"),
            Self::SessionDetail(id) => {
                let _fmt_ok = write!(out, "session:{id}");
            }
            Self::MatrixRoot => out.push_str("matrix"),
        }
    }

    fn from_route_segment(segment: &str) -> Option<Self> {
        match segment {
            "sessions" => Some(Self::SessionsRoot),
            "matrix" => Some(Self::MatrixRoot),
            rest => rest
                .strip_prefix("session:")
                .and_then(|s| match s.parse::<u8>() {
                    Ok(id) => Some(Self::SessionDetail(id)),
                    Err(_parse_err) => None,
                }),
        }
    }
}

#[test]
fn split_navigator_with_tabs_refreshes_master_and_clamps_detail_min_width() {
    let mut harness = new_timed_harness();
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            1200.0, 800.0, 1.0,
        )));
    let tab_sig = harness.create_signal(0usize);

    let split_nav = harness.spawn(
        SplitNavigator::with_tabs(
            MultiTabSplitRoute::SessionsRoot,
            [MultiTabSplitRoute::MatrixRoot],
            |ctx| {
                let tab = ctx.active_tab();
                Heading::title(format!("MasterTab:{tab}")).into_screen()
            },
            |route, ctx| {
                let tab = ctx.active_tab();
                Heading::title(format!("DetailTab:{tab}:{route:?}"))
                    .hero_tag("shared_split_card")
                    .into_screen()
            },
        )
        .initial_mode(SplitLayoutMode::SideBySide)
        .master_width_px(260.0)
        .master_width_bounds(180.0, 540.0)
        .bind_tab(tab_sig)
        .transition(PageTransitionSpec::instant()),
    );
    harness.tick(2);

    assert!(harness.find_by_text("MasterTab:0").is_some());
    assert!(harness.find_by_text("DetailTab:0:SessionsRoot").is_some());

    // Drill down on Tab 0, switch to Tab 1 via bound Signal<usize>, then verify BOTH Master & Detail updated!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_nav, MultiTabSplitRoute::SessionDetail(7));
    harness.tick(2);
    assert!(
        harness
            .find_by_text("DetailTab:0:SessionDetail(7)")
            .is_some()
    );

    harness
        .app
        .world_mut()
        .commands()
        .set_signal(tab_sig, 1usize);
    harness.tick(3);
    assert!(
        harness.find_by_text("MasterTab:1").is_some(),
        "SideBySide Master pane must refresh with new active_tab on TabSwitch"
    );
    assert!(harness.find_by_text("DetailTab:1:MatrixRoot").is_some());

    // Switch back to Tab 0 -> preserved SessionDetail(7) stack + MasterTab:0 restored!
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(tab_sig, 0usize);
    harness.tick(3);
    assert!(harness.find_by_text("MasterTab:0").is_some());
    assert!(
        harness
            .find_by_text("DetailTab:0:SessionDetail(7)")
            .is_some()
    );

    // Verify RouteCodec::write_route_segment round-trips cleanly.
    let encoded = harness
        .get::<NavigatorState<MultiTabSplitRoute>>(split_nav)
        .stack()
        .encode_uri_path();
    assert_eq!(encoded, "/sessions/session:7");
    let decoded =
        vut_core::RouteStack::<MultiTabSplitRoute>::decode_uri_path(&encoded).expect("decode uri");
    assert_eq!(decoded.depth(), 2);

    // Verify dragging Master handle inside a 620px container reserves >= 200px for Detail (`<= 420px`).
    harness
        .app
        .world_mut()
        .entity_mut(split_nav)
        .insert(CachedLogicalBounds {
            min: Vec2::ZERO,
            max: Vec2::new(620.0, 800.0),
            center: Vec2::new(310.0, 400.0),
            size: Vec2::new(620.0, 800.0),
            inverse_scale_factor: 1.0,
            valid: true,
        });
    let handle_ent = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<SplitMasterResizeHandle>>()
        .single(harness.app.world())
        .expect("resize handle");
    harness.simulate_drag(handle_ent, Vec2::new(900.0, 0.0));
    assert!(
        (harness.get::<SplitNavigatorHost>(split_nav).master_width_px - 420.0).abs() < 0.5,
        "Master resize drag must reserve MIN_DETAIL_PANE_WIDTH_PX (620 - 200 = 420px)"
    );
}

#[test]
fn scoped_signal_observers_leave_zero_leaked_entities_across_100_lazy_unmounts() {
    let mut harness = new_timed_harness();
    let bool_sig = harness.create_signal(true);
    let float_sig = harness.create_signal(0.4f32);
    let text_sig = harness.create_signal(String::from("patch_name"));
    let nested_tab_sig = harness.create_signal(0usize);
    let guard_sig = harness.create_signal(false);

    let nav = harness.spawn(
        Navigator::new(BurstRoute::TabRoot(0), move |route, _ctx| match *route {
            BurstRoute::TabRoot(_) => Heading::title("RootScreen").into_screen(),
            BurstRoute::Drill(_) | BurstRoute::Sheet(_) => {
                let sw = ToggleSwitch::new("Enable").bind(bool_sig);
                let sl = Slider::new("Cutoff").bind(float_sig);
                let ti = TextInput::new().bind(text_sig);
                let lbl = Heading::title("Live")
                    .bind(bool_sig, |text: &mut Text, v: &bool| {
                        text.0 = format!("Live:{v}");
                    })
                    .show_when(bool_sig);
                let nested_nav = Navigator::with_tabs(
                    BurstRoute::TabRoot(1),
                    [BurstRoute::TabRoot(2)],
                    |sub_r, _| Heading::title(format!("Sub:{sub_r:?}")).into_screen(),
                )
                .bind_tab(nested_tab_sig)
                .transition(PageTransitionSpec::instant());
                vut! {
                    Column { fill } [
                        sw,
                        sl,
                        ti,
                        lbl,
                        nested_nav
                    ]
                }
                .guard_pop_signal(false, guard_sig)
                .into_screen()
            }
        })
        .transition(PageTransitionSpec::instant()),
    );
    harness.tick(3);

    // Warm up 1 full Push -> Pop cycle to establish steady-state World entity count.
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, BurstRoute::Drill(1));
    harness.tick(2);
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(2);
    let baseline_spawned = harness.app.world().entities().count_spawned();
    let baseline_observers = harness
        .app
        .world_mut()
        .query::<&bevy::ecs::observer::Observer>()
        .iter(harness.app.world())
        .count();

    // Execute 99 additional Push -> Pop cycles (100 total lazy mounts & unmounts).
    for step in 2..=100 {
        harness
            .app
            .world_mut()
            .commands()
            .nav_push(nav, BurstRoute::Drill(step));
        harness.tick(2);
        harness.app.world_mut().commands().nav_pop(nav);
        harness.tick(2);
    }

    // Mutate all external signals to verify zero dead observer callbacks or stale entity spawns.
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(bool_sig, false);
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(float_sig, 0.85f32);
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(text_sig, String::from("updated"));
    harness
        .app
        .world_mut()
        .commands()
        .set_signal(nested_tab_sig, 1usize);
    harness.tick(2);

    let after_100_spawned = harness.app.world().entities().count_spawned();
    let after_100_observers = harness
        .app
        .world_mut()
        .query::<&bevy::ecs::observer::Observer>()
        .iter(harness.app.world())
        .count();
    assert_eq!(
        after_100_observers, baseline_observers,
        "100 lazy Push/Pop cycles with external Signal bindings must leave 0 leaked Observer entities"
    );
    assert_eq!(
        after_100_spawned, baseline_spawned,
        "100 lazy Push/Pop cycles with external Signal bindings must leave 0 net spawned entities"
    );
}

#[derive(Component, Debug, Clone, Copy)]
struct MasterScrollMarker;

#[derive(Component, Debug, Clone, Copy)]
struct DetailScrollMarker;

#[test]
fn multi_tab_uri_persistence_navigation_bar_sync_and_side_by_side_master_scroll_retention() {
    let mut harness = new_timed_harness();
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            1200.0, 800.0, 1.0,
        )));
    let tab_sig = harness.create_signal(0usize);

    let nav_bar = harness.spawn(
        NavigationBar::new(vec![
            NavItem::new("S", "Sessions"),
            NavItem::new("M", "Matrix"),
        ])
        .bind(tab_sig),
    );
    let split_nav = harness.spawn(
        SplitNavigator::with_tabs(
            MultiTabSplitRoute::SessionsRoot,
            [MultiTabSplitRoute::MatrixRoot],
            |ctx| {
                let tab = ctx.active_tab();
                vut! {
                    ScrollView { h: 240.0 } [
                        Heading::title(format!("MasterScroll:{tab}"))
                    ]
                }
                .insert(MasterScrollMarker)
                .into_screen()
            },
            |route, ctx| {
                let tab = ctx.active_tab();
                vut! {
                    ScrollView { h: 240.0 } [
                        Heading::title(format!("PersistedDetail:{tab}:{route:?}"))
                    ]
                }
                .insert(DetailScrollMarker)
                .into_screen()
            },
        )
        .initial_mode(SplitLayoutMode::SideBySide)
        .bind_tab(tab_sig)
        .persist_routes("studio_multi_tabs")
        .transition(PageTransitionSpec::instant()),
    );
    harness.tick(3);

    // At depth == 1 on Tab 0, scroll Master to 220.0 AND Detail to 140.0 independently!
    let master_0 = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<MasterScrollMarker>>()
        .single(harness.app.world())
        .expect("tab 0 master");
    let detail_0 = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<DetailScrollMarker>>()
        .single(harness.app.world())
        .expect("tab 0 detail");
    harness
        .app
        .world_mut()
        .get_mut::<ScrollState>(master_0)
        .expect("m0")
        .offset_y = 220.0;
    harness
        .app
        .world_mut()
        .get_mut::<ScrollState>(detail_0)
        .expect("d0")
        .offset_y = 140.0;

    // Switch to Tab 1 -> NavigationBar updates active = 1 two-way; switch back to Tab 0 -> Master == 220.0 & Detail == 140.0!
    harness
        .app
        .world_mut()
        .commands()
        .nav_select_tab(split_nav, 1);
    harness.tick(SETTLE_FRAMES);
    assert_eq!(harness.get::<NavigationState>(nav_bar).active, 1);
    harness
        .app
        .world_mut()
        .commands()
        .nav_select_tab(split_nav, 0);
    harness.tick(SETTLE_FRAMES);
    let m0_restored = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<MasterScrollMarker>>()
        .single(harness.app.world())
        .expect("m0 restored");
    let d0_restored = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<DetailScrollMarker>>()
        .single(harness.app.world())
        .expect("d0 restored");
    assert!((harness.get::<ScrollState>(m0_restored).offset_y - 220.0).abs() < 1e-3);
    assert!((harness.get::<ScrollState>(d0_restored).offset_y - 140.0).abs() < 1e-3);

    // Narrow to Stacked (420px) at depth == 1 -> Stacked Master keeps 220.0 without clobbering Root Detail 140.0!
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            420.0, 800.0, 1.0,
        )));
    harness.tick(3);
    let m0_stacked = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<MasterScrollMarker>>()
        .single(harness.app.world())
        .expect("m0 stacked");
    assert!((harness.get::<ScrollState>(m0_stacked).offset_y - 220.0).abs() < 1e-3);

    // Push depth == 2 while Stacked, then widen back to SideBySide (1200px) -> Master still restores 220.0!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_nav, MultiTabSplitRoute::SessionDetail(7));
    harness.tick(2);
    harness
        .app
        .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
            1200.0, 800.0, 1.0,
        )));
    harness.tick(3);
    let m0_widened = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<MasterScrollMarker>>()
        .single(harness.app.world())
        .expect("m0 widened at depth 2");
    assert!((harness.get::<ScrollState>(m0_widened).offset_y - 220.0).abs() < 1e-3);

    // Switch to Tab 1, drill down, and verify multi-tab URI persistence.
    harness
        .app
        .world_mut()
        .commands()
        .nav_select_tab(split_nav, 1);
    harness.tick(3);
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(split_nav, MultiTabSplitRoute::SessionDetail(99));
    harness.tick(2);
    assert_eq!(
        harness
            .app
            .world()
            .resource::<VutState>()
            .routes
            .get("studio_multi_tabs")
            .map(String::as_str),
        Some("@1|/sessions/session:7|/matrix/session:99")
    );

    // Hydrate Navigator::with_tabs_persisted_or BEFORE spawning NavigationBar to verify frame-0 sync!
    let saved_state = harness.app.world().resource::<VutState>().clone();
    let mut harness2 = new_timed_harness();
    let tab_sig2 = harness2.create_signal(0usize);
    let hydrated_nav = harness2.spawn(
        Navigator::with_tabs_persisted_or(
            &saved_state,
            "studio_multi_tabs",
            MultiTabSplitRoute::SessionsRoot,
            [MultiTabSplitRoute::MatrixRoot],
            |route, ctx| {
                Heading::title(format!("Hydrated:{}:{route:?}", ctx.active_tab())).into_screen()
            },
        )
        .bind_tab(tab_sig2)
        .transition(PageTransitionSpec::instant()),
    );
    let nav_bar2 = harness2.spawn(
        NavigationBar::new(vec![
            NavItem::new("S", "Sessions"),
            NavItem::new("M", "Matrix"),
        ])
        .bind(tab_sig2),
    );
    harness2.tick(3);

    assert_eq!(
        harness2
            .get::<NavigatorState<MultiTabSplitRoute>>(hydrated_nav)
            .active_tab(),
        1
    );
    assert_eq!(harness2.get::<NavigationState>(nav_bar2).active, 1);
    assert!(
        harness2
            .find_by_text("Hydrated:1:SessionDetail(99)")
            .is_some()
    );

    harness2
        .app
        .world_mut()
        .commands()
        .set_signal(tab_sig2, 0usize);
    harness2.tick(3);
    assert!(
        harness2
            .find_by_text("Hydrated:0:SessionDetail(7)")
            .is_some()
    );
}
