//! Showcase scene for VUT's multi-tab `Navigator`, adaptive Master–Detail `SplitNavigator`,
//! interactive `Breadcrumb`, and nested inspector `Navigator` (`14_adaptive_navigator_suite.png`).

use bevy::prelude::*;
use vut::{
    AppBar, BodyText, ButtonShape, Column, HasModifier, Heading, IconGlyph, ListTile,
    ListTileTrailing, NavItem, NavigationRail, Navigator, PageTransitionSpec, RouteContext,
    RouteStack, Row, Screen, ScrollView, Signal, Slider, SplitLayoutMode, SplitNavigator, Surface,
    ToggleSwitch, UiButton, VutEnvironment, Widget, WidgetNavigatorExt, WidgetScreenExt, vut,
    widgets::breadcrumb::Breadcrumb,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum ShowcaseTabRoute {
    Sessions,
    Routing,
    Preferences,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ShowcaseSessionRoute {
    RootList,
    SessionDetail(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ShowcaseInspectorRoute {
    EnvelopeGuard,
    Modulation,
}

/// Spawns a full-resolution (`1440x900`) desktop adaptive navigation composition over a 2D backdrop.
pub fn spawn_navigator_showcase_scene(commands: &mut Commands<'_, '_>, camera: Entity) {
    let tab_sig = commands.spawn(Signal::new(0_usize)).id();
    let dirty_sig = commands.spawn(Signal::new(true)).id();
    let env = VutEnvironment::default();

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                padding: UiRect::all(Val::Px(14.0)),
                column_gap: Val::Px(12.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(root).with_children(|shell| {
        NavigationRail::new(vec![
            NavItem::vector(IconGlyph::Layers, "Sessions"),
            NavItem::vector(IconGlyph::Sliders, "Matrix"),
            NavItem::vector(IconGlyph::Check, "Prefs"),
        ])
        .bind(tab_sig)
        .spawn(shell, &env);

        Navigator::with_tabs(
            ShowcaseTabRoute::Sessions,
            [ShowcaseTabRoute::Routing, ShowcaseTabRoute::Preferences],
            move |tab_route, _ctx| match *tab_route {
                ShowcaseTabRoute::Sessions => {
                    let hydrated = RouteStack::from_routes(
                        ShowcaseSessionRoute::RootList,
                        [ShowcaseSessionRoute::SessionDetail(0)],
                    );
                    SplitNavigator::from_stack(
                        hydrated,
                        build_session_master,
                        move |s_route, s_ctx| build_session_detail(s_route, s_ctx, dirty_sig),
                    )
                    .initial_mode(SplitLayoutMode::SideBySide)
                    .master_width_px(340.0)
                    .corner_radius(14.0)
                    .into_screen()
                }
                ShowcaseTabRoute::Routing => Heading::title("Audio Matrix").into_screen(),
                ShowcaseTabRoute::Preferences => Heading::title("Preferences").into_screen(),
            },
        )
        .bind_tab(tab_sig)
        .flex_grow(1.0)
        .spawn(shell, &env);
    });
}

fn build_session_master(ctx: RouteContext) -> Screen {
    let nav = ctx.navigator();
    vut! {
        Column { fill, gap_rem: 0.6 } [
            AppBar::new("Sessions")
                .frosted(true),
            ScrollView { flex_grow: 1.0, pad_rem: 0.75, gap_rem: 0.55 } [
                ListTile::new("s0", "Northern Horizon")
                    .subtitle("118 BPM · 12 tracks")
                    .icon(IconGlyph::Layers)
                    .trailing(ListTileTrailing::Chevron)
                    .hero_tag("session_hero_0")
                    .on_nav_push_dedup(nav, ShowcaseSessionRoute::SessionDetail(0)),
                ListTile::new("s1", "Cobalt Pulse")
                    .subtitle("128 BPM · Live set")
                    .icon(IconGlyph::Sliders)
                    .trailing(ListTileTrailing::Chevron)
                    .on_nav_push_dedup(nav, ShowcaseSessionRoute::SessionDetail(1)),
                ListTile::new("s2", "Quiet Harbor")
                    .subtitle("92 BPM · Ambient")
                    .icon(IconGlyph::Home)
                    .trailing(ListTileTrailing::Chevron)
                    .on_nav_push_dedup(nav, ShowcaseSessionRoute::SessionDetail(2))
            ]
        ]
    }
    .into_screen()
}

fn build_session_detail(
    route: &ShowcaseSessionRoute,
    ctx: RouteContext,
    dirty_sig: Entity,
) -> Screen {
    let split_nav = ctx.navigator();
    match *route {
        ShowcaseSessionRoute::RootList => Heading::title("Select a Session").into_screen(),
        ShowcaseSessionRoute::SessionDetail(idx) => {
            let session_title = match idx {
                0 => "Northern Horizon",
                1 => "Cobalt Pulse",
                _ => "Quiet Harbor",
            };
            let bc = Breadcrumb::new(&["Workspace", "Sessions", session_title])
                .bind_navigator(split_nav);
            let nested = Navigator::new(
                ShowcaseInspectorRoute::EnvelopeGuard,
                move |ins_route, ins_ctx| {
                    let in_nav = ins_ctx.navigator();
                    match *ins_route {
                        ShowcaseInspectorRoute::EnvelopeGuard => {
                            let cutoff = Slider::new("Filter Cutoff")
                                .initial_value(0.68)
                                .with_label(true)
                                .with_value_readout(true)
                                .state_key(ins_ctx.scoped_state_key("cutoff"));
                            let guard_sw = ToggleSwitch::new("Unsaved Changes")
                                .start_on(true)
                                .bind(dirty_sig);
                            vut! {
                                Column { fill, gap_rem: 0.85, pad_rem: 0.5 } [
                                    Heading::title("Envelope"),
                                    cutoff,
                                    guard_sw,
                                    Row::center() { gap_rem: 0.6 } [
                                        UiButton::solid("Modulation")
                                            .shape(ButtonShape::Pill)
                                            .on_nav_push(in_nav, ShowcaseInspectorRoute::Modulation),
                                        UiButton::outline("Forward")
                                            .shape(ButtonShape::Pill)
                                            .disabled(!ins_ctx.can_go_forward())
                                            .on_nav_forward(in_nav)
                                    ]
                                ]
                            }
                            .guard_pop_signal(true, dirty_sig)
                            .into_screen()
                        }
                        ShowcaseInspectorRoute::Modulation => vut! {
                            Column { fill, gap_rem: 0.6 } [
                                AppBar::new("Modulation").with_back_button(),
                                BodyText::muted("LFO 1 → Cutoff (+0.42)")
                            ]
                        }
                        .into_screen(),
                    }
                },
            )
            .transition(PageTransitionSpec::shared_axis_scale());

            let card = Surface::glass(2)
                .pad_rem(1.0)
                .gap_rem(0.75)
                .children((nested,))
                .flex_grow(1.0);

            vut! {
                Column { fill, pad_rem: 0.85, gap_rem: 0.75 } [
                    AppBar::new(session_title)
                        .frosted(true)
                        .hero_tag("session_hero_0"),
                    bc,
                    card
                ]
            }
            .into_screen()
        }
    }
}
