//! 60 FPS navigation & declarative motion showcase (`video-navigation` -> `video_08_navigation_transitions.mp4`).
//!
//! Demonstrates:
//! - Multi-tab `Navigator` with `HorizontalSlide` push/pop, 2D `HeroTag` shared-element morph,
//!   rule-based `transition_for` (`VerticalSheet` modal route), live touch edge-swipe back with
//!   velocity handoff, directional `SharedAxisX` tab switches, and gliding `NavigationBar` pill.
//! - Adaptive `SplitNavigator` (`SideBySide`) with non-overlapping `FadeThrough` detail switches
//!   and clipped `HorizontalSlide` drill-down push/pop.
//! - Declarative `.enter(MotionPreset::fade_up().stagger(i))`, GPU-gliding `SegmentedControl` &
//!   `Tabs`, zero-relayout `ToggleSwitch` thumb + `OKLab` track springs, rotating `Accordion`
//!   chevron, GPU `shimmer.tmpl.wesl` `Skeleton`s, and GPU `RoundedArc` `Spinner`s.

use bevy::{
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
};
use vut::{
    Accordion, AppBar, BodyText, Column, HasModifier, Heading, InkRole, MotionPreset, NavItem,
    NavigationBar, Navigator, NavigatorCommandsExt, PageTransitionSpec, RadiusRole, RouteContext,
    Row, Screen, SegmentedControl, SegmentedControlState, Signal, SignalCommandsExt, Skeleton,
    Spinner, SplitLayoutMode, SplitNavigator, Surface, SurfaceRole, Tabs, ThemedStyle,
    ToggleSwitch, ToggleSwitchState, UiButton, VutEnvironment, Widget, WidgetScreenExt,
};
use vut_core::{IconGlyph, TextRole};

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
    pub seg_entity: Option<Entity>,
    pub tabs_entity: Option<Entity>,
    pub toggle_a: Option<Entity>,
    pub toggle_b: Option<Entity>,
    pub accordion_entity: Option<Entity>,
    pub phase_label: Option<Entity>,
    pub swipe_dot: Option<Entity>,
}

/// Spawns the clean `Editorial Light` dual-column navigation & micro-motion video showcase.
pub fn spawn_navigation_video_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();
    let tab_sig = commands.spawn(Signal::new(0_usize)).id();
    let mut actors = NavVideoActors {
        tab_sig: Some(tab_sig),
        ..NavVideoActors::default()
    };

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Relative,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(20.0)),
                row_gap: Val::Px(14.0),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Canvas),
                force_borderless: true,
                ..default()
            },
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
            Heading::title("Navigation & GPU Motion").spawn(hdr, &env);
            hdr.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Container),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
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
            column_gap: Val::Px(18.0),
            ..default()
        })
        .with_children(|cols| {
            spawn_mobile_app_navigator_column(cols, &env, tab_sig, &mut actors);
            spawn_desktop_split_and_controls_column(cols, &env, &mut actors);
        });

        // Soft touch indicator shown only during live edge-swipe back scrub
        actors.swipe_dot = Some(
            page.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-100.0),
                    top: Val::Px(-100.0),
                    width: Val::Px(34.0),
                    height: Val::Px(34.0),
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                ZIndex(400),
                BackgroundColor(Color::srgba(0.14, 0.44, 0.92, 0.24)),
                BorderColor::all(Color::srgba(0.14, 0.44, 0.92, 0.85)),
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
            width: Val::Px(436.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            overflow: Overflow::clip(),
            flex_shrink: 0.0,
            ..default()
        },
        ThemedStyle::card(2),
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

