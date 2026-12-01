//! Game front-end menu & loadout flow powered by [`Navigator`] with `SharedAxisScale` depth
//! transitions, keyboard/gamepad focus restoration across unmounted screens, and `Navigated`
//! telemetry observers.
//!
//! Run interactively on desktop:
//!   `cargo run -p vut --example navigator_game_menus --features desktop,x11,glass,gamepad`
//!
//! Run automated headless verification:
//!   `cargo run -p vut --example navigator_game_menus -- --headless`

#![forbid(unsafe_code)]

use core::time::Duration;

use bevy::prelude::*;
use vut::{
    AppBar, BodyText, ButtonShape, Column, FocusManager, HasModifier, Heading, Navigated,
    Navigator, NavigatorCommandsExt, NavigatorState, PageTransitionSpec, RouteContext, RouteSlot,
    Row, Screen, Surface, UiButton, VutEnvironment, VutGamePlugin, Widget, WidgetExt,
    WidgetNavigatorExt, WidgetScreenExt, set_focus, vut,
};

const STEP_DT_SECS: f32 = 1.0 / 60.0;
const SETTLE_TICKS: usize = 45;
#[cfg(feature = "desktop")]
const GAME_WINDOW_W: u32 = 1024;
#[cfg(feature = "desktop")]
const GAME_WINDOW_H: u32 = 640;

#[derive(Debug, Clone, PartialEq, Eq)]
enum MenuRoute {
    Title,
    SectorSelect,
    Loadout { sector_id: u8 },
    ActiveBriefing { sector_id: u8 },
    VideoAudioOptions,
}

#[derive(Resource, Debug, Default)]
struct RouteHistoryLog {
    events: Vec<(MenuRoute, usize)>,
}

#[derive(Component, Debug, Clone, Copy)]
struct SectorButtonMarker(u8);

fn build_menu_route(route: &MenuRoute, ctx: RouteContext) -> Screen {
    let nav = ctx.navigator();
    match *route {
        MenuRoute::Title => vut! {
            Column { fill, center, gap_rem: 1.0 } [
                Surface::glass(3) { w: 420.0, pad_rem: 1.5, gap_rem: 0.85 } [
                    Heading::display("ORBITAL DRIFT"),
                    BodyText::muted("Shared-axis scale transitions with zero background menu bloat."),
                    UiButton::solid("Campaign Sectors")
                        .shape(ButtonShape::Pill)
                        .on_nav_push(nav, MenuRoute::SectorSelect),
                    UiButton::soft("Options")
                        .shape(ButtonShape::Pill)
                        .on_nav_push(nav, MenuRoute::VideoAudioOptions)
                ]
            ]
        }
        .into_screen(),

        MenuRoute::SectorSelect => {
            let sectors = [
                (1_u8, "Low Orbit Relay"),
                (2_u8, "Ice Ring Shipyard"),
                (3_u8, "Deep Core Array"),
            ];
            let buttons = sectors.into_iter().map(move |(id, label)| {
                UiButton::outline(format!("Sector {id}: {label}"))
                    .on_nav_push(nav, MenuRoute::Loadout { sector_id: id })
                    .insert(SectorButtonMarker(id))
            });
            vut! {
                Column { fill, gap_rem: 0.85 } [
                    AppBar::new("Select Sector").with_back_button().frosted(true),
                    Column { flex_grow: 1.0, center, gap_rem: 0.65 } [
                        Surface::card(2) { w: 460.0, pad_rem: 1.25, gap_rem: 0.65 } [
                            Heading::title("Available Sectors"),
                            For(buttons)
                        ]
                    ]
                ]
            }
            .into_screen()
        }

        MenuRoute::Loadout { sector_id } => vut! {
            Column { fill, gap_rem: 0.85 } [
                AppBar::new(format!("Sector {sector_id} Loadout"))
                    .subtitle("Press Escape or Launch Mission")
                    .with_back_button()
                    .frosted(true),
                Column { flex_grow: 1.0, center } [
                    Surface::glass(2) { w: 460.0, pad_rem: 1.25, gap_rem: 0.8 } [
                        Heading::title("Ship Configuration"),
                        BodyText::muted("Launching replaces Loadout on the stack so Back returns straight to Sector Select."),
                        Row { gap_rem: 0.5 } [
                            UiButton::solid("Launch Briefing")
                                .shape(ButtonShape::Pill)
                                .on_nav_replace(nav, MenuRoute::ActiveBriefing { sector_id }),
                            UiButton::ghost("Back")
                                .shape(ButtonShape::Pill)
                                .on_nav_pop(nav)
                        ]
                    ]
                ]
            ]
        }
        .into_screen(),

        MenuRoute::ActiveBriefing { sector_id } => vut! {
            Column { fill, gap_rem: 0.85 } [
                AppBar::new(format!("Briefing — Sector {sector_id}"))
                    .with_back_button()
                    .frosted(true),
                Column { flex_grow: 1.0, center } [
                    Surface::glass(3) { w: 460.0, pad_rem: 1.25, gap_rem: 0.8 } [
                        Heading::title("Telemetry Locked"),
                        BodyText::muted("Return to Title resets the entire stack cleanly."),
                        UiButton::tactile("Abort to Title")
                            .shape(ButtonShape::Pill)
                            .on_nav_reset(nav, MenuRoute::Title)
                    ]
                ]
            ]
        }
        .into_screen(),

        MenuRoute::VideoAudioOptions => vut! {
            Column { fill, gap_rem: 0.85 } [
                AppBar::new("Video & Audio Options")
                    .with_back_button()
                    .frosted(true),
                Column { flex_grow: 1.0, center } [
                    Surface::card(2) { w: 440.0, pad_rem: 1.25, gap_rem: 0.75 } [
                        BodyText::muted("Configure frame pacing, glass quality, and spatial audio."),
                        UiButton::solid("Apply & Return")
                            .shape(ButtonShape::Pill)
                            .on_nav_pop(nav)
                    ]
                ]
            ]
        }
        .into_screen(),
    }
}

