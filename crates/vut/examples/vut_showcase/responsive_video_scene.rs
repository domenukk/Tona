//! 60 FPS responsive window-drag, book-foldable open/close, safe-area, and text-scale showcase
//! (`video-responsive` -> `video_09_responsive_fold_dpi.mp4`).
//!
//! Drives a single live `AdaptiveScaffold` + `SplitNavigator` + `Grid::auto_fit` + container-query
//! `ResponsiveStack` through:
//! 1. Wide desktop (`1280 dp`: `Sidebar` + `SideBySide` split + `3`-column card grid, settled idle)
//! 2. Continuous window drag down to a single-column narrow window (`392 dp`: `Sidebar` -> `Rail`
//!    -> `BottomBar`, `3 -> 2 -> 1` column GPU FLIP reflow, preserved route & tab state)
//! 3. Unfolding into a two-leaf book foldable (`920 dp @ 2.2x` with a `24 dp` vertical hinge
//!    crease: compact `Rail` + hinge-aligned `SplitNavigator` with zero controls on the crease)
//! 4. Closing the fold onto a compact phone cover screen (`404 dp` with top/bottom safe areas)
//! 5. Expanding to a landscape tablet (`1060 dp`) with a live `1.2x` text scale boost.

use bevy::prelude::*;
use vut::{
    A11yPreferencesRes, AdaptiveScaffold, AdaptiveScaffoldState, BodyText, Column, Grid, GridState,
    HasModifier, Heading, HostInsets, InkRole, NavItem, NavigatorCommandsExt, RadiusRole,
    RouteContext, Row, Screen, SegmentedControl, Signal, SignalCommandsExt, SplitLayoutMode,
    SplitNavigator, Surface, SurfaceRole, SvgIcon, ThemedStyle, ToggleSwitch, ViewportMetricsRes,
    VutEnvironment, Widget, WidgetScreenExt,
};
use vut_core::{
    AdaptiveNavMode, DisplayFold, FoldPosture, IconGlyph, SafeAreaInsets, TextRole, ViewportMetrics,
};

const STAGE_W: f32 = 1440.0;
const STAGE_PAD_X: f32 = 24.0;
const HINGE_W_DP: f32 = 24.0;

const SVG_WAVE: &str = concat!(
    "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' ",
    "stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'>",
    "<path d='M3 12h3l2.5-6 4 12 3-8 2 2H21'/></svg>"
);
const SVG_LAYERS: &str = concat!(
    "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' ",
    "stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'>",
    "<path d='M12 3L2 8l10 5 10-5-10-5z'/><path d='M2 13l10 5 10-5'/><path d='M2 18l10 5 10-5'/></svg>"
);
const SVG_COMPASS: &str = concat!(
    "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' ",
    "stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'>",
    "<circle cx='12' cy='12' r='9'/><path d='M15.5 8.5l-2 5-5 2 2-5 5-2z'/></svg>"
);
const SVG_SUN: &str = concat!(
    "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' ",
    "stroke='currentColor' stroke-width='2' stroke-linecap='round'>",
    "<circle cx='12' cy='12' r='4'/>",
    "<path d='M12 2v3M12 19v3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1L7 17M17 7l2.1-2.1'/></svg>"
);
const SVG_GRID: &str = concat!(
    "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' ",
    "stroke='currentColor' stroke-width='2' stroke-linejoin='round'>",
    "<rect x='3' y='3' width='7' height='7' rx='1.5'/><rect x='14' y='3' width='7' height='7' rx='1.5'/>",
    "<rect x='3' y='14' width='7' height='7' rx='1.5'/><rect x='14' y='14' width='7' height='7' rx='1.5'/></svg>"
);
const SVG_BOLT: &str = concat!(
    "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' ",
    "stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'>",
    "<path d='M13 2L4 14h7l-1 8 9-12h-7l1-8z'/></svg>"
);

#[derive(Debug, Clone, PartialEq, Eq)]
enum StudioRoute {
    Workspace,
    FieldSession,
}