fn build_library_screen(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .pad(16.0)
        .row_gap(Val::Px(12.0))
        .bg(Color::srgb(0.968, 0.965, 0.956))
        .children((
            AppBar::new("Library").frosted(false),
            // Featured card with shared-element `.hero("studio_cover")`
            Surface::card(1)
                .fill_width()
                .row()
                .align_center()
                .pad(12.0)
                .col_gap(Val::Px(14.0))
                .enter(MotionPreset::fade_up().stagger(0))
                .children((
                    Surface::new()
                        .square(58.0)
                        .corner_radius(12.0)
                        .bg(Color::srgb(0.16, 0.44, 0.88))
                        .hero("studio_cover"),
                    Column::new().row_gap(Val::Px(4.0)).children((
                        Heading::new("Solstice Session"),
                        BodyText::muted("12 tracks · Updated today"),
                    )),
                )),
            project_list_card(
                "Acoustic Sketches",
                "6 tracks · Warm room",
                1,
                Color::srgb(0.86, 0.48, 0.24),
            ),
            project_list_card(
                "Field Recordings",
                "9 clips · Zurich",
                2,
                Color::srgb(0.18, 0.62, 0.48),
            ),
            project_list_card(
                "Mastering Bus",
                "24-bit · -14 LUFS",
                3,
                Color::srgb(0.48, 0.36, 0.78),
            ),
        ))
        .into_screen()
}

fn project_list_card(
    title: &'static str,
    meta: &'static str,
    idx: usize,
    swatch: Color,
) -> impl Widget {
    Surface::card(0)
        .fill_width()
        .row()
        .align_center()
        .pad(12.0)
        .col_gap(Val::Px(12.0))
        .enter(MotionPreset::fade_up().stagger(idx))
        .children((
            Surface::new().square(40.0).corner_radius(10.0).bg(swatch),
            Column::new()
                .row_gap(Val::Px(2.0))
                .children((BodyText::new(title), BodyText::muted(meta))),
        ))
}

fn build_project_detail_screen(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .pad(16.0)
        .row_gap(Val::Px(12.0))
        .bg(Color::srgb(0.968, 0.965, 0.956))
        .children((
            AppBar::new("Solstice Session")
                .with_back_button()
                .frosted(false),
            // Expanded shared-element `.hero("studio_cover")` banner morphs smoothly from 58x58!
            Surface::new()
                .fill_width()
                .h(128.0)
                .corner_radius(16.0)
                .pad(16.0)
                .bg(Color::srgb(0.16, 0.44, 0.88))
                .hero("studio_cover")
                .children((
                    Heading::title("Solstice Session").ink(InkRole::OnPrimary),
                    BodyText::new("48 kHz · Stereo Master").ink(InkRole::OnPrimary),
                )),
            Surface::card(1)
                .fill_width()
                .pad(14.0)
                .row_gap(Val::Px(8.0))
                .children((
                    Heading::new("Stems"),
                    BodyText::muted("1. Felt Piano   03:18"),
                    BodyText::muted("2. Upright Bass 03:18"),
                    BodyText::muted("3. Brush Kit    03:18"),
                )),
            Row::new().col_gap(Val::Px(10.0)).children((
                UiButton::solid("Play").hover_spring(),
                UiButton::soft("Share").hover_spring(),
            )),
        ))
        .into_screen()
}

fn build_share_sheet_screen(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .justify_end()
        .pad(12.0)
        .children((Surface::card(3)
            .fill_width()
            .pad(18.0)
            .row_gap(Val::Px(12.0))
            .children((
                Heading::title("Export Session"),
                BodyText::muted("Lossless FLAC · Includes tempo markers"),
                Row::between()
                    .fill_width()
                    .children((BodyText::new("Normalize"), BodyText::muted("-14 LUFS"))),
                Row::between()
                    .fill_width()
                    .children((BodyText::new("Sample rate"), BodyText::muted("48 kHz"))),
                Row::new()
                    .col_gap(Val::Px(10.0))
                    .children((UiButton::solid("Export"), UiButton::soft("Done"))),
            )),))
        .into_screen()
}

