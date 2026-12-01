//! Desktop and adaptive multi-pane navigation showcase for `vut`.
//!
//! Demonstrates:
//! - Multi-tab persistent history stacks (`Navigator::with_tabs` + `NavigationRail` `.bind(...)` + reselect pop-to-root)
//! - Adaptive Master–Detail [`SplitNavigator`] collapsing seamlessly between wide side-by-side desktop
//!   (`[Master | Detail]`, `>= 720 px`) and narrow single-stack mobile (`< 720 px`) on live resize
//! - Nested independent [`Navigator`] inside the detail inspector pane
//! - Unsaved-changes [`NavigationPopGuard`] (`guard_pop_signal` + `nav_pop_force`)
//! - Forward/redo navigation (`on_nav_forward`, `MouseButton::Back`/`Forward`, `Alt+Left`/`Right`)
//! - `#![no_std]` [`RouteCodec`] URI deep-link encoding/decoding
//!
//! Run interactively on desktop:
//!   `cargo run -p vut --example navigator_desktop_adaptive --features desktop,x11,glass`
//!
//! Run automated headless verification:
//!   `cargo run -p vut --example navigator_desktop_adaptive -- --headless`

#![forbid(unsafe_code)]

use core::time::Duration;

use bevy::prelude::*;
use vut::{
    AppBar, BodyText, ButtonShape, Column, HasModifier, Heading, IconGlyph, ListTile,
    ListTileTrailing, NavItem, NavigationPopBlocked, NavigationRail, Navigator,
    NavigatorCommandsExt, NavigatorState, PageTransitionSpec, RouteCodec, RouteContext, RouteSlot,
    RouteStack, Row, Screen, ScrollView, Signal, SignalCommandsExt, SplitLayoutMode,
    SplitNavigator, SplitNavigatorHost, Surface, ToggleSwitch, UiButton, ViewportMetricsRes,
    VutEnvironment, VutGamePlugin, Widget, WidgetEventExt, WidgetExt, WidgetNavigatorExt,
    WidgetScreenExt, vut,
};
use vut_core::ViewportMetrics;

const HEADLESS_STEP_SECS: f32 = 1.0 / 60.0;
const SETTLE_FRAMES: usize = 45;
const DESKTOP_WIDTH_PX: f32 = 1180.0;
const DESKTOP_HEIGHT_PX: f32 = 760.0;
const MOBILE_WIDTH_PX: f32 = 390.0;
const MOBILE_HEIGHT_PX: f32 = 820.0;
#[cfg(feature = "desktop")]
const WINDOW_WIDTH: u32 = 1180;
#[cfg(feature = "desktop")]
const WINDOW_HEIGHT: u32 = 760;

/// Top-level workspace destinations driven by the left `NavigationRail`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum WorkspaceTabRoute {
    ProjectsHub,
    AudioMatrix,
    AudioBusDetail(usize),
    SystemPreferences,
}

/// Master–Detail routes inside the `ProjectsHub` [`SplitNavigator`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProjectRoute {
    BrowserRoot,
    ProjectDetail(usize),
    ExportSummary(usize),
}

impl RouteCodec for ProjectRoute {
    fn to_route_segment(&self) -> String {
        match *self {
            Self::BrowserRoot => String::from("projects"),
            Self::ProjectDetail(idx) => format!("project:{idx}"),
            Self::ExportSummary(idx) => format!("export:{idx}"),
        }
    }

    fn from_route_segment(segment: &str) -> Option<Self> {
        if segment == "projects" {
            return Some(Self::BrowserRoot);
        }
        if let Some(rest) = segment.strip_prefix("project:") {
            return match rest.parse::<usize>() {
                Ok(idx) => Some(Self::ProjectDetail(idx)),
                Err(err) => {
                    tracing::debug!(segment, ?err, "Invalid project route index");
                    None
                }
            };
        }
        if let Some(rest) = segment.strip_prefix("export:") {
            return match rest.parse::<usize>() {
                Ok(idx) => Some(Self::ExportSummary(idx)),
                Err(err) => {
                    tracing::debug!(segment, ?err, "Invalid export route index");
                    None
                }
            };
        }
        None
    }
}

