//! 60 FPS navigation & declarative motion showcase (`video-navigation` -> `video_08_navigation_transitions.mp4`).
//!
//! Demonstrates:
//! - Multi-tab `Navigator` with full-width `HorizontalSlide` push/pop, 2D `HeroTag` shared-element
//!   morph, rule-based `transition_for` (`VerticalSheet` modal route), live touch edge-swipe back
//!   with velocity handoff, directional `SharedAxisX` tab switches, and gliding `NavigationBar` pill.
//! - Adaptive `SplitNavigator` (`SideBySide`) with non-overlapping `FadeThrough` detail switches
//!   and clipped `HorizontalSlide` drill-down push/pop.
//! - Declarative `.enter(MotionPreset::fade_up().stagger(i))`, GPU-gliding `SegmentedControl` &
//!   `Tabs`, and zero-relayout `ToggleSwitch` thumb + `OKLab` track springs in a clean, borderless
//!   `Editorial Light` layout.

use bevy::{
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
};
use vut::{
    BodyText, Column, HasModifier, Heading, InkRole, MotionPreset, NavItem, NavigationBar,
    Navigator, NavigatorCommandsExt, PageTransitionSpec, RadiusRole, RouteContext, Row, Screen,
    SegmentedControl, SegmentedControlState, Signal, SignalCommandsExt, SplitLayoutMode,
    SplitNavigator, Surface, Tabs, ThemedStyle, ToggleSwitch, ToggleSwitchState, UiButton,
    VutEnvironment, VutIcon, Widget, WidgetScreenExt,
};
use vut_core::{IconGlyph, TextRole};

const SCREEN_BG: Color = Color::srgb(0.996, 0.995, 0.992);
const TONAL_TILE_BG: Color = Color::srgb(0.958, 0.955, 0.948);
const SIDEBAR_BG: Color = Color::srgb(0.956, 0.953, 0.946);
const SIDEBAR_ACTIVE_BG: Color = Color::srgb(0.916, 0.934, 0.972);

#[derive(Debug, Clone, PartialEq, Eq)]
enum AppDemoRoute {
    Library,
    ProjectDetail,
    ShareSheet,
    Explore,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum WorkspaceRoute {
    Overview,
    Metrics,
    Inspector,
}

/// Entity handles driven frame-by-frame during `video_08_navigation_transitions.mp4`.
#[derive(Resource, Debug, Default)]
pub struct NavVideoActors {
    pub app_nav: Option<Entity>,
    pub split_nav: Option<Entity>,
    pub tab_sig: Option<Entity>,
    pub tabs_sig: Option<Entity>,
    pub seg_entity: Option<Entity>,
    pub toggle_a: Option<Entity>,
    pub toggle_b: Option<Entity>,
    pub phase_label: Option<Entity>,
    pub swipe_dot: Option<Entity>,
}

/// Spawns the clean `Editorial Light` dual-column navigation & micro-motion video showcase.
pub fn spawn_navigation_video_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();
    let tab_sig = commands.spawn(Signal::new(0_usize)).id();
    let tabs_sig = commands.spawn(Signal::new(0_usize)).id();
    let mut actors = NavVideoActors {
        tab_sig: Some(tab_sig),
        tabs_sig: Some(tabs_sig),
        ..NavVideoActors::default()
    };

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Relative,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(28.0), Val::Px(22.0)),
                row_gap: Val::Px(18.0),
                ..default()
            },
            BackgroundColor(Color::srgb(0.963, 0.960, 0.953)),
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(root).with_children(|page| {
        // Top header bar with live transition status pill
        page.spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|hdr| {
            Heading::title("Navigation & Motion").spawn(hdr, &env);
            hdr.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(16.0), Val::Px(7.0)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(SIDEBAR_ACTIVE_BG),
            ))
            .with_children(|pill| {
                actors.phase_label = Some(
                    pill.spawn((
                        Text::new("Staggered Entrance"),
                        ThemedStyle::text(TextRole::Label, InkRole::Accent),
                    ))
                    .id(),
                );
            });
        });

        // Main two-column stage
        page.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(22.0),
            ..default()
        })
        .with_children(|cols| {
            spawn_mobile_app_navigator_column(cols, &env, tab_sig, &mut actors);
            spawn_desktop_split_and_controls_column(cols, &env, tabs_sig, &mut actors);
        });

        // Soft touch indicator shown only during live edge-swipe back scrub
        actors.swipe_dot = Some(
            page.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-100.0),
                    top: Val::Px(-100.0),
                    width: Val::Px(32.0),
                    height: Val::Px(32.0),
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                ZIndex(400),
                BackgroundColor(Color::srgba(0.14, 0.44, 0.92, 0.20)),
                BorderColor::all(Color::srgba(0.14, 0.44, 0.92, 0.80)),
                Pickable::IGNORE,
            ))
            .id(),
        );
    });

    commands.insert_resource(actors);
}

