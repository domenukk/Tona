//! Multi-screen application flow demonstrating lazy [`Navigator`] screen lifecycles,
//! directional spring transitions, modal sheet overrides, `AppBar` + `Escape` + edge-swipe back,
//! and scroll/state restoration without keeping inactive screens in memory.
//!
//! Run interactively on desktop:
//!   `cargo run -p vut --example navigator_flow --features desktop,x11,glass`
//!
//! Run automated headless verification (no display server required):
//!   `cargo run -p vut --example navigator_flow -- --headless`

#![forbid(unsafe_code)]

use core::time::Duration;

use bevy::prelude::*;
use vut::{
    AppBar, BodyText, ButtonShape, Column, HasModifier, Heading, IconGlyph, ListTile,
    ListTileTrailing, Navigator, NavigatorCommandsExt, NavigatorState, PageTransitionSpec,
    RouteContext, RouteSlot, Row, Screen, ScrollView, Signal, Slider, Surface, ToggleSwitch,
    UiButton, VutEnvironment, VutGamePlugin, Widget, WidgetExt, WidgetNavigatorExt,
    WidgetScreenExt, vut,
};

const HEADLESS_STEP_SECS: f32 = 1.0 / 60.0;
const TRANSITION_SETTLE_FRAMES: usize = 45;
const INITIAL_MASTER_LEVEL: f32 = 0.72;
#[cfg(feature = "desktop")]
const WINDOW_WIDTH: u32 = 430;
#[cfg(feature = "desktop")]
const WINDOW_HEIGHT: u32 = 820;

#[derive(Debug, Clone, PartialEq, Eq)]
enum AppRoute {
    LibraryHome,
    PackDetail {
        pack_index: usize,
    },
    PresetInspector {
        pack_index: usize,
        preset_index: usize,
    },
    AudioSettingsSheet,
}

#[derive(Component, Debug, Clone, Copy)]
struct ScreenMarkerHome;

#[derive(Component, Debug, Clone, Copy)]
struct ScreenMarkerPack;

#[derive(Component, Debug, Clone, Copy)]
struct ScreenMarkerInspector;

#[derive(Component, Debug, Clone, Copy)]
struct ScreenMarkerSettings;

