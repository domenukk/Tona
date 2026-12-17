//! Tona: visual modular synthesizer and VST3/CLAP plugin built on Bevy and `audio_engine`.

// Lints are managed in workspace Cargo.toml
// Needed for bevy. Don't remove!
// However, we must not add more values here!

use bevy::{
    prelude::*,
    window::{WindowMode, WindowResolution},
};
#[cfg(target_arch = "wasm32")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// Audio processing, graph, and node implementations.
pub mod audio;
/// Core game logic, state management, and data models.
pub mod core;
/// Macro to implement node state.
pub use audio_engine::impl_node_state;
pub use vut::{Button, Interaction};
/// CLAP plugin hosting and interaction.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
pub mod clap_plugin;
/// Tona modules (synthesizers, effects, etc.).
pub mod modules;
/// Plugin GUI embedding infrastructure for CLAP/VST3/AU plugins.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod plugin_gui;
/// Plugin scanner / browser system for discovering installed plugins.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
pub mod plugin_scanner;
/// Plugin UI (Baseview Native VST3)
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "vst3-export"
))]
pub mod plugin_ui;
/// Strongly-typed `wgsl-tmpl` `.tmpl.wesl` shader modules and embedded asset helpers.
pub mod shaders;
/// Physics simulation (falling sand, player, etc.).
pub mod simulation;
/// Track template save/load system.
pub mod track_templates;
/// User Interface implementation.
pub mod ui;
/// VST3 plugin definition (`vst3 = "0.3"`, `MIT OR Apache-2.0`)
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "vst3-export"
))]
pub mod vst3_plugin;

use crate::core::resources::ResourcesPlugin;

/// Main plugin for the Tona application.
#[derive(Debug)]
pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        // NOLINT: env::var().is_ok() is the idiomatic presence check for the TONARACK_HEADLESS flag; the Err (unset) case legitimately means "run with a window".
        let headless = std::env::var("TONARACK_HEADLESS").is_ok();

        app.init_state::<GameState>().add_plugins((
            ResourcesPlugin,
            audio::backend::AudioCorePlugin,
            audio::graph::AudioGraphPlugin,
            audio::default_graph::DefaultGraphPlugin,
            audio::net::NetworkPlugin,
            audio::music::MusicPlugin,
            crate::modules::keyboard_input::logic::KeyboardMusicPlugin,
            crate::modules::universal_sequencer::UniversalSequencerPlugin,
            crate::modules::midi_input::WebMidiPlugin,
            audio::midi_mapping::MidiMappingPlugin,
        ));

        #[cfg(feature = "std")]
        app.add_plugins((
            audio::persistence::PersistencePlugin,
            audio::freeze::SmartFreezePlugin,
        ));

        if headless {
            // Minimal plugins already added below.
        } else {
            app.add_plugins((
                simulation::visuals::VisualsPlugin,
                // simulation::SimulationPlugin, // Disabled for modular synth focus
                ui::plugin::UiPlugin,
                // ui::plugin::UiPlugin, // Move UI here?
            ));
            #[cfg(feature = "std")]
            {
                app.insert_resource(vut::throttler::VutAppThrottler::event_driven())
                    .add_plugins((
                        vut::throttler::VutThrottlerPlugin,
                        audio::embed_bridge::EmbedBridgePlugin,
                    ))
                    .add_systems(Update, sync_audio_visual_keep_awake)
                    .add_systems(PostUpdate, keep_awake_while_fonts_hydrating);
            }
        }

        app.add_plugins((
            crate::modules::poly_synth::PolySynthPlugin,
            crate::modules::eq::EqPlugin,
            crate::modules::oscillator::OscillatorPlugin,
            crate::modules::lfo::LfoPlugin,
        ));

        #[cfg(feature = "super-nodes")]
        app.add_plugins(crate::modules::sampler::SamplerPlugin);

        #[cfg(feature = "all_nodes")]
        app.add_plugins(crate::modules::sampling_recorder::SamplingRecorderPlugin);

        #[cfg(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "std"
        ))]
        app.add_plugins(crate::plugin_scanner::PluginScannerPlugin);

        #[cfg(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "python"
        ))]
        app.add_plugins(audio::scripting::ScriptingPlugin);

        #[cfg(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "vst3-export"
        ))]
        app.add_plugins(crate::plugin_gui::systems::PluginGuiPlugin);

        if !headless {
            #[cfg(feature = "all_nodes")]
            app.add_plugins(crate::modules::visualizer::VisualizerPlugin);
        }

        app
            // Initialize Resources
            .init_resource::<crate::core::state::TonaRackState>()
            .add_systems(
                PostUpdate,
                (
                    crate::modules::universal_sequencer::sync_sequencer_state
                        .after(crate::audio::backend::sync_audio_graph),
                    shutdown_listener,
                ),
            );
    }
}