fn spawn_mobile_app_navigator_column(
    cols: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    tab_sig: Entity,
    actors: &mut NavVideoActors,
) {
    cols.spawn((
        Node {
            width: Val::Px(432.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            overflow: Overflow::clip(),
            flex_shrink: 0.0,
            border_radius: BorderRadius::all(Val::Px(18.0)),
            ..default()
        },
        BackgroundColor(SCREEN_BG),
        ThemedStyle {
            radius: Some(RadiusRole::Lg),
            elevation: Some(1),
            force_borderless: true,
            ..default()
        },
    ))
    .with_children(|shell| {
        let nav = Navigator::with_tabs(
            AppDemoRoute::Library,
            [AppDemoRoute::Explore, AppDemoRoute::Settings],
            build_app_demo_screen,
        )
        .transition(PageTransitionSpec::horizontal_slide())
        .tab_transition(PageTransitionSpec::shared_axis_x())
        .transition_for(|_from, to, _action| match to {
            AppDemoRoute::ShareSheet => Some(PageTransitionSpec::modal_sheet()),
            _ => None,
        })
        .bind_tab(tab_sig)
        .fill_width()
        .grow(1.0)
        .spawn(shell, env);
        actors.app_nav = Some(nav);

        NavigationBar::new(vec![
            NavItem::vector(IconGlyph::Home, "Library"),
            NavItem::vector(IconGlyph::Search, "Explore"),
            NavItem::vector(IconGlyph::Sliders, "Settings"),
        ])
        .active(0)
        .bind(tab_sig)
        .frosted(false)
        .flush(true)
        .spawn(shell, env);
    });
}

fn build_app_demo_screen(route: &AppDemoRoute, ctx: RouteContext) -> Screen {
    match route {
        AppDemoRoute::Library => build_library_screen(ctx),
        AppDemoRoute::ProjectDetail => build_project_detail_screen(ctx),
        AppDemoRoute::ShareSheet => build_share_sheet_screen(ctx),
        AppDemoRoute::Explore => build_explore_screen(),
        AppDemoRoute::Settings => build_settings_tab_screen(),
    }
}

fn clean_root_header(title: &'static str) -> impl Widget {
    Row::new()
        .fill_width()
        .align_center()
        .pad_y(4.0)
        .children((Heading::title(title),))
}

fn clean_back_header(title: &'static str) -> impl Widget {
    Row::new()
        .fill_width()
        .align_center()
        .col_gap(Val::Px(10.0))
        .pad_y(4.0)
        .children((
            VutIcon::new(IconGlyph::ChevronLeft).size(18.0),
            Heading::title(title),
        ))
}

fn build_library_screen(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .pad(22.0)
        .row_gap(Val::Px(12.0))
        .bg(SCREEN_BG)
        .children((
            clean_root_header("Library"),
            // Featured card with shared-element `.hero("studio_cover")`
            tonal_card()
                .fill_width()
                .row()
                .align_center()
                .pad(14.0)
                .col_gap(Val::Px(14.0))
                .enter(MotionPreset::fade_up().stagger(0))
                .children((
                    Surface::new()
                        .square(54.0)
                        .corner_radius(14.0)
                        .bg(Color::srgb(0.15, 0.43, 0.88))
                        .hero("studio_cover"),
                    Column::new().row_gap(Val::Px(4.0)).children((
                        Heading::new("Solstice Session"),
                        BodyText::muted("12 tracks  ·  Updated today"),
                    )),
                )),
            project_list_card(
                "Acoustic Sketches",
                "6 tracks  ·  Warm room",
                1,
                Color::srgb(0.86, 0.48, 0.24),
            ),
            project_list_card(
                "Field Recordings",
                "9 clips  ·  Zurich",
                2,
                Color::srgb(0.18, 0.62, 0.48),
            ),
            project_list_card(
                "Mastering Bus",
                "24-bit  ·  -14 LUFS",
                3,
                Color::srgb(0.48, 0.36, 0.78),
            ),
        ))
        .into_screen()
}

fn tonal_card() -> Surface<()> {
    let mut s = Surface::card(0);
    s.style.force_borderless = true;
    s.style.elevation = None;
    s.corner_radius(14.0).bg(TONAL_TILE_BG)
}

fn project_list_card(
    title: &'static str,
    meta: &'static str,
    idx: usize,
    swatch: Color,
) -> impl Widget {
    tonal_card()
        .fill_width()
        .row()
        .align_center()
        .pad(14.0)
        .col_gap(Val::Px(14.0))
        .enter(MotionPreset::fade_up().stagger(idx))
        .children((
            Surface::new().square(42.0).corner_radius(11.0).bg(swatch),
            Column::new()
                .row_gap(Val::Px(3.0))
                .children((BodyText::new(title), BodyText::muted(meta))),
        ))
}

fn build_project_detail_screen(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .pad(22.0)
        .row_gap(Val::Px(14.0))
        .bg(SCREEN_BG)
        .children((
            clean_back_header("Solstice Session"),
            // Expanded shared-element `.hero("studio_cover")` banner morphs smoothly from 54x54
            Surface::new()
                .fill_width()
                .h(124.0)
                .corner_radius(16.0)
                .pad(18.0)
                .row_gap(Val::Px(6.0))
                .bg(Color::srgb(0.15, 0.43, 0.88))
                .hero("studio_cover")
                .children((
                    Heading::title("Solstice Session").ink(InkRole::OnPrimary),
                    BodyText::new("48 kHz  ·  Stereo Master").ink(InkRole::OnPrimary),
                )),
            tonal_card()
                .fill_width()
                .pad(16.0)
                .row_gap(Val::Px(10.0))
                .children((
                    Heading::new("Stems"),
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Felt Piano"), BodyText::muted("03:18"))),
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Upright Bass"), BodyText::muted("03:18"))),
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Brush Kit"), BodyText::muted("03:18"))),
                )),
            Row::new().col_gap(Val::Px(10.0)).children((
                UiButton::solid("Play").hover_spring(),
                UiButton::soft("Export").hover_spring(),
            )),
        ))
        .into_screen()
}

fn build_share_sheet_screen(_ctx: RouteContext) -> Screen {
    let mut sheet = Surface::card(2);
    sheet.style.force_borderless = true;
    Column::new()
        .fill()
        .justify_end()
        .pad(16.0)
        .children((sheet
            .fill_width()
            .corner_radius(18.0)
            .bg(SCREEN_BG)
            .pad(20.0)
            .row_gap(Val::Px(12.0))
            .children((
                Heading::title("Export Session"),
                BodyText::muted("Lossless FLAC with embedded tempo markers."),
                Row::between().fill_width().children((
                    BodyText::new("Loudness target"),
                    BodyText::muted("-14 LUFS"),
                )),
                Row::between()
                    .fill_width()
                    .children((BodyText::new("Sample rate"), BodyText::muted("48 kHz"))),
                Row::new()
                    .col_gap(Val::Px(10.0))
                    .children((UiButton::solid("Render"), UiButton::soft("Cancel"))),
            )),))
        .into_screen()
}

fn build_explore_screen() -> Screen {
    Column::new()
        .fill()
        .pad(22.0)
        .row_gap(Val::Px(14.0))
        .bg(SCREEN_BG)
        .children((
            clean_root_header("Explore"),
            tonal_card()
                .fill_width()
                .pad(16.0)
                .row_gap(Val::Px(6.0))
                .children((
                    Heading::new("Starter Templates"),
                    BodyText::muted("Balanced routing presets for voice, scoring, and live sets."),
                )),
            Row::new().fill_width().col_gap(Val::Px(12.0)).children((
                tonal_card()
                    .grow(1.0)
                    .pad(16.0)
                    .row_gap(Val::Px(4.0))
                    .children((Heading::new("Podcast"), BodyText::muted("4 channels"))),
                tonal_card()
                    .grow(1.0)
                    .pad(16.0)
                    .row_gap(Val::Px(4.0))
                    .children((Heading::new("Ensemble"), BodyText::muted("8 channels"))),
            )),
        ))
        .into_screen()
}

fn build_settings_tab_screen() -> Screen {
    Column::new()
        .fill()
        .pad(22.0)
        .row_gap(Val::Px(14.0))
        .bg(SCREEN_BG)
        .children((
            clean_root_header("Preferences"),
            tonal_card()
                .fill_width()
                .pad(16.0)
                .row_gap(Val::Px(12.0))
                .children((
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Buffer size"), BodyText::muted("128 samples"))),
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Autosave"), BodyText::muted("Every 2 min"))),
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Motion policy"), BodyText::muted("System"))),
                )),
        ))
        .into_screen()
}

#[derive(Component, Debug, Clone, Copy)]
struct SidebarNavSlot(usize);

struct SidebarItem {
    idx: usize,
    label: &'static str,
    active: bool,
}

impl Widget for SidebarItem {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let mut pill = Surface::card(0);
        pill.style.force_borderless = true;
        pill.style.elevation = None;
        let ent = pill
            .fill_width()
            .corner_radius(10.0)
            .pad_x(12.0)
            .pad_y(8.0)
            .bg(if self.active {
                SIDEBAR_ACTIVE_BG
            } else {
                Color::NONE
            })
            .children((if self.active {
                BodyText::new(self.label).ink(InkRole::Accent)
            } else {
                BodyText::muted(self.label)
            },))
            .spawn(parent, env);
        parent
            .commands()
            .entity(ent)
            .insert(SidebarNavSlot(self.idx));
        ent
    }
}