fn build_explore_screen() -> Screen {
    Column::new()
        .fill()
        .pad(16.0)
        .row_gap(Val::Px(12.0))
        .bg(Color::srgb(0.968, 0.965, 0.956))
        .children((
            AppBar::new("Explore").frosted(false),
            Surface::card(1)
                .fill_width()
                .pad(14.0)
                .row_gap(Val::Px(8.0))
                .children((
                    Heading::new("Curated Templates"),
                    BodyText::muted("Clean starting points for voice, film, and studio work."),
                )),
            Row::new().fill_width().col_gap(Val::Px(10.0)).children((
                Surface::card(0)
                    .grow(1.0)
                    .pad(14.0)
                    .children((Heading::new("Podcast"), BodyText::muted("4 channels"))),
                Surface::card(0)
                    .grow(1.0)
                    .pad(14.0)
                    .children((Heading::new("Quartet"), BodyText::muted("8 channels"))),
            )),
        ))
        .into_screen()
}

fn build_settings_tab_screen() -> Screen {
    Column::new()
        .fill()
        .pad(16.0)
        .row_gap(Val::Px(12.0))
        .bg(Color::srgb(0.968, 0.965, 0.956))
        .children((
            AppBar::new("Preferences").frosted(false),
            Surface::card(1)
                .fill_width()
                .pad(14.0)
                .row_gap(Val::Px(10.0))
                .children((
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Buffer size"), BodyText::muted("128 samples"))),
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Autosave"), BodyText::muted("Every 2 min"))),
                    Row::between()
                        .fill_width()
                        .children((BodyText::new("Reduced motion"), BodyText::muted("System"))),
                )),
        ))
        .into_screen()
}