#[cfg(feature = "std")]
#[derive(Component, Debug)]
struct AudioVisualKeepAwakeGuard;

#[cfg(feature = "std")]
const KEEP_AWAKE_ENERGY_EPS: f32 = 1e-4;
#[cfg(feature = "std")]
const FONT_HYDRATION_SETTLE_FRAMES: u8 = 6;
#[cfg(feature = "std")]
const MAX_FONT_HYDRATION_WAIT_FRAMES: u16 = 300;

#[cfg(feature = "std")]
#[derive(Debug, Default)]
struct FontHydrationWakeState {
    main_font: Option<Handle<Font>>,
    mono_font: Option<Handle<Font>>,
    wait_frames: u16,
    settle_frames: u8,
    saw_all_loaded: bool,
}

/// Keeps `WinitSettings` continuous while bundled UI fonts load asynchronously over HTTP.
///
/// Prevents unfocused embedded plugin `<iframe>` windows from parking at `0 Hz` on a blank
/// pre-font frame by holding `unfocused_mode = UpdateMode::Continuous` until both fonts finish
/// loading and settle for [`FONT_HYDRATION_SETTLE_FRAMES`] frames.
#[cfg(feature = "std")]
fn keep_awake_while_fonts_hydrating(
    asset_server: Option<Res<AssetServer>>,
    interaction_state: Option<Res<crate::ui::interaction::InteractionState>>,
    mut font_events: MessageReader<AssetEvent<Font>>,
    mut winit_settings: Option<ResMut<bevy::winit::WinitSettings>>,
    mut redraw_writer: MessageWriter<bevy::window::RequestRedraw>,
    mut state: Local<FontHydrationWakeState>,
) {
    let had_font_event = font_events.read().any(|ev| {
        matches!(
            ev,
            AssetEvent::Added { .. }
                | AssetEvent::Modified { .. }
                | AssetEvent::LoadedWithDependencies { .. }
        )
    });
    if had_font_event {
        state.settle_frames = FONT_HYDRATION_SETTLE_FRAMES;
    }

    let fonts_loaded = asset_server.as_deref().is_some_and(|server| {
        use bevy::asset::LoadState;
        let main_handle = state
            .main_font
            .get_or_insert_with(|| server.load(crate::ui::theme::Theme::font_main()))
            .id();
        let mono_handle = state
            .mono_font
            .get_or_insert_with(|| server.load(crate::ui::theme::Theme::font_mono()))
            .id();
        let main_ok = server
            .get_load_state(main_handle)
            .is_some_and(|ls| matches!(ls, LoadState::Loaded | LoadState::Failed(_)));
        let mono_ok = server
            .get_load_state(mono_handle)
            .is_some_and(|ls| matches!(ls, LoadState::Loaded | LoadState::Failed(_)));
        main_ok && mono_ok
    });

    if fonts_loaded && !state.saw_all_loaded {
        state.saw_all_loaded = true;
        state.settle_frames = state.settle_frames.max(FONT_HYDRATION_SETTLE_FRAMES);
    }

    let pending_reframe = interaction_state
        .as_deref()
        .is_some_and(|is| is.pending_post_layout_reframe);
    let still_waiting = (!fonts_loaded || pending_reframe)
        && asset_server.is_some()
        && state.wait_frames < MAX_FONT_HYDRATION_WAIT_FRAMES;
    if still_waiting {
        state.wait_frames = state.wait_frames.saturating_add(1);
    }
    let settling = state.settle_frames > 0;
    if settling {
        state.settle_frames = state.settle_frames.saturating_sub(1);
    }

    if still_waiting || settling {
        if let Some(settings) = winit_settings.as_deref_mut() {
            settings.focused_mode = bevy::winit::UpdateMode::Continuous;
            settings.unfocused_mode = bevy::winit::UpdateMode::Continuous;
        }
        redraw_writer.write(bevy::window::RequestRedraw);
    }
}