/// Nested inspector routes mounted inside the right-hand `ProjectDetail` pane.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InspectorRoute {
    ClipOverview,
    EnvelopeEditor,
    ModulationRouting,
}

#[derive(Component, Debug, Clone, Copy)]
struct MasterListMarker;

#[derive(Component, Debug, Clone, Copy)]
struct ProjectDetailMarker;

#[derive(Component, Debug, Clone, Copy)]
struct NestedInspectorNavMarker;

#[derive(Component, Debug, Clone, Copy)]
struct EnvelopeDirtyScreenMarker;

#[derive(Resource, Debug, Clone, Copy)]
struct DemoHandles {
    tab_sig: Entity,
    outer_nav: Entity,
}

struct ProjectEntrySpec {
    name: &'static str,
    tempo_bpm: u16,
    summary: &'static str,
}

const PROJECTS: [ProjectEntrySpec; 3] = [
    ProjectEntrySpec {
        name: "Northern Horizon Score",
        tempo_bpm: 118,
        summary: "12-stem orchestral hybrid cue with tape delay sends",
    },
    ProjectEntrySpec {
        name: "Cobalt Pulse Live Set",
        tempo_bpm: 128,
        summary: "Polyrhythmic hardware sequencer & analog bassline stems",
    },
    ProjectEntrySpec {
        name: "Quiet Harbor Foley",
        tempo_bpm: 92,
        summary: "Binaural field recordings and spectral convolution beds",
    },
];

fn build_workspace_tab(
    route: &WorkspaceTabRoute,
    ctx: RouteContext,
    dirty_sig: Entity,
    blocked_count_sig: Entity,
) -> Screen {
    let outer_nav = ctx.navigator();
    match *route {
        WorkspaceTabRoute::ProjectsHub => SplitNavigator::new(
            ProjectRoute::BrowserRoot,
            build_project_master_list,
            move |proj_route, split_ctx| {
                build_project_detail_pane(proj_route, split_ctx, dirty_sig, blocked_count_sig)
            },
        )
        .breakpoint_px(720.0)
        .master_width_px(310.0)
        .into_screen(),
        WorkspaceTabRoute::AudioMatrix => vut! {
            Column { fill, gap_rem: 0.75 } [
                AppBar::new("Audio Matrix").subtitle("Independent Tab 2 RouteStack").frosted(true),
                Surface::card(1) { marg: Val::Rem(1.0), pad_rem: 1.0, gap_rem: 0.6 } [
                    Heading::title("Output Buses"),
                    ListTile::new("bus_0", "Main Stereo Bus")
                        .subtitle("24-bit / 48 kHz limiter active")
                        .icon(IconGlyph::Sliders)
                        .trailing(ListTileTrailing::Chevron)
                        .on_nav_push(outer_nav, WorkspaceTabRoute::AudioBusDetail(0)),
                    ListTile::new("bus_1", "Cue Headphone Mix")
                        .subtitle("Pre-fader studio monitor feed")
                        .icon(IconGlyph::Sliders)
                        .trailing(ListTileTrailing::Chevron)
                        .on_nav_push(outer_nav, WorkspaceTabRoute::AudioBusDetail(1))
                ]
            ]
        }
        .into_screen(),
        WorkspaceTabRoute::AudioBusDetail(bus_idx) => vut! {
            Column { fill, gap_rem: 0.75 } [
                AppBar::new(format!("Bus #{bus_idx} Strip"))
                    .subtitle("Switch tabs and return — this depth is preserved!")
                    .with_back_button()
                    .frosted(true),
                Surface::card(1) { marg: Val::Rem(1.0), pad_rem: 1.0, gap_rem: 0.6 } [
                    BodyText::muted("Re-clicking the active Audio Matrix rail icon pops back to Bus list."),
                    UiButton::soft("Back to Matrix").on_nav_pop(outer_nav)
                ]
            ]
        }
        .into_screen(),
        WorkspaceTabRoute::SystemPreferences => vut! {
            Column { fill, gap_rem: 0.75 } [
                AppBar::new("System Preferences").frosted(true),
                Surface::card(1) { marg: Val::Rem(1.0), pad_rem: 1.0, gap_rem: 0.6 } [
                    Heading::title("Navigation Ergonomics"),
                    BodyText::muted("Try Mouse Back/Forward, Alt+Left/Right, Escape, or resizing below 720 px.")
                ]
            ]
        }
        .into_screen(),
    }
}