fn spawn_desktop_split_and_controls_column(
    cols: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    actors: &mut NavVideoActors,
) {
    cols.spawn(Node {
        flex_grow: 1.0,
        height: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(16.0),
        ..default()
    })
    .with_children(|right| {
        // Top: Adaptive Desktop SplitNavigator (`FadeThrough` + clipped `HorizontalSlide`)
        let split_ent = SplitNavigator::new(
            WorkspaceRoute::Overview,
            |_ctx| {
                Column::new()
                    .fill()
                    .pad(14.0)
                    .row_gap(Val::Px(8.0))
                    .children((
                        Heading::new("Workspace"),
                        BodyText::new("Overview"),
                        BodyText::muted("Metrics"),
                        BodyText::muted("Inspector"),
                    ))
                    .into_screen()
            },
            |route, _ctx| match route {
                WorkspaceRoute::Overview => Column::new()
                    .fill()
                    .pad(18.0)
                    .row_gap(Val::Px(10.0))
                    .bg(Color::srgb(0.975, 0.973, 0.966))
                    .children((
                        Heading::title("Overview"),
                        BodyText::muted(
                            "Split detail updates smoothly without reloading the sidebar.",
                        ),
                        Row::new().col_gap(Val::Px(12.0)).children((
                            stat_chip("Latency", "2.4 ms"),
                            stat_chip("Voices", "32"),
                            stat_chip("Headroom", "-6 dB"),
                        )),
                    ))
                    .into_screen(),
                WorkspaceRoute::Metrics => Column::new()
                    .fill()
                    .pad(18.0)
                    .row_gap(Val::Px(10.0))
                    .bg(Color::srgb(0.975, 0.973, 0.966))
                    .children((
                        Heading::title("Live Metrics"),
                        BodyText::muted(
                            "Two-phase fade-through keeps text crisp with zero overlap.",
                        ),
                        Row::new().col_gap(Val::Px(12.0)).children((
                            stat_chip("Frame p50", "0.9 ms"),
                            stat_chip("SIMD Lanes", "4x f32"),
                            stat_chip("Idle Rate", "0 Hz"),
                        )),
                    ))
                    .into_screen(),
                WorkspaceRoute::Inspector => Column::new()
                    .fill()
                    .pad(18.0)
                    .row_gap(Val::Px(10.0))
                    .bg(Color::srgb(0.975, 0.973, 0.966))
                    .children((
                        AppBar::new("Node Inspector")
                            .with_back_button()
                            .frosted(false),
                        BodyText::muted(
                            "Lateral drill-down stays clipped cleanly inside the detail pane.",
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
        .master_width_px(185.0)
        .transition(PageTransitionSpec::fade_through())
        .fill_width()
        .grow(1.15)
        .spawn(right, env);
        actors.split_nav = Some(split_ent);

        // Bottom: Gliding indicators, spring switches, rotating accordion, and GPU shimmer/spinners
        let mut card = right.spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(18.0)),
                row_gap: Val::Px(12.0),
                ..default()
            },
            ThemedStyle::card(1),
        ));
        card.with_children(|c| {
            c.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                ..default()
            })
            .with_children(|top_row| {
                Heading::new("Gliding Indicators & Springs").spawn(top_row, env);
                actors.seg_entity = Some(
                    SegmentedControl::new(&["Day", "Studio", "Notifications"])
                        .initial(0)
                        .w(320.0)
                        .spawn(top_row, env),
                );
            });

            actors.tabs_entity = Some(
                Tabs::new(&["General", "Timing", "Output"])
                    .start_index(0)
                    .children((
                        BodyText::muted("General workspace settings and snap grid."),
                        BodyText::muted("Critically damped springs with reduced-motion support."),
                        BodyText::muted("Hardware Vulkan surfaces and HiDPI scaling."),
                    ))
                    .spawn(c, env),
            );

            c.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(18.0),
                align_items: AlignItems::FlexStart,
                ..default()
            })
            .with_children(|bot| {
                // Spring ToggleSwitches
                bot.spawn(Node {
                    flex_grow: 1.35,
                    flex_basis: Val::Px(0.0),
                    min_width: Val::Px(195.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    ..default()
                })
                .with_children(|sw_col| {
                    actors.toggle_a = Some(
                        ToggleSwitch::new("Snap to grid")
                            .full_width(true)
                            .start_on(true)
                            .spawn(sw_col, env),
                    );
                    actors.toggle_b = Some(
                        ToggleSwitch::new("Auto crossfade")
                            .full_width(true)
                            .start_on(false)
                            .spawn(sw_col, env),
                    );
                });

                // Rotating-chevron Accordion
                actors.accordion_entity = Some(
                    Accordion::new("Advanced options")
                        .expanded(false)
                        .grow(1.1)
                        .children((BodyText::muted("Dither: TPDF · Oversampling: 2x"),))
                        .spawn(bot, env),
                );

                // Pure-GPU SDF Shimmer skeletons + GPU RoundedArc & Linear Spinners
                bot.spawn(Node {
                    flex_grow: 0.9,
                    flex_basis: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|gpu_col| {
                    gpu_col
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(10.0),
                            ..default()
                        })
                        .with_children(|sp_row| {
                            Spinner::circular().size(24.0).spawn(sp_row, env);
                            Spinner::linear().size(120.0).spawn(sp_row, env);
                        });
                    Skeleton::line(Val::Percent(92.0)).spawn(gpu_col, env);
                    Skeleton::line(Val::Percent(68.0)).spawn(gpu_col, env);
                });
            });
        });
    });
}