fn mount_game_navigator(world: &mut World) -> Entity {
    world.init_resource::<RouteHistoryLog>();
    let root = world
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            Name::new("GameMenuRoot"),
        ))
        .id();
    let env = VutEnvironment::default();
    let mut nav = Entity::PLACEHOLDER;
    world.commands().entity(root).with_children(|p| {
        nav = Navigator::new(MenuRoute::Title, build_menu_route)
            .transition(PageTransitionSpec::shared_axis_scale())
            .spawn(p, &env);
    });
    world.flush();

    world.commands().entity(nav).observe(
        |trigger: On<'_, '_, Navigated<MenuRoute>>, mut log: ResMut<'_, RouteHistoryLog>| {
            let ev = trigger.event();
            log.events.push((ev.route.clone(), ev.depth));
        },
    );
    world.flush();
    nav
}

fn run_headless_game_menu_check() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::input::InputPlugin, VutGamePlugin));
    app.init_resource::<Assets<Image>>();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f32(STEP_DT_SECS),
    ));

    let nav = mount_game_navigator(app.world_mut());
    app.update();

    app.world_mut()
        .commands()
        .nav_push(nav, MenuRoute::SectorSelect);
    for _ in 0..SETTLE_TICKS {
        app.update();
    }

    let Some(sector_two_btn) = app
        .world_mut()
        .query::<(Entity, &SectorButtonMarker)>()
        .iter(app.world())
        .find_map(|(e, m)| (m.0 == 2).then_some(e))
    else {
        panic!("Sector 2 button mounted");
    };

    app.world_mut()
        .resource_scope(|world, mut fm: Mut<'_, FocusManager>| {
            let mut cmds = world.commands();
            set_focus(&mut fm, &mut cmds, sector_two_btn);
        });
    app.world_mut().flush();

    app.world_mut()
        .commands()
        .nav_push(nav, MenuRoute::Loadout { sector_id: 2 });
    for _ in 0..SETTLE_TICKS {
        app.update();
    }
    assert!(
        app.world().get_entity(sector_two_btn).is_err(),
        "Old SectorSelect button entity must be despawned while on Loadout"
    );

    app.world_mut().commands().nav_pop(nav);
    for _ in 0..SETTLE_TICKS {
        app.update();
    }
    let Some(focused) = app.world().resource::<FocusManager>().focused_entity else {
        panic!("focus restored on SectorSelect");
    };
    assert_eq!(
        app.world().get::<SectorButtonMarker>(focused).map(|m| m.0),
        Some(2),
        "Focus ordinal must restore to Sector 2 button after lazy remount"
    );

    app.world_mut()
        .commands()
        .nav_push(nav, MenuRoute::Loadout { sector_id: 3 });
    for _ in 0..SETTLE_TICKS {
        app.update();
    }
    app.world_mut()
        .commands()
        .nav_replace(nav, MenuRoute::ActiveBriefing { sector_id: 3 });
    for _ in 0..SETTLE_TICKS {
        app.update();
    }
    app.world_mut().commands().nav_reset(nav, MenuRoute::Title);
    for _ in 0..SETTLE_TICKS {
        app.update();
    }

    assert_eq!(
        app.world()
            .get::<NavigatorState<MenuRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&MenuRoute::Title)
    );
    assert_eq!(
        app.world_mut()
            .query::<&RouteSlot>()
            .iter(app.world())
            .count(),
        1
    );
    let logged = app.world().resource::<RouteHistoryLog>().events.len();
    assert_eq!(logged, 6);
    println!("navigator_game_menus headless verification passed ({logged} transitions verified)");
}

#[cfg(feature = "desktop")]
fn run_desktop_game_menus() {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: String::from("VUT Game Menu Navigator"),
            resolution: bevy::window::WindowResolution::new(GAME_WINDOW_W, GAME_WINDOW_H),
            ..default()
        }),
        ..default()
    }));
    app.add_plugins(VutGamePlugin);
    app.add_systems(Startup, |mut commands: Commands<'_, '_>| {
        commands.spawn(Camera2d);
        commands.write_message(vut::theme::SelectThemeId(
            vut_core::tokens::presets::midnight_glass().id,
        ));
        commands.queue(|world: &mut World| {
            mount_game_navigator(world);
        });
    });
    app.run();
}

fn main() {
    if std::env::args().any(|a| a == "--headless") {
        run_headless_game_menu_check();
        return;
    }
    #[cfg(feature = "desktop")]
    {
        run_desktop_game_menus();
    }
    #[cfg(not(feature = "desktop"))]
    {
        run_headless_game_menu_check();
    }
}