fn build_project_master_list(ctx: RouteContext) -> Screen {
    let split_nav = ctx.navigator();
    let tiles = PROJECTS.iter().enumerate().map(move |(idx, p)| {
        ListTile::new(format!("proj_{idx}"), p.name)
            .subtitle(format!("{} BPM — {}", p.tempo_bpm, p.summary))
            .icon(IconGlyph::Layers)
            .trailing(ListTileTrailing::Chevron)
            .on_nav_push_dedup(split_nav, ProjectRoute::ProjectDetail(idx))
    });

    vut! {
        Column { fill, gap_rem: 0.5 } [
            AppBar::new("Projects")
                .subtitle("Master Pane")
                .frosted(true),
            ScrollView { flex_grow: 1.0, pad_rem: 0.75 } [
                Column { fill_width, gap_rem: 0.5 } [
                    For(tiles)
                ]
            ]
        ]
    }
    .insert(MasterListMarker)
    .into_screen()
}

fn build_project_detail_pane(
    route: &ProjectRoute,
    ctx: RouteContext,
    dirty_sig: Entity,
    blocked_count_sig: Entity,
) -> Screen {
    let split_nav = ctx.navigator();
    match *route {
        ProjectRoute::BrowserRoot => vut! {
            Column { fill, center, pad_rem: 2.0, gap_rem: 0.75 } [
                Heading::title("Select a Project"),
                BodyText::muted("Choose a session from the left Master column, or quick-open Session #1."),
                UiButton::solid("Open Northern Horizon")
                    .shape(ButtonShape::Pill)
                    .on_nav_push(split_nav, ProjectRoute::ProjectDetail(0))
            ]
        }
        .into_screen(),
        ProjectRoute::ProjectDetail(idx) => {
            let proj = PROJECTS.get(idx).unwrap_or(&PROJECTS[0]);
            let mut bar = AppBar::new(proj.name)
                .subtitle(format!("{} BPM — Adaptive Detail + Nested Inspector", proj.tempo_bpm))
                .frosted(true);
            if ctx.can_pop() {
                bar = bar.with_back_button();
            }
            let bar_with_actions = bar.trailing(
                UiButton::soft("Export Sheet")
                    .shape(ButtonShape::Pill)
                    .on_nav_push_with(
                        split_nav,
                        ProjectRoute::ExportSummary(idx),
                        PageTransitionSpec::vertical_sheet(),
                    ),
            );

            let nested_inspector = Navigator::new(
                InspectorRoute::ClipOverview,
                move |ins_route, ins_ctx| {
                    build_nested_inspector(ins_route, ins_ctx, dirty_sig)
                },
            )
            .transition(PageTransitionSpec::shared_axis_scale())
            .insert(NestedInspectorNavMarker)
            .observe(
                move |_t: On<'_, '_, NavigationPopBlocked>,
                      sigs: Query<'_, '_, &Signal<usize>>,
                      mut cmds: Commands<'_, '_>| {
                    let next = sigs.get(blocked_count_sig).map_or(1, |s| s.value + 1);
                    cmds.set_signal(blocked_count_sig, next);
                },
            );

            let inspector_card = Surface::card(1)
                .pad_rem(0.75)
                .gap_rem(0.5)
                .children((
                    Heading::title("Nested Clip Inspector Navigator"),
                    BodyText::muted(
                        "Operates its own history stack, forward redo, and unsaved-edit pop guard.",
                    ),
                    nested_inspector,
                ))
                .flex_grow(1.0);

            vut! {
                Column { fill, pad_rem: 0.75, gap_rem: 0.75 } [
                    bar_with_actions,
                    BodyText::muted(proj.summary),
                    inspector_card
                ]
            }
            .insert(ProjectDetailMarker)
            .into_screen()
        }
        ProjectRoute::ExportSummary(idx) => {
            let proj = PROJECTS.get(idx).unwrap_or(&PROJECTS[0]);
            vut! {
                Column { fill, gap_rem: 0.75 } [
                    AppBar::new(format!("Export — {}", proj.name))
                        .with_back_button()
                        .frosted(true),
                    Surface::card(2) { marg: Val::Rem(1.0), pad_rem: 1.0, gap_rem: 0.6 } [
                        Heading::title("Stems Ready"),
                        BodyText::muted("WAV 32-bit float + cue markers validated."),
                        UiButton::solid("Done").on_nav_pop(split_nav)
                    ]
                ]
            }
            .into_screen()
        }
    }
}