struct SoundPackSpec {
    title: &'static str,
    subtitle: &'static str,
    presets: [&'static str; 3],
}

const SOUND_PACKS: [SoundPackSpec; 3] = [
    SoundPackSpec {
        title: "Warm Analog Keys",
        subtitle: "Polyphonic brass, chorus electric pianos, and tape pads",
        presets: ["Velvet Tines", "Dusk Brass", "Tape Solina"],
    },
    SoundPackSpec {
        title: "Percussive Foundry",
        subtitle: "Transient-shaped acoustic kits and resonant metallic hits",
        presets: ["Dry Studio Kit", "Brush Snare Set", "Anvil Bell"],
    },
    SoundPackSpec {
        title: "Atmospheric Textures",
        subtitle: "Granular ambiences and evolving harmonic drones",
        presets: ["Glacier Drift", "Harbor Fog", "Submerged Choir"],
    },
];

fn build_app_route(route: &AppRoute, ctx: RouteContext) -> Screen {
    match *route {
        AppRoute::LibraryHome => build_home_screen(ctx).into_screen(),
        AppRoute::PackDetail { pack_index } => build_pack_screen(pack_index, ctx).into_screen(),
        AppRoute::PresetInspector {
            pack_index,
            preset_index,
        } => build_inspector_screen(pack_index, preset_index, ctx).into_screen(),
        AppRoute::AudioSettingsSheet => build_settings_sheet(ctx).into_screen(),
    }
}

fn build_home_screen(ctx: RouteContext) -> impl Widget {
    let nav = ctx.navigator();
    let tiles = SOUND_PACKS.iter().enumerate().map(move |(idx, pack)| {
        ListTile::new(format!("pack_{idx}"), pack.title)
            .subtitle(pack.subtitle)
            .icon(IconGlyph::Layers)
            .trailing(ListTileTrailing::Chevron)
            .on_nav_push(nav, AppRoute::PackDetail { pack_index: idx })
    });

    vut! {
        Column { fill, gap_rem: 0.75 } [
            AppBar::new("Sound Library")
                .subtitle("Only the active screen is mounted in ECS")
                .frosted(true)
                .trailing(
                    UiButton::soft("Settings")
                        .shape(ButtonShape::Pill)
                        .on_nav_push_with(
                            nav,
                            AppRoute::AudioSettingsSheet,
                            PageTransitionSpec::vertical_sheet(),
                        )
                ),
            ScrollView { flex_grow: 1.0, pad_rem: 1.0 } [
                Column { fill_width, gap_rem: 0.65 } [
                    Heading::title("Installed Collections"),
                    BodyText::muted("Select a collection to push its detail screen onto the route stack."),
                    For(tiles)
                ]
            ]
        ]
    }
    .insert(ScreenMarkerHome)
}

fn build_pack_screen(pack_index: usize, ctx: RouteContext) -> impl Widget {
    let nav = ctx.navigator();
    let pack = SOUND_PACKS.get(pack_index).unwrap_or(&SOUND_PACKS[0]);
    let preset_rows = pack.presets.iter().enumerate().map(move |(p_idx, &name)| {
        ListTile::new(format!("preset_{pack_index}_{p_idx}"), name)
            .subtitle("Tap to inspect macro parameters")
            .icon(IconGlyph::Sliders)
            .trailing(ListTileTrailing::Chevron)
            .on_nav_push(
                nav,
                AppRoute::PresetInspector {
                    pack_index,
                    preset_index: p_idx,
                },
            )
    });

    vut! {
        Column { fill, gap_rem: 0.75 } [
            AppBar::new(pack.title)
                .subtitle(format!("Stack depth {}", ctx.depth()))
                .with_back_button()
                .frosted(true),
            Surface::card(1) { marg: Val::Rem(1.0), pad_rem: 1.0, gap_rem: 0.6 } [
                BodyText::muted(pack.subtitle),
                For(preset_rows)
            ]
        ]
    }
    .insert(ScreenMarkerPack)
}

fn build_inspector_screen(
    pack_index: usize,
    preset_index: usize,
    ctx: RouteContext,
) -> impl Widget {
    let nav = ctx.navigator();
    let pack = SOUND_PACKS.get(pack_index).unwrap_or(&SOUND_PACKS[0]);
    let preset_name = pack
        .presets
        .get(preset_index)
        .copied()
        .unwrap_or(pack.presets[0]);
    let next_preset = (preset_index + 1) % pack.presets.len();

    let cutoff_slider = Slider::new("Filter Cutoff")
        .initial_value(0.64)
        .with_label(true)
        .with_value_readout(true)
        .state_key(format!("preset_{pack_index}_{preset_index}_cutoff"));

    vut! {
        Column { fill, gap_rem: 0.75 } [
            AppBar::new(preset_name)
                .subtitle(pack.title)
                .with_back_button()
                .frosted(true),
            Surface::glass(2) { marg: Val::Rem(1.0), pad_rem: 1.0, gap_rem: 0.85 } [
                Heading::title("Macro Controls"),
                BodyText::muted("Values bound with state_key survive screen despawn and remount."),
                cutoff_slider,
                Row { gap_rem: 0.5 } [
                    UiButton::soft("Next Preset (Replace)")
                        .shape(ButtonShape::Pill)
                        .on_nav_replace(
                            nav,
                            AppRoute::PresetInspector {
                                pack_index,
                                preset_index: next_preset,
                            },
                        ),
                    UiButton::solid("Library Root")
                        .shape(ButtonShape::Pill)
                        .on_nav_pop_to_root(nav)
                ]
            ]
        ]
    }
    .insert(ScreenMarkerInspector)
}

fn build_settings_sheet(ctx: RouteContext) -> impl Widget {
    let nav = ctx.navigator();
    let master_slider = Slider::new("Master Output")
        .initial_value(INITIAL_MASTER_LEVEL)
        .with_label(true)
        .with_value_readout(true)
        .state_key("global_master_output");
    let limiter_toggle = ToggleSwitch::new("Safety Peak Limiter")
        .start_on(true)
        .state_key("global_safety_limiter");

    vut! {
        Column { fill, gap_rem: 0.75 } [
            AppBar::new("Audio Settings")
                .subtitle("Modal vertical sheet transition")
                .with_back_button()
                .frosted(true),
            Surface::glass(3) { marg: Val::Rem(1.0), pad_rem: 1.0, gap_rem: 0.85 } [
                master_slider,
                limiter_toggle,
                UiButton::solid("Done")
                    .shape(ButtonShape::Pill)
                    .on_nav_pop(nav)
            ]
        ]
    }
    .insert(ScreenMarkerSettings)
}

fn spawn_demo_navigator(world: &mut World) -> (Entity, Entity) {
    let depth_sig = world.spawn(Signal::new(1_usize)).id();
    let root = world
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            Name::new("NavigatorDemoRoot"),
        ))
        .id();

    let env = VutEnvironment::default();
    let mut nav_entity = Entity::PLACEHOLDER;
    world.commands().entity(root).with_children(|p| {
        nav_entity = Navigator::new(AppRoute::LibraryHome, build_app_route)
            .bind_depth(depth_sig)
            .spawn(p, &env);
    });
    world.flush();
    (nav_entity, depth_sig)
}