/// Maintains a [`vut::throttler::KeepAwake`] marker only while transport is playing, live
/// keyboard notes are held, or ambient visualizer energies have not yet decayed to zero —
/// allowing the window loop to drop to `0 Hz` idle sleep when paused and settled.
#[cfg(feature = "std")]
fn sync_audio_visual_keep_awake(
    mut commands: Commands,
    transport: Option<Res<crate::audio::music::Transport>>,
    keyboard_map: Option<Res<crate::modules::keyboard_input::logic::KeyboardMidiMap>>,
    reactive: Option<Res<crate::simulation::visuals::AudioReactiveState>>,
    existing: Query<Entity, With<AudioVisualKeepAwakeGuard>>,
) {
    let playing = transport.as_deref().is_some_and(|t| t.is_playing);
    let keys_held = keyboard_map
        .as_deref()
        .is_some_and(|m| !m.active_key_notes.is_empty() || !m.latched_notes.is_empty());
    let visuals_active = reactive.as_deref().is_some_and(|r| {
        r.smoothed_bass > KEEP_AWAKE_ENERGY_EPS
            || r.smoothed_mid > KEEP_AWAKE_ENERGY_EPS
            || r.smoothed_high > KEEP_AWAKE_ENERGY_EPS
    });
    let need_awake = playing || keys_held || visuals_active;
    if need_awake {
        if existing.is_empty() {
            commands.spawn((AudioVisualKeepAwakeGuard, vut::throttler::KeepAwake));
        }
    } else {
        for entity in &existing {
            commands.entity(entity).try_despawn();
        }
    }
}

fn shutdown_listener(mut exit: MessageReader<AppExit>) {
    if exit.read().next().is_some() {
        bevy::prelude::info!("Shutdown listener triggered - Setting shutdown flag");
        // App is exiting
        audio_engine::buffer_pool::set_shutdown_flag();
    }
}

/// Checks for hardware GPU acceleration and logs a warning if absent.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn check_hardware_acceleration() {
    bevy::log::debug!("TONA: create_app wgpu init");
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    bevy::log::debug!("TONA: create_app wgpu instance created");
    let has_hw = futures_lite::future::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
        .iter()
        .any(|a| a.get_info().device_type != wgpu::DeviceType::Cpu);
    bevy::log::debug!(
        "TONA: create_app wgpu adapter check done, has_hw={}",
        has_hw
    );
    if !has_hw {
        bevy::log::warn!(
            "wgpu_hal: No hardware acceleration found! Falling back to software rendering."
        );
    }
}

/// Creates and populates the module registry, calling `register_default_modules` if not minimal.
fn init_module_registry(app: &mut App, minimal_plugins: bool) {
    let mut module_registry = crate::core::module::ModuleRegistry::default();
    if !minimal_plugins {
        register_default_modules(&mut module_registry);
    }

    register_metadata_types();

    for module in module_registry.modules.values() {
        module.register_metadata();
        module.plugin(app);
    }

    app.insert_resource(module_registry);
}