const fn sidebar_item(idx: usize, label: &'static str, active: bool) -> SidebarItem {
    SidebarItem { idx, label, active }
}

fn spawn_desktop_split_and_controls_column(
    cols: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    tabs_sig: Entity,
    actors: &mut NavVideoActors,
) {
    cols.spawn(Node {
        flex_grow: 1.0,
        height: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(18.0),
        ..default()
    })
    .with_children(|right| {
        // Top: Clean borderless Master–Detail SplitNavigator card
        right
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.25,
                    flex_direction: FlexDirection::Row,
                    overflow: Overflow::clip(),
                    border_radius: BorderRadius::all(Val::Px(18.0)),
                    ..default()
                },
                BackgroundColor(SCREEN_BG),
                ThemedStyle {
                    radius: Some(RadiusRole::Lg),
                    elevation: Some(1),
                    force_borderless: true,
                    ..default()
                },
            ))
            .with_children(|split_card| {
                let split_ent = SplitNavigator::new(
                    WorkspaceRoute::Overview,
                    |_ctx| {
                        Column::new()
                            .fill()
                            .pad(18.0)
                            .row_gap(Val::Px(6.0))
                            .bg(SIDEBAR_BG)
                            .children((
                                Heading::new("Workspace"),
                                sidebar_item(0, "Overview", true),
                                sidebar_item(1, "Metrics", false),
                                sidebar_item(2, "Inspector", false),
                            ))
                            .into_screen()
                    },
                    |route, _ctx| match route {
                        WorkspaceRoute::Overview => Column::new()
                            .fill()
                            .pad(24.0)
                            .row_gap(Val::Px(16.0))
                            .bg(SCREEN_BG)
                            .children((
                                Column::new().row_gap(Val::Px(6.0)).children((
                                    Heading::title("Overview"),
                                    BodyText::muted(
                                        "Detail routes transition smoothly while keeping the sidebar mounted.",
                                    ),
                                )),
                                Row::new().fill_width().col_gap(Val::Px(14.0)).children((
                                    stat_chip("Latency", "2.4 ms"),
                                    stat_chip("Voices", "32"),
                                    stat_chip("Headroom", "-6 dB"),
                                )),
                            ))
                            .into_screen(),
                        WorkspaceRoute::Metrics => Column::new()
                            .fill()
                            .pad(24.0)
                            .row_gap(Val::Px(16.0))
                            .bg(SCREEN_BG)
                            .children((
                                Column::new().row_gap(Val::Px(6.0)).children((
                                    Heading::title("Live Metrics"),
                                    BodyText::muted(
                                        "Two-phase fade-through swaps views cleanly with zero text overlap.",
                                    ),
                                )),
                                Row::new().fill_width().col_gap(Val::Px(14.0)).children((
                                    stat_chip("Frame p50", "0.9 ms"),
                                    stat_chip("SIMD lanes", "4x f32"),
                                    stat_chip("Idle rate", "0 Hz"),
                                )),
                            ))
                            .into_screen(),
                        WorkspaceRoute::Inspector => Column::new()
                            .fill()
                            .pad(24.0)
                            .row_gap(Val::Px(16.0))
                            .bg(SCREEN_BG)
                            .children((
                                clean_back_header("Node Inspector"),
                                BodyText::muted(
                                    "Nested drill-down slides stay clipped cleanly inside the detail pane.",
                                ),
                                Row::new()
                                    .col_gap(Val::Px(10.0))
                                    .children((UiButton::solid("Apply"), UiButton::soft("Reset"))),
                            ))
                            .into_screen(),
                    },
                )
                .initial_mode(SplitLayoutMode::SideBySide)
                .breakpoint_px(520.0)
                .master_width_px(192.0)
                .transition(PageTransitionSpec::fade_through())
                .fill()
                .spawn(split_card, env);
                actors.split_nav = Some(split_ent);
            });

        // Bottom: Calm, uncluttered Gliding Indicators & Spring Controls card
        right
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 0.95,
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(24.0)),
                    row_gap: Val::Px(16.0),
                    border_radius: BorderRadius::all(Val::Px(18.0)),
                    ..default()
                },
                BackgroundColor(SCREEN_BG),
                ThemedStyle {
                    radius: Some(RadiusRole::Lg),
                    elevation: Some(1),
                    force_borderless: true,
                    ..default()
                },
            ))
            .with_children(|c| {
                c.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(16.0),
                    ..default()
                })
                .with_children(|top_row| {
                    Heading::new("Controls & Gliding Indicators").spawn(top_row, env);
                    actors.seg_entity = Some(
                        SegmentedControl::new(&["Day", "Studio", "Quiet"])
                            .initial(0)
                            .w(288.0)
                            .spawn(top_row, env),
                    );
                });

                Tabs::new(&["General", "Timing", "Output"])
                    .start_index(0)
                    .bind(tabs_sig)
                    .children((
                        BodyText::muted("Workspace defaults and timeline snap settings."),
                        BodyText::muted("Critically damped springs with reduced-motion support."),
                        BodyText::muted("Hardware Vulkan surfaces and Retina scaling."),
                    ))
                    .spawn(c, env);

                c.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(24.0),
                    align_items: AlignItems::Center,
                    padding: UiRect::top(Val::Px(4.0)),
                    ..default()
                })
                .with_children(|bot| {
                    bot.spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|col_a| {
                        actors.toggle_a = Some(
                            ToggleSwitch::new("Snap to grid")
                                .full_width(true)
                                .start_on(true)
                                .spawn(col_a, env),
                        );
                    });

                    bot.spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|col_b| {
                        actors.toggle_b = Some(
                            ToggleSwitch::new("Auto crossfade")
                                .full_width(true)
                                .start_on(false)
                                .spawn(col_b, env),
                        );
                    });
                });
            });
    });
}