fn build_nested_inspector(route: &InspectorRoute, ctx: RouteContext, dirty_sig: Entity) -> Screen {
    let nav = ctx.navigator();
    match *route {
        InspectorRoute::ClipOverview => vut! {
            Column { fill, gap_rem: 0.6, pad_rem: 0.5 } [
                Row::center() { gap_rem: 0.5 } [
                    Heading::title("Clip Overview"),
                    UiButton::outline("Forward")
                        .disabled(!ctx.can_go_forward())
                        .on_nav_forward(nav)
                ],
                BodyText::muted("Inspect envelope curves (guarded against accidental back) or modulation."),
                Row { gap_rem: 0.5 } [
                    UiButton::solid("Edit Envelope").on_nav_push(nav, InspectorRoute::EnvelopeEditor),
                    UiButton::soft("Mod Matrix").on_nav_push(nav, InspectorRoute::ModulationRouting)
                ]
            ]
        }
        .into_screen(),
        InspectorRoute::EnvelopeEditor => {
            let dirty_toggle = ToggleSwitch::new("Unsaved Envelope Edits (Pop Guard)")
                .start_on(true)
                .bind(dirty_sig);
            vut! {
                Column { fill, gap_rem: 0.6, pad_rem: 0.5 } [
                    AppBar::new("Envelope Curve").with_back_button(),
                    dirty_toggle,
                    Row { gap_rem: 0.5 } [
                        UiButton::outline("Try Normal Back").on_nav_pop(nav),
                        UiButton::solid("Discard & Force Pop").on_nav_pop_force(nav)
                    ]
                ]
            }
            .guard_pop_signal(true, dirty_sig)
            .insert(EnvelopeDirtyScreenMarker)
            .into_screen()
        }
        InspectorRoute::ModulationRouting => vut! {
            Column { fill, gap_rem: 0.6, pad_rem: 0.5 } [
                AppBar::new("Modulation Matrix").with_back_button(),
                BodyText::muted("LFO 1 -> Filter Cutoff (+0.42)"),
                UiButton::soft("Back to Overview").on_nav_pop(nav)
            ]
        }
        .into_screen(),
    }
}