/// Registers serde metadata types (one-time, thread-safe).
fn register_metadata_types() {
    static SERDE_INIT: std::sync::Once = std::sync::Once::new();
    SERDE_INIT.call_once(|| {
        // SAFETY: Registration is now guaranteed single-threaded via Once.
        unsafe {
            use serde_anymap::serdeany::RegistryBuilder;
            RegistryBuilder::register::<crate::core::metadata::KnobValues>();
            RegistryBuilder::register::<crate::core::metadata::FilePath>();
            RegistryBuilder::register::<crate::core::metadata::PluginState>();
            RegistryBuilder::register::<crate::core::metadata::IsCollapsed>();
            RegistryBuilder::register::<crate::core::metadata::IsBypassed>();
        }
    });
}

/// Resolves the runtime Bevy asset directory without embedding compile-time `$HOME` paths.
#[must_use]
pub fn resolve_asset_dir() -> String {
    const ASSETS_DIR: &str = "assets";
    #[cfg(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))]
    {
        String::from(ASSETS_DIR)
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
    {
        let mut candidates = Vec::new();
        match std::env::current_dir() {
            Ok(cwd) => {
                candidates.push(cwd.join(ASSETS_DIR));
                candidates.push(cwd.join("../../assets"));
            }
            Err(err) => {
                bevy::log::debug!("Could not inspect current_dir for asset discovery: {err}");
            }
        }
        if let Some(manifest_os) = std::env::var_os("CARGO_MANIFEST_DIR") {
            let manifest_dir = std::path::PathBuf::from(manifest_os);
            candidates.push(manifest_dir.join("../../assets"));
            candidates.push(manifest_dir.join(ASSETS_DIR));
        }
        match std::env::current_exe() {
            Ok(exe_path) => {
                if let Some(exe_dir) = exe_path.parent() {
                    candidates.push(exe_dir.join(ASSETS_DIR));
                    candidates.push(exe_dir.join("../assets"));
                    candidates.push(exe_dir.join("../../assets"));
                }
            }
            Err(err) => {
                bevy::log::debug!("Could not inspect current_exe for asset discovery: {err}");
            }
        }
        for candidate in &candidates {
            if candidate.join("fonts").is_dir() {
                return candidate
                    .canonicalize()
                    .unwrap_or_else(|err| {
                        bevy::log::debug!(
                            "Could not canonicalize asset directory '{}': {err}",
                            candidate.display()
                        );
                        candidate.clone()
                    })
                    .to_string_lossy()
                    .into_owned();
            }
        }
        for candidate in candidates {
            if candidate.is_dir() {
                return candidate
                    .canonicalize()
                    .unwrap_or(candidate)
                    .to_string_lossy()
                    .into_owned();
            }
        }
        String::from(ASSETS_DIR)
    }
}

/// Worker thread count for headless/test Bevy [`TaskPoolPlugin`] instances.
const HEADLESS_TASK_POOL_THREADS: usize = 2;
/// Upper bound on runtime Bevy [`TaskPoolPlugin`] worker threads so high-core workstations
/// do not spawn dozens of idle UI/render worker threads.
#[cfg(not(target_arch = "wasm32"))]
const MAX_RUNTIME_TASK_POOL_THREADS: usize = 4;

fn bounded_runtime_task_pool_threads() -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        HEADLESS_TASK_POOL_THREADS
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match std::thread::available_parallelism() {
            Ok(threads) => threads
                .get()
                .clamp(HEADLESS_TASK_POOL_THREADS, MAX_RUNTIME_TASK_POOL_THREADS),
            Err(err) => {
                bevy::log::debug!(
                    "available_parallelism unavailable; defaulting Bevy TaskPool to {HEADLESS_TASK_POOL_THREADS}: {err}"
                );
                HEADLESS_TASK_POOL_THREADS
            }
        }
    }
}