/// Entity handles driven smoothly across `video_09_responsive_fold_dpi.mp4`.
#[derive(Resource, Debug, Default)]
pub struct ResponsiveVideoActors {
    pub device_frame: Option<Entity>,
    pub scaffold: Option<Entity>,
    pub split_nav: Option<Entity>,
    pub tab_sig: Option<Entity>,
    pub hinge_overlay: Option<Entity>,
    pub notch_pill: Option<Entity>,
    pub home_pill: Option<Entity>,
    pub status_label: Option<Entity>,
}

fn project_card(svg: &'static str, title: &'static str, meta: &'static str) -> impl Widget {
    Surface::card(1)
        .radius_role(RadiusRole::Lg)
        .pad(14.0)
        .children((Column::new().fill_width().gap(8.0).children((
            Row::new().align_center().gap(10.0).children((
                SvgIcon::new(svg, 18.0).ink(InkRole::Accent),
                BodyText::new(title),
            )),
            BodyText::muted(meta),
        )),))
}

fn master_item(title: &'static str, sub: &'static str, selected: bool) -> impl Widget {
    let base = if selected {
        Surface::card(2).radius_role(RadiusRole::Md)
    } else {
        Surface::card(0).radius_role(RadiusRole::Md)
    };
    base.fill_width()
        .padding(UiRect::axes(Val::Px(12.0), Val::Px(10.0)))
        .children((Column::new()
            .fill_width()
            .gap(3.0)
            .children((BodyText::new(title), BodyText::muted(sub))),))
}

fn build_studio_master(_ctx: RouteContext) -> Screen {
    Column::new()
        .fill()
        .padding(UiRect::all(Val::Px(14.0)))
        .gap(8.0)
        .children((
            Heading::new("Collections"),
            master_item("Field Notes", "12 clips · synced", true),
            master_item("Color Study", "8 palettes", false),
            master_item("Acoustic Room", "4 impulses", false),
            master_item("Travel Log", "19 photos", false),
        ))
        .into_screen()
}

fn build_studio_detail(route: &StudioRoute, _ctx: RouteContext) -> Screen {
    let (heading, subtitle) = match *route {
        StudioRoute::Workspace => ("Overview", "Updated 2m ago"),
        StudioRoute::FieldSession => ("Field Notes", "12 clips · 48 kHz"),
    };
    Column::new()
        .fill()
        .padding(UiRect::all(Val::Px(16.0)))
        .gap(12.0)
        .children((
            Row::new()
                .fill_width()
                .responsive_row(430.0)
                .justify_between()
                .gap(10.0)
                .children((
                    Column::new()
                        .gap(2.0)
                        .children((Heading::new(heading), BodyText::muted(subtitle))),
                    Row::new().align_center().gap(10.0).children((
                        SegmentedControl::new(&["All", "Pinned", "Recent"]).initial(0),
                        ToggleSwitch::new("Sync").start_on(true),
                    )),
                )),
            Grid::auto_fit(185.0)
                .max_columns(3)
                .gap(12.0)
                .animate_reflow(true)
                .children((
                    project_card(SVG_WAVE, "Harbor Dawn", "02:14 · Stereo"),
                    project_card(SVG_LAYERS, "Warm Tape", "3 stems · Ready"),
                    project_card(SVG_COMPASS, "North Ridge", "04:08 · Binaural"),
                    project_card(SVG_SUN, "Golden Hour", "LUT + curves"),
                    project_card(SVG_GRID, "Contact Sheet", "24 frames"),
                    project_card(SVG_BOLT, "Low Power", "0 Hz idle"),
                )),
        ))
        .into_screen()
}