fn spawn_adaptive_workspace(world: &mut World) -> DemoHandles {
    let tab_sig = world.spawn(Signal::new(0_usize)).id();
    let dirty_sig = world.spawn(Signal::new(true)).id();
    let blocked_count_sig = world.spawn(Signal::new(0_usize)).id();
    let env = VutEnvironment::default();

    let rail = NavigationRail::new(vec![
        NavItem::vector(IconGlyph::Layers, "Projects"),
        NavItem::vector(IconGlyph::Sliders, "Matrix"),
        NavItem::vector(IconGlyph::Check, "Prefs"),
    ])
    .bind(tab_sig);

    let nav_widget = Navigator::with_tabs(
        WorkspaceTabRoute::ProjectsHub,
        [
            WorkspaceTabRoute::AudioMatrix,
            WorkspaceTabRoute::SystemPreferences,
        ],
        move |r, ctx| build_workspace_tab(r, ctx, dirty_sig, blocked_count_sig),
    )
    .bind_tab(tab_sig)
    .flex_grow(1.0);

    let mut outer_nav = Entity::PLACEHOLDER;
    let root = world
        .commands()
        .spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            ..default()
        })
        .id();
    world.flush();

    world.commands().entity(root).with_children(|p| {
        rail.spawn(p, &env);
        outer_nav = nav_widget.spawn(p, &env);
    });
    world.flush();

    DemoHandles { tab_sig, outer_nav }
}

fn set_simulated_viewport(app: &mut App, width: f32, height: f32) {
    app.insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
        width, height, 1.0,
    )));
}

fn tick(app: &mut App, frames: usize) {
    for _ in 0..frames {
        app.update();
    }
}