/// Adds minimal/headless Bevy plugins for testing or plugin-hosted mode.
fn add_headless_plugins(app: &mut App) {
    app.add_plugins(MinimalPlugins.set(TaskPoolPlugin {
        task_pool_options: TaskPoolOptions::with_num_threads(HEADLESS_TASK_POOL_THREADS),
    }));
    app.add_plugins(bevy::state::app::StatesPlugin);
    app.add_plugins(bevy::diagnostic::DiagnosticsPlugin);
    app.add_plugins(bevy::asset::AssetPlugin {
        file_path: resolve_asset_dir(),
        ..default()
    });
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("TONARACK_NO_CPAL").is_err() {
        app.add_plugins(bevy::audio::AudioPlugin::default());
    }
    app.add_plugins(bevy::input::InputPlugin);
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    #[cfg(not(target_arch = "wasm32"))]
    app.add_plugins(bevy::gizmos::GizmoPlugin);
    app.add_plugins(bevy::log::LogPlugin {
        filter: "wgpu=error,naga=warn,tona=info".to_string(),
        ..default()
    });
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::text::TextPlugin);
    app.init_asset::<Image>();
    app.init_asset::<Mesh>();
    #[cfg(not(target_arch = "wasm32"))]
    app.init_asset::<StandardMaterial>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<bevy::prelude::Font>();
}

#[cfg(target_arch = "wasm32")]
const WEB_CANVAS_ID: &str = "tonarack-canvas";
const WEB_CANVAS_SELECTOR: &str = "#tonarack-canvas";

/// Suppresses the browser's native right-click `contextmenu` popup on `#tonarack-canvas` so
/// right-clicking opens Tona's in-app node/module context menu cleanly even when embedded
/// in a host HTML shell without its own `contextmenu` handler.
#[cfg(target_arch = "wasm32")]
fn install_web_canvas_contextmenu_guard() {
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};

    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Some(canvas) = document.get_element_by_id(WEB_CANVAS_ID) else {
        return;
    };
    let handler =
        Closure::<dyn FnMut(JsValue)>::new(|event: JsValue| {
            match js_sys::Reflect::get(&event, &JsValue::from_str("preventDefault"))
                .and_then(JsCast::dyn_into::<js_sys::Function>)
            {
                Ok(prevent_default) => {
                    if let Err(err) = prevent_default.call0(&event) {
                        bevy::log::trace!("contextmenu preventDefault call skipped: {err:?}");
                    }
                }
                Err(err) => {
                    bevy::log::trace!("contextmenu preventDefault lookup skipped: {err:?}");
                }
            }
        });
    if let Err(err) =
        canvas.add_event_listener_with_callback("contextmenu", handler.as_ref().unchecked_ref())
    {
        bevy::log::debug!("Failed registering canvas contextmenu guard: {err:?}");
    }
    handler.forget();
}