/// Spawns the clean `Editorial Light` live responsive, foldable, and scale video showcase.
pub fn spawn_responsive_video_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();
    let tab_sig = commands.spawn(Signal::new(0_usize)).id();
    let mut actors = ResponsiveVideoActors {
        tab_sig: Some(tab_sig),
        ..default()
    };

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Relative,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(STAGE_PAD_X), Val::Px(18.0)),
                row_gap: Val::Px(14.0),
                ..default()
            },
            BackgroundColor(Color::srgb(0.892, 0.887, 0.875)),
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(root).with_children(|stage| {
        // Minimal top status row with tabular numeric readout pill.
        stage
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|hdr| {
                Heading::title("Responsive Layout, Fold & Scale").spawn(hdr, &env);
                hdr.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                        min_width: Val::Px(360.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Surface),
                        radius: Some(RadiusRole::Full),
                        force_borderless: true,
                        ..default()
                    },
                ))
                .with_children(|pill| {
                    actors.status_label = Some(
                        pill.spawn((
                            Text::new("Desktop 1280 dp · Sidebar · 3 cols"),
                            vut::tabular_text_font(12.5),
                            ThemedStyle::text(TextRole::Label, InkRole::Accent),
                        ))
                        .id(),
                    );
                });
            });

        // Centered stage anchoring the single live resizable application frame.
        stage
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|center| {
                let frame = center
                    .spawn((
                        Node {
                            position_type: PositionType::Relative,
                            width: Val::Px(1280.0),
                            height: Val::Px(760.0),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        ThemedStyle {
                            surface: Some(SurfaceRole::Surface),
                            radius: Some(RadiusRole::Xl),
                            elevation: Some(2),
                            force_borderless: true,
                            ..default()
                        },
                    ))
                    .id();
                actors.device_frame = Some(frame);

                center.commands().entity(frame).with_children(|win| {
                    let nav_items = vec![
                        NavItem::vector(IconGlyph::Home, "Home"),
                        NavItem::vector(IconGlyph::Search, "Explore"),
                        NavItem::vector(IconGlyph::Sliders, "Studio"),
                        NavItem::vector(IconGlyph::Check, "Tasks"),
                    ];
                    let scaffold_ent = AdaptiveScaffold::new(
                        nav_items,
                        SplitNavigator::new(
                            StudioRoute::Workspace,
                            build_studio_master,
                            build_studio_detail,
                        )
                        .initial_mode(SplitLayoutMode::SideBySide)
                        .breakpoint_px(700.0)
                        .master_width_px(244.0)
                        .transition(vut_core::PageTransitionSpec::fade_through())
                        .fill(),
                    )
                    .bind(tab_sig)
                    .sidebar_width(154.0)
                    .frosted(false)
                    .spawn(win, &env);
                    actors.scaffold = Some(scaffold_ent);

                    // Soft borderless crease shade shown strictly during the book-fold phase.
                    actors.hinge_overlay = Some(
                        win.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(448.0),
                                top: Val::Px(0.0),
                                width: Val::Px(HINGE_W_DP),
                                height: Val::Percent(100.0),
                                display: Display::None,
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.10, 0.12, 0.18, 0.065)),
                            Pickable::IGNORE,
                        ))
                        .id(),
                    );

                    // Subtle phone camera capsule + home gesture bar shown during phone cover phase.
                    actors.notch_pill = Some(
                        win.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(160.0),
                                top: Val::Px(8.0),
                                width: Val::Px(84.0),
                                height: Val::Px(18.0),
                                display: Display::None,
                                border_radius: BorderRadius::all(Val::Px(99.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.08, 0.09, 0.13, 0.82)),
                            Pickable::IGNORE,
                        ))
                        .id(),
                    );
                    actors.home_pill = Some(
                        win.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(146.0),
                                bottom: Val::Px(5.0),
                                width: Val::Px(108.0),
                                height: Val::Px(4.0),
                                display: Display::None,
                                border_radius: BorderRadius::all(Val::Px(99.0)),
                                ..default()
                            },
                            ZIndex(4),
                            BackgroundColor(Color::srgba(0.10, 0.12, 0.16, 0.28)),
                            Pickable::IGNORE,
                        ))
                        .id(),
                    );
                });
            });
    });

    commands.insert_resource(actors);
}