fn run_headless_verification() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::input::InputPlugin, VutGamePlugin));
    app.init_resource::<Assets<Image>>();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f32(HEADLESS_STEP_SECS),
    ));

    let (nav, depth_sig) = spawn_demo_navigator(app.world_mut());
    app.update();

    let count_slots = |app: &mut App| -> usize {
        app.world_mut()
            .query::<&RouteSlot>()
            .iter(app.world())
            .count()
    };

    assert_eq!(count_slots(&mut app), 1);
    assert_eq!(
        app.world_mut()
            .query::<&ScreenMarkerPack>()
            .iter(app.world())
            .count(),
        0,
        "PackDetail must not exist in memory before push"
    );

    app.world_mut()
        .commands()
        .nav_push(nav, AppRoute::PackDetail { pack_index: 1 });
    app.update();
    assert_eq!(count_slots(&mut app), 2);

    for _ in 0..TRANSITION_SETTLE_FRAMES {
        app.update();
    }
    assert_eq!(count_slots(&mut app), 1);
    assert_eq!(
        app.world_mut()
            .query::<&ScreenMarkerHome>()
            .iter(app.world())
            .count(),
        0
    );
    assert_eq!(
        app.world_mut()
            .query::<&ScreenMarkerPack>()
            .iter(app.world())
            .count(),
        1
    );

    app.world_mut().commands().nav_push(
        nav,
        AppRoute::PresetInspector {
            pack_index: 1,
            preset_index: 0,
        },
    );
    for _ in 0..TRANSITION_SETTLE_FRAMES {
        app.update();
    }
    assert_eq!(count_slots(&mut app), 1);
    assert_eq!(
        app.world().get::<Signal<usize>>(depth_sig).map(|s| s.value),
        Some(3)
    );

    app.world_mut().commands().nav_replace(
        nav,
        AppRoute::PresetInspector {
            pack_index: 1,
            preset_index: 1,
        },
    );
    for _ in 0..TRANSITION_SETTLE_FRAMES {
        app.update();
    }
    assert_eq!(count_slots(&mut app), 1);
    assert_eq!(
        app.world()
            .get::<NavigatorState<AppRoute>>(nav)
            .map(NavigatorState::current_route),
        Some(&AppRoute::PresetInspector {
            pack_index: 1,
            preset_index: 1,
        })
    );

    app.world_mut().commands().nav_push_with(
        nav,
        AppRoute::AudioSettingsSheet,
        PageTransitionSpec::vertical_sheet(),
    );
    for _ in 0..TRANSITION_SETTLE_FRAMES {
        app.update();
    }
    assert_eq!(
        app.world_mut()
            .query::<&ScreenMarkerSettings>()
            .iter(app.world())
            .count(),
        1
    );

    app.world_mut().commands().nav_pop(nav);
    for _ in 0..TRANSITION_SETTLE_FRAMES {
        app.update();
    }
    assert_eq!(
        app.world_mut()
            .query::<&ScreenMarkerSettings>()
            .iter(app.world())
            .count(),
        0
    );

    app.world_mut().commands().nav_pop_to_root(nav);
    for _ in 0..TRANSITION_SETTLE_FRAMES {
        app.update();
    }
    assert_eq!(count_slots(&mut app), 1);
    assert_eq!(
        app.world_mut()
            .query::<&ScreenMarkerHome>()
            .iter(app.world())
            .count(),
        1
    );
    println!(
        "navigator_flow headless verification passed: active_slots={}, route={:?}",
        count_slots(&mut app),
        app.world()
            .get::<NavigatorState<AppRoute>>(nav)
            .map(NavigatorState::current_route)
    );
}

#[cfg(feature = "desktop")]
fn run_desktop_window() {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: String::from("VUT Navigator Flow"),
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
        spawn_demo_navigator(world);
    });
}

fn main() {
    let headless = std::env::args().any(|arg| arg == "--headless");
    if headless {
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