fn stat_chip(label: &'static str, val: &'static str) -> impl Widget {
    tonal_card()
        .grow(1.0)
        .pad_x(18.0)
        .pad_y(14.0)
        .row_gap(Val::Px(6.0))
        .children((BodyText::muted(label), Heading::title(val)))
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct NavVideoParams<'w, 's> {
    actors: Option<Res<'w, NavVideoActors>>,
    seg_q: Query<'w, 's, &'static mut SegmentedControlState>,
    toggle_q: Query<'w, 's, &'static ToggleSwitchState>,
    text_q: Query<'w, 's, &'static mut Text>,
    node_q: Query<'w, 's, &'static mut Node>,
    side_q: Query<
        'w,
        's,
        (
            &'static SidebarNavSlot,
            &'static mut BackgroundColor,
            &'static Children,
        ),
    >,
    style_q: Query<'w, 's, &'static mut ThemedStyle>,
    touch_writer: MessageWriter<'w, TouchInput>,
}

fn set_active_sidebar(p: &mut NavVideoParams<'_, '_>, active_idx: usize) {
    for (slot, mut bg, kids) in &mut p.side_q {
        let is_active = slot.0 == active_idx;
        bg.0 = if is_active {
            SIDEBAR_ACTIVE_BG
        } else {
            Color::NONE
        };
        for &kid in kids {
            if let Ok(mut st) = p.style_q.get_mut(kid) {
                st.ink = Some(if is_active {
                    InkRole::Accent
                } else {
                    InkRole::OnSurfaceMuted
                });
            }
        }
    }
}

fn set_phase_text(p: &mut NavVideoParams<'_, '_>, label: &str) {
    if let Some(ent) = p.actors.as_ref().and_then(|a| a.phase_label)
        && let Ok(mut txt) = p.text_q.get_mut(ent)
        && txt.0 != label
    {
        txt.0 = String::from(label);
    }
}

fn move_swipe_dot(p: &mut NavVideoParams<'_, '_>, pos: Option<Vec2>) {
    if let Some(ent) = p.actors.as_ref().and_then(|a| a.swipe_dot)
        && let Ok(mut n) = p.node_q.get_mut(ent)
    {
        if let Some(pt) = pos {
            n.left = Val::Px(pt.x - 16.0);
            n.top = Val::Px(pt.y - 16.0);
        } else {
            n.left = Val::Px(-100.0);
            n.top = Val::Px(-100.0);
        }
    }
}

/// Steps one 60 FPS frame of `video_08_navigation_transitions.mp4` (`vframe` = `0..360`).
pub fn step_navigation_video(
    vframe: u32,
    p: &mut NavVideoParams<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let Some(act) = p.actors.as_deref() else {
        return;
    };
    let app_nav = act.app_nav;
    let split_nav = act.split_nav;
    let tab_sig = act.tab_sig;
    let tabs_sig = act.tabs_sig;
    let seg_ent = act.seg_entity;
    let tog_a = act.toggle_a;
    let tog_b = act.toggle_b;

    // Sequential, easy-to-follow choreography (one primary transition at a time)
    match vframe {
        1 => set_phase_text(p, "Staggered Entrance & Gliding Pill"),
        36 => {
            if let Some(seg) = seg_ent
                && let Ok(mut st) = p.seg_q.get_mut(seg)
            {
                st.active = 1;
            }
        }
        54 => {
            set_phase_text(p, "HorizontalSlide Push + 2D Hero Morph");
            if let Some(nav) = app_nav {
                commands.nav_push(nav, AppDemoRoute::ProjectDetail);
            }
        }
        96 => {
            set_phase_text(p, "SplitNavigator FadeThrough Switch");
            set_active_sidebar(p, 1);
            if let Some(sn) = split_nav {
                commands.nav_replace_with(
                    sn,
                    WorkspaceRoute::Metrics,
                    PageTransitionSpec::fade_through(),
                );
            }
            if let Some(sig) = tabs_sig {
                commands.set_signal(sig, 1_usize);
            }
        }
        128 => {
            set_phase_text(p, "VerticalSheet Modal Route");
            if let Some(nav) = app_nav {
                commands.nav_push(nav, AppDemoRoute::ShareSheet);
            }
        }
        162 => {
            if let Some(nav) = app_nav {
                commands.nav_pop(nav);
            }
            if let Some(sn) = split_nav {
                set_active_sidebar(p, 2);
                commands.nav_push_with(
                    sn,
                    WorkspaceRoute::Inspector,
                    PageTransitionSpec::horizontal_slide(),
                );
            }
        }
        192..=228 => {
            set_phase_text(p, "Interactive Touch Edge-Swipe Back");
            let u = (vframe - 192) as f32 / 36.0;
            let eased = u * u * (3.0 - 2.0 * u);
            let pos = Vec2::new(34.0 + eased * 270.0, 430.0);
            move_swipe_dot(p, Some(pos));
            let phase = if vframe == 192 {
                TouchPhase::Started
            } else if vframe == 228 {
                TouchPhase::Ended
            } else {
                TouchPhase::Moved
            };
            p.touch_writer.write(TouchInput {
                phase,
                position: pos,
                window: Entity::PLACEHOLDER,
                force: None,
                id: 77,
            });
            if vframe == 228 {
                move_swipe_dot(p, None);
            }
        }
        252 => {
            set_active_sidebar(p, 1);
            if let Some(sn) = split_nav {
                commands.nav_pop(sn);
            }
            if let Some(sig) = tabs_sig {
                commands.set_signal(sig, 2_usize);
            }
            if let Some(tog) = tog_b
                && p.toggle_q.get(tog).is_ok()
            {
                commands
                    .entity(tog)
                    .trigger(|target| vut::FocusActivate { target });
            }
        }
        278 => {
            set_phase_text(p, "SharedAxisX Tab Switch + Gliding NavBar");
            if let Some(sig) = tab_sig {
                commands.set_signal(sig, 1_usize);
            }
            if let Some(seg) = seg_ent
                && let Ok(mut st) = p.seg_q.get_mut(seg)
            {
                st.active = 2;
            }
        }
        312 => {
            set_phase_text(p, "Reverse SharedAxisX Tab Return");
            if let Some(sig) = tab_sig {
                commands.set_signal(sig, 0_usize);
            }
            if let Some(sig) = tabs_sig {
                commands.set_signal(sig, 0_usize);
            }
            if let Some(seg) = seg_ent
                && let Ok(mut st) = p.seg_q.get_mut(seg)
            {
                st.active = 0;
            }
            if let Some(tog) = tog_a
                && p.toggle_q.get(tog).is_ok()
            {
                commands
                    .entity(tog)
                    .trigger(|target| vut::FocusActivate { target });
            }
        }
        _ => {}
    }
}