/// Adds full Bevy `DefaultPlugins` with window configuration.
fn add_default_window_plugins(app: &mut App) {
    const WEBGL2_MAX_TEXTURE_DIMENSION: u32 = 8192;

    let priority = bevy::render::settings::WgpuSettingsPriority::Functionality;

    let backends = if cfg!(target_arch = "wasm32") {
        Some(wgpu::Backends::GL)
    } else if cfg!(target_os = "android") {
        Some(wgpu::Backends::VULKAN | wgpu::Backends::GL)
    } else {
        Some(wgpu::Backends::from_env().unwrap_or_else(wgpu::Backends::all))
    };

    let disabled_features = if cfg!(target_arch = "wasm32") {
        Some(wgpu::Features::all())
    } else {
        None
    };

    let constrained_limits = if cfg!(target_arch = "wasm32") {
        Some(wgpu::Limits {
            max_texture_dimension_1d: WEBGL2_MAX_TEXTURE_DIMENSION,
            max_texture_dimension_2d: WEBGL2_MAX_TEXTURE_DIMENSION,
            ..wgpu::Limits::downlevel_webgl2_defaults()
        })
    } else {
        None
    };

    let plugins = DefaultPlugins.build();
    #[cfg(not(target_arch = "wasm32"))]
    let plugins = plugins
        .disable::<bevy::pbr::PbrPlugin>()
        .disable::<bevy::audio::AudioPlugin>();
    #[cfg(target_os = "android")]
    let plugins = plugins.disable::<bevy::gilrs::GilrsPlugin>();

    app.add_plugins(
        plugins
            .set(TaskPoolPlugin {
                task_pool_options: TaskPoolOptions::with_num_threads(
                    bounded_runtime_task_pool_threads(),
                ),
            })
            .set(bevy::asset::AssetPlugin {
                file_path: resolve_asset_dir(),
                meta_check: bevy::asset::AssetMetaCheck::Never,
                ..default()
            })
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "TonaRack".to_string(),
                    resolution: WindowResolution::new(1280, 800),
                    present_mode: bevy::window::PresentMode::AutoVsync,
                    mode: WindowMode::Windowed,
                    fit_canvas_to_parent: true,
                    prevent_default_event_handling: false,
                    canvas: Some(WEB_CANVAS_SELECTOR.to_string()),
                    ..default()
                }),
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                render_creation: bevy::render::settings::RenderCreation::Automatic(Box::new(
                    bevy::render::settings::WgpuSettings {
                        backends,
                        priority,
                        disabled_features,
                        constrained_limits,
                        ..default()
                    },
                )),
                ..default()
            })
            .set(bevy::log::LogPlugin {
                filter: "wgpu=error,naga=warn,bevy_winit::state=error,bevy_core_pipeline::oit=error,bevy_core_pipeline::prepass=error,bevy_render::renderer=error".to_string(),
                ..default()
            }),
    );
    #[cfg(not(target_arch = "wasm32"))]
    app.init_asset::<StandardMaterial>();
}

/// Creates the Tona application instance.
pub fn create_app(minimal_plugins: bool) -> App {
    #[cfg(target_arch = "wasm32")]
    {
        console_error_panic_hook::set_once();
        if !minimal_plugins {
            install_web_canvas_contextmenu_guard();
        }
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    if !minimal_plugins {
        check_hardware_acceleration();
    }

    bevy::log::debug!("TONA: create_app App::new");
    let mut app = App::new();
    bevy::log::debug!("TONA: create_app App::new done");
    bevy::log::debug!(
        "TONA: create_app called. HEADLESS={:?}",
        std::env::var("TONARACK_HEADLESS")
    );

    init_module_registry(&mut app, minimal_plugins);

    if !minimal_plugins {
        if std::env::var("TONARACK_HEADLESS").is_ok() {
            add_headless_plugins(&mut app);
        } else {
            add_default_window_plugins(&mut app);
        }
        app.add_plugins(GamePlugin);
    }

    if std::env::var("TONARACK_NO_CPAL").is_err() && !minimal_plugins {
        app.add_plugins(audio::backend::CpalBackendPlugin);
    }

    app
}

include!(concat!(env!("OUT_DIR"), "/generated_registry.rs"));

/// Registers all default modules into the provided registry.
pub fn register_default_modules(registry: &mut crate::core::module::ModuleRegistry) {
    auto_register_modules(registry);
    registry.register_alias("Spring", "SpringReverb");
}

/// Runs the Tona application.
pub fn run() {
    create_app(false).run();
    #[cfg(not(target_arch = "wasm32"))]
    audio_engine::buffer_pool::set_shutdown_flag();
}

/// Native Android `NativeActivity` entry point (`ANativeActivity_onCreate` via `#[bevy_main]`).
#[cfg(target_os = "android")]
#[bevy_main]
pub fn main() {
    run();
}

pub use tonarack_common::GameState;