fn stat_chip(label: &'static str, val: &'static str) -> impl Widget {
    Surface::sunken()
        .pad(12.0)
        .row_gap(Val::Px(2.0))
        .children((BodyText::muted(label), Heading::new(val)))
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct NavVideoParams<'w, 's> {
    actors: Option<Res<'w, NavVideoActors>>,
    seg_q: Query<'w, 's, &'static mut SegmentedControlState>,
    children_q: Query<'w, 's, &'static Children>,
    toggle_q: Query<'w, 's, &'static ToggleSwitchState>,
    text_q: Query<'w, 's, &'static mut Text>,
    node_q: Query<'w, 's, &'static mut Node>,
    touch_writer: MessageWriter<'w, TouchInput>,
    bumper: MessageWriter<'w, vut::FocusBumperStep>,
    focus_mgr: ResMut<'w, vut::FocusManager>,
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
            n.left = Val::Px(pt.x - 17.0);
            n.top = Val::Px(pt.y - 17.0);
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
    let seg_ent = act.seg_entity;
    let tabs_ent = act.tabs_entity;
    let tog_a = act.toggle_a;
    let tog_b = act.toggle_b;
    let acc_ent = act.accordion_entity;

    // 1. Mobile/App Navigator choreography
    match vframe {
        1 => set_phase_text(p, "Staggered Entrance & Gliding Pill"),
        46 => {
            set_phase_text(p, "HorizontalSlide Push + 2D Hero Morph");
            if let Some(nav) = app_nav {
                commands.nav_push(nav, AppDemoRoute::ProjectDetail);
            }
        }
        106 => {
            set_phase_text(p, "VerticalSheet Modal Route (transition_for)");
            if let Some(nav) = app_nav {
                commands.nav_push(nav, AppDemoRoute::ShareSheet);
            }
        }
        148 => {
            set_phase_text(p, "Sheet Pop + Split HorizontalSlide");
            if let Some(nav) = app_nav {
                commands.nav_pop(nav);
            }
        }
        178..=214 => {
            set_phase_text(p, "Interactive Touch Edge-Swipe Back");
            let u = (vframe - 178) as f32 / 36.0;
            let eased = u * u * (3.0 - 2.0 * u);
            let pos = Vec2::new(26.0 + eased * 245.0, 420.0);
            move_swipe_dot(p, Some(pos));
            let phase = if vframe == 178 {
                TouchPhase::Started
            } else if vframe == 214 {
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
            if vframe == 214 {
                move_swipe_dot(p, None);
            }
        }
        248 => {
            set_phase_text(p, "SharedAxisX Tab Switch + Gliding NavBar");
            if let Some(sig) = tab_sig {
                commands.set_signal(sig, 1_usize);
            }
        }
        284 => {
            if let Some(sig) = tab_sig {
                commands.set_signal(sig, 2_usize);
            }
        }
        318 => {
            set_phase_text(p, "Reverse SharedAxisX Tab Return");
            if let Some(sig) = tab_sig {
                commands.set_signal(sig, 0_usize);
            }
        }
        _ => {}
    }

    // 2. Desktop SplitNavigator choreography
    match vframe {
        72 => {
            if let Some(sn) = split_nav {
                commands.nav_replace_with(
                    sn,
                    WorkspaceRoute::Metrics,
                    PageTransitionSpec::fade_through(),
                );
            }
        }
        152 => {
            if let Some(sn) = split_nav {
                commands.nav_push_with(
                    sn,
                    WorkspaceRoute::Inspector,
                    PageTransitionSpec::horizontal_slide(),
                );
            }
        }
        228 => {
            if let Some(sn) = split_nav {
                commands.nav_pop(sn);
            }
        }
        _ => {}
    }

    // 3. SegmentedControl GPU sliding pill (across variable-width labels!)
    if let Some(seg) = seg_ent
        && let Ok(mut st) = p.seg_q.get_mut(seg)
    {
        match vframe {
            32 | 306 => st.active = 1,
            132 => st.active = 2,
            236 => st.active = 0,
            _ => {}
        }
    }

    // 4. Tabs GPU sliding bottom underline + directional content slide
    if matches!(vframe, 84 | 192 | 296)
        && let Some(tabs) = tabs_ent
    {
        vut::set_focus(&mut p.focus_mgr, commands, tabs);
        p.bumper.write(vut::FocusBumperStep { delta: 1 });
    }

    // 5. ToggleSwitch GPU spring thumb + OKLab track color
    for &(trigger_f, target_opt) in &[(58_u32, tog_b), (164, tog_a), (266, tog_a), (312, tog_b)] {
        if vframe == trigger_f
            && let Some(tog) = target_opt
            && p.toggle_q.get(tog).is_ok()
        {
            commands
                .entity(tog)
                .trigger(|target| vut::FocusActivate { target });
        }
    }

    // 6. Accordion smooth rotating chevron + body entrance
    if matches!(vframe, 96 | 258)
        && let Some(acc) = acc_ent
        && let Ok(kids) = p.children_q.get(acc)
        && let Some(&hdr_ent) = kids.first()
    {
        commands
            .entity(hdr_ent)
            .trigger(|target| vut::FocusActivate { target });
    }
}