#[inline]
fn smoothstep(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * smoothstep(t)
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct ResponsiveVideoParams<'w, 's> {
    pub actors: Option<ResMut<'w, ResponsiveVideoActors>>,
    pub viewport: ResMut<'w, ViewportMetricsRes>,
    pub host_insets: ResMut<'w, HostInsets>,
    pub a11y: ResMut<'w, A11yPreferencesRes>,
    pub rem: ResMut<'w, bevy::text::RemSize>,
    pub nodes: Query<'w, 's, &'static mut Node>,
    pub texts: Query<'w, 's, &'static mut Text>,
    pub scaffolds: Query<'w, 's, &'static AdaptiveScaffoldState>,
    pub splits: Query<'w, 's, (Entity, &'static vut::SplitNavigatorHost)>,
    pub grids: Query<'w, 's, &'static GridState>,
}

struct FrameTarget {
    width: f32,
    height: f32,
    dpr: f32,
    fold_book: bool,
    phone_safe: bool,
    text_scale: f32,
    stage_name: &'static str,
}

fn evaluate_timeline(f: u32) -> FrameTarget {
    match f {
        0..=45 => FrameTarget {
            width: 1280.0,
            height: 760.0,
            dpr: 1.0,
            fold_book: false,
            phone_safe: false,
            text_scale: 1.0,
            stage_name: "Desktop",
        },
        46..=150 => {
            let t = (f - 46) as f32 / 104.0;
            FrameTarget {
                width: lerp(1280.0, 396.0, t),
                height: 760.0,
                dpr: 1.0,
                fold_book: false,
                phone_safe: false,
                text_scale: 1.0,
                stage_name: "Window Resize",
            }
        }
        151..=185 => FrameTarget {
            width: 396.0,
            height: 760.0,
            dpr: 1.0,
            fold_book: false,
            phone_safe: false,
            text_scale: 1.0,
            stage_name: "Compact Window",
        },
        186..=222 => {
            let t = (f - 186) as f32 / 36.0;
            let w = lerp(396.0, 920.0, t);
            FrameTarget {
                width: w,
                height: 760.0,
                dpr: 2.2,
                fold_book: w >= 820.0,
                phone_safe: false,
                text_scale: 1.0,
                stage_name: "Foldable Open",
            }
        }
        223..=265 => FrameTarget {
            width: 920.0,
            height: 760.0,
            dpr: 2.2,
            fold_book: true,
            phone_safe: false,
            text_scale: 1.0,
            stage_name: "Foldable Book",
        },
        266..=292 => {
            let t = (f - 266) as f32 / 26.0;
            let w = lerp(920.0, 404.0, t);
            FrameTarget {
                width: w,
                height: lerp(760.0, 772.0, t),
                dpr: 2.5,
                fold_book: false,
                phone_safe: w <= 460.0,
                text_scale: 1.0,
                stage_name: "Fold Closed",
            }
        }
        293..=318 => FrameTarget {
            width: 404.0,
            height: 772.0,
            dpr: 2.5,
            fold_book: false,
            phone_safe: true,
            text_scale: 1.0,
            stage_name: "Phone Cover",
        },
        _ => {
            let t = ((f - 319) as f32 / 18.0).clamp(0.0, 1.0);
            FrameTarget {
                width: lerp(404.0, 1120.0, t),
                height: lerp(772.0, 760.0, t),
                dpr: 2.0,
                fold_book: false,
                phone_safe: false,
                text_scale: lerp(1.0, 1.18, t),
                stage_name: "Tablet 1.2x Text",
            }
        }
    }
}

/// Steps the 60 FPS responsive, foldable hinge, safe-area, and text-scale choreography.
pub fn step_responsive_video(
    f: u32,
    p: &mut ResponsiveVideoParams<'_, '_>,
    commands: &mut Commands,
) {
    let Some(actors) = p.actors.as_deref_mut() else {
        return;
    };
    if actors.split_nav.is_none()
        && let Some((ent, _)) = p.splits.iter().next()
    {
        actors.split_nav = Some(ent);
    }

    // Select Tab 1 ("Explore") and push `FieldSession` early, then tap Tab 2 ("Studio") on the
    // closed phone cover bar to demonstrate silky capsule gliding alongside zero-drift resizing.
    if f == 8 {
        if let Some(sig) = actors.tab_sig {
            commands.set_signal(sig, 1_usize);
        }
        if let Some(split) = actors.split_nav {
            commands.nav_push(split, StudioRoute::FieldSession);
        }
    } else if f == 302
        && let Some(sig) = actors.tab_sig
    {
        commands.set_signal(sig, 2_usize);
    }

    let tgt = evaluate_timeline(f);
    let w_round = tgt.width.round();
    let h_round = tgt.height.round();

    if let Some(frame_ent) = actors.device_frame
        && let Ok(mut n) = p.nodes.get_mut(frame_ent)
    {
        let want_w = Val::Px(w_round);
        let want_h = Val::Px(h_round);
        if n.as_ref().width != want_w {
            n.width = want_w;
        }
        if n.as_ref().height != want_h {
            n.height = want_h;
        }
    }

    let safe = if tgt.phone_safe {
        SafeAreaInsets {
            top: 32.0,
            right: 0.0,
            bottom: 16.0,
            left: 0.0,
        }
    } else {
        SafeAreaInsets::default()
    };

    // Place vertical book hinge cleanly at the inner frame center (`STAGE_W * 0.5`).
    let frame_left = (STAGE_W - w_round) * 0.5;
    let local_hinge_x = (w_round * 0.5 - HINGE_W_DP * 0.5).round();
    let fold = tgt.fold_book.then(|| {
        DisplayFold::vertical(
            frame_left + local_hinge_x,
            HINGE_W_DP,
            h_round,
            FoldPosture::HalfOpened,
            true,
        )
    });

    if p.host_insets.as_ref().safe_area != safe || p.host_insets.as_ref().fold != fold {
        p.host_insets.safe_area = safe;
        p.host_insets.fold = fold;
    }

    let mut next_vp = ViewportMetrics::from_logical(w_round, h_round, tgt.dpr);
    next_vp.safe_area = safe;
    next_vp.fold = fold;
    if p.viewport.as_ref().0 != next_vp {
        p.viewport.0 = next_vp;
    }

    if (p.a11y.as_ref().0.text_scale - tgt.text_scale).abs() > 0.01 {
        p.a11y.0.text_scale = tgt.text_scale;
        let q_rem = vut_core::compute_fluid_rem_size(&next_vp, tgt.text_scale);
        if (p.rem.as_ref().0 - q_rem).abs() > 0.05 {
            p.rem.0 = q_rem;
        }
    }

    // Sync subtle physical hinge & phone cutout guides.
    if let Some(h_ent) = actors.hinge_overlay
        && let Ok(mut n) = p.nodes.get_mut(h_ent)
    {
        let disp = if tgt.fold_book {
            Display::Flex
        } else {
            Display::None
        };
        if n.as_ref().display != disp {
            n.display = disp;
        }
        let lx = Val::Px(local_hinge_x);
        if n.as_ref().left != lx {
            n.left = lx;
        }
    }
    let phone_disp = if tgt.phone_safe {
        Display::Flex
    } else {
        Display::None
    };
    if let Some(np) = actors.notch_pill
        && let Ok(mut n) = p.nodes.get_mut(np)
    {
        if n.as_ref().display != phone_disp {
            n.display = phone_disp;
        }
        n.left = Val::Px(((w_round - 84.0) * 0.5).round());
    }
    if let Some(hp) = actors.home_pill
        && let Ok(mut n) = p.nodes.get_mut(hp)
    {
        if n.as_ref().display != phone_disp {
            n.display = phone_disp;
        }
        n.left = Val::Px(((w_round - 108.0) * 0.5).round());
    }

    // Update top status pill with real live topology & column count.
    if let Some(lbl) = actors.status_label
        && let Ok(mut txt) = p.texts.get_mut(lbl)
    {
        let nav_str = match actors.scaffold.map(|s| p.scaffolds.get(s)) {
            Some(Ok(st)) => match st.mode {
                AdaptiveNavMode::Sidebar => "Sidebar",
                AdaptiveNavMode::Rail => "Rail",
                AdaptiveNavMode::BottomBar => "Bottom Bar",
            },
            _ => "Sidebar",
        };
        let cols = p.grids.iter().next().map_or(3, |g| g.columns.max(1));
        let col_word = if cols == 1 { "col" } else { "cols" };
        let split_tag = p
            .splits
            .iter()
            .next()
            .map_or("", |(_, sh)| match sh.breakpoint.mode {
                SplitLayoutMode::SideBySide if tgt.fold_book => " · Hinge Split",
                SplitLayoutMode::SideBySide => " · 2-Pane",
                SplitLayoutMode::Stacked => "",
            });
        let summary = format!(
            "{} {:>4.0} dp · {nav_str}{split_tag} · {cols} {col_word}",
            tgt.stage_name, w_round
        );
        if txt.as_ref().0 != summary {
            txt.0 = summary;
        }
    }
}