fn run_headless_verification() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.init_asset::<Image>();
    app.init_asset::<Font>();
    app.init_asset::<Shader>();
    app.add_plugins(VutGamePlugin);
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f32(HEADLESS_STEP_SECS),
    ));
    set_simulated_viewport(&mut app, DESKTOP_WIDTH_PX, DESKTOP_HEIGHT_PX);

    let handles = spawn_adaptive_workspace(app.world_mut());
    tick(&mut app, 4);

    // 1. Desktop width (1180 px >= 720 px): SplitNavigator is SideBySide with Master mounted!
    let split_nav = app
        .world_mut()
        .query_filtered::<Entity, With<SplitNavigatorHost>>()
        .single(app.world())
        .expect("SplitNavigator mounted in Tab 0");
    assert_eq!(
        app.world()
            .get::<SplitNavigatorHost>(split_nav)
            .map(|h| h.breakpoint.mode),
        Some(SplitLayoutMode::SideBySide)
    );
    assert_eq!(
        app.world_mut()
            .query::<&MasterListMarker>()
            .iter(app.world())
            .count(),
        1
    );

    // 2. Push ProjectDetail(1) in SplitNavigator -> SideBySide keeps Master + mounts ProjectDetail(1) + nested Inspector!
    app.world_mut()
        .commands()
        .nav_push(split_nav, ProjectRoute::ProjectDetail(1));
    tick(&mut app, SETTLE_FRAMES);
    assert_eq!(
        app.world_mut()
            .query::<&MasterListMarker>()
            .iter(app.world())
            .count(),
        1
    );
    assert_eq!(
        app.world_mut()
            .query::<&ProjectDetailMarker>()
            .iter(app.world())
            .count(),
        1
    );

    // Verify RouteCodec URI round-trip on the live SplitNavigator stack!
    let encoded_uri = app
        .world()
        .get::<NavigatorState<ProjectRoute>>(split_nav)
        .expect("SplitNavigator state present")
        .stack()
        .encode_uri_path();
    assert_eq!(encoded_uri, "/projects/project:1");
    let decoded =
        RouteStack::<ProjectRoute>::decode_uri_path(&encoded_uri).expect("decode project uri");
    assert_eq!(*decoded.current_route(), ProjectRoute::ProjectDetail(1));

    // 3. Exercise nested inspector Navigator: push guarded EnvelopeEditor, block normal pop, then force pop & forward!
    let inner_nav = app
        .world_mut()
        .query_filtered::<Entity, With<NestedInspectorNavMarker>>()
        .single(app.world())
        .expect("Nested inspector navigator mounted");
    app.world_mut()
        .commands()
        .nav_push(inner_nav, InspectorRoute::EnvelopeEditor);
    tick(&mut app, SETTLE_FRAMES);
    assert_eq!(
        app.world_mut()
            .query::<&EnvelopeDirtyScreenMarker>()
            .iter(app.world())
            .count(),
        1
    );

    // Normal pop is intercepted by NavigationPopGuard!
    app.world_mut().commands().nav_pop(inner_nav);
    tick(&mut app, 4);
    assert_eq!(
        app.world_mut()
            .query::<&EnvelopeDirtyScreenMarker>()
            .iter(app.world())
            .count(),
        1,
        "NavigationPopGuard prevented accidental loss of unsaved envelope edits"
    );

    // Force pop succeeds and populates forward stack; nav_forward brings it right back!
    app.world_mut().commands().nav_pop_force(inner_nav);
    tick(&mut app, SETTLE_FRAMES);
    assert_eq!(
        app.world_mut()
            .query::<&EnvelopeDirtyScreenMarker>()
            .iter(app.world())
            .count(),
        0
    );
    app.world_mut().commands().nav_forward(inner_nav);
    tick(&mut app, SETTLE_FRAMES);
    assert_eq!(
        app.world_mut()
            .query::<&EnvelopeDirtyScreenMarker>()
            .iter(app.world())
            .count(),
        1
    );

    // 4. Live resize down to 390 px mobile -> SplitNavigator collapses to Stacked and despawns Master list!
    set_simulated_viewport(&mut app, MOBILE_WIDTH_PX, MOBILE_HEIGHT_PX);
    tick(&mut app, 4);
    assert_eq!(
        app.world()
            .get::<SplitNavigatorHost>(split_nav)
            .map(|h| h.breakpoint.mode),
        Some(SplitLayoutMode::Stacked)
    );
    assert_eq!(
        app.world_mut()
            .query::<&MasterListMarker>()
            .iter(app.world())
            .count(),
        0,
        "Master list unmounted on narrow viewport while Detail is active"
    );

    // 5. Switch outer multi-tab Navigator to Tab 1 (AudioMatrix) via bound Signal -> Tab 0 unmounts completely!
    app.world_mut()
        .commands()
        .set_signal(handles.tab_sig, 1_usize);
    tick(&mut app, SETTLE_FRAMES);
    assert_eq!(
        app.world()
            .get::<NavigatorState<WorkspaceTabRoute>>(handles.outer_nav)
            .map(NavigatorState::active_tab),
        Some(1)
    );
    assert_eq!(
        app.world_mut()
            .query::<&ProjectDetailMarker>()
            .iter(app.world())
            .count(),
        0
    );

    println!(
        "navigator_desktop_adaptive headless verification passed: total_route_slots={}, active_tab=1",
        app.world_mut()
            .query::<&RouteSlot>()
            .iter(app.world())
            .count()
    );
}

#[cfg(feature = "desktop")]
fn run_desktop_window() {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: String::from("VUT Adaptive Desktop & Nested Navigator"),
            resolution: bevy::window::WindowResolution::new(WINDOW_WIDTH, WINDOW_HEIGHT),
            ..default()
        }),
        ..default()
    }));
    app.add_plugins(VutGamePlugin);
    app.add_systems(Startup, setup_desktop_scene);
    app.run();
}

#[cfg(feature = "desktop")]
fn setup_desktop_scene(mut commands: Commands<'_, '_>) {
    commands.spawn(Camera2d);
    commands.write_message(vut::theme::SelectThemeId(
        vut_core::tokens::presets::frosted_dark().id,
    ));
    commands.queue(|world: &mut World| {
        let handles = spawn_adaptive_workspace(world);
        world.insert_resource(handles);
    });
}

fn main() {
    if std::env::args().any(|arg| arg == "--headless") {
        run_headless_verification();
        return;
    }

    #[cfg(feature = "desktop")]
    {
        run_desktop_window();
    }
    #[cfg(not(feature = "desktop"))]
    {
        run_headless_verification();
    }
}
