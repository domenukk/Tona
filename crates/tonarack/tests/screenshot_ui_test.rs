#![cfg(not(target_os = "macos"))]

mod screenshot_ui;

use bevy::{
    log::info,
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured},
    window::{WindowMode, WindowResolution},
};
use tonarack::ui::library::{LoadPresetEvent, Preset};

#[derive(Clone, Debug)]
struct ScreenshotTask {
    filename: String,
    preset: Option<Preset>,
    setup_minimal: bool,
    select_module: Option<&'static str>,
    open_library: bool,
    zoom: Option<f32>,
}

const TOTAL_VIDEO_FRAMES: u32 = 170;

#[derive(Clone, Debug)]
struct WireDemoPlan {
    src_node: tonarack::audio::graph::NodeId,
    src_pin: String,
    src_entity: Entity,
    dst_node: tonarack::audio::graph::NodeId,
    dst_pin: String,
    invalid_port: Option<(tonarack::audio::graph::NodeId, String)>,
    start_screen: Vec2,
    invalid_screen: Vec2,
    valid_screen: Vec2,
}

#[derive(Resource)]
struct TestState {
    tasks: Vec<ScreenshotTask>,
    current_index: usize,
    frames_in_task: u32,
    taking_screenshot: bool,
    in_video_phase: bool,
    video_warmup_frames: u32,
    video_frame: u32,
    video_step_ready: bool,
    zoom_history: Vec<f32>,
    wire_plan: Option<WireDemoPlan>,
    zoom_before_modal_scroll: f32,
    knob_demo: screenshot_ui::KnobDemoState,
}

impl Default for TestState {
    fn default() -> Self {
        Self {
            tasks: vec![
                ScreenshotTask {
                    filename: "01_preset_eurorack_vibes.png".into(),
                    preset: Some(Preset::EurorackVibes),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "02_preset_minimal.png".into(),
                    preset: Some(Preset::Empty),
                    setup_minimal: true,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "03_preset_bass_face.png".into(),
                    preset: Some(Preset::BassFace),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "04_preset_cyberpunk_bass.png".into(),
                    preset: Some(Preset::CyberpunkBass),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "05_preset_duophonic_lead.png".into(),
                    preset: Some(Preset::DuophonicLead),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "06_preset_generative_dream.png".into(),
                    preset: Some(Preset::GenerativeDream),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "07_preset_synthesis_showcase.png".into(),
                    preset: Some(Preset::SynthesisShowcase),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "08_preset_polysynth_showcase.png".into(),
                    preset: Some(Preset::PolysynthShowcase),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "09_preset_all_modules_showcase.png".into(),
                    preset: Some(Preset::AllModulesShowcase),
                    setup_minimal: false,
                    select_module: None,
                    open_library: false,
                    zoom: None,
                },
                ScreenshotTask {
                    filename: "10_closeup_synth_modules.png".into(),
                    preset: Some(Preset::EurorackVibes),
                    setup_minimal: false,
                    select_module: Some("Wavetable"),
                    open_library: false,
                    zoom: Some(0.85),
                },
                ScreenshotTask {
                    filename: "11_preset_library_browser.png".into(),
                    preset: None,
                    setup_minimal: false,
                    select_module: None,
                    open_library: true,
                    zoom: None,
                },
            ],
            current_index: 0,
            frames_in_task: 0,
            taking_screenshot: false,
            in_video_phase: std::env::var_os("TONARACK_SKIP_PRESET_SCREENSHOTS").is_some(),
            video_warmup_frames: 0,
            video_frame: 0,
            video_step_ready: false,
            zoom_history: Vec::new(),
            wire_plan: None,
            zoom_before_modal_scroll: 1.0,
            knob_demo: screenshot_ui::KnobDemoState::default(),
        }
    }
}

#[test]
#[cfg(not(target_os = "macos"))]
fn test_ui_screenshot_capture() {
    if std::env::var_os("DISPLAY").is_none_or(|val| val.is_empty()) {
        println!("Skipping UI screenshot capture test because DISPLAY is unset");
        return;
    }
    let default_wav = screenshot_ui::default_audio_wav_path();
    // SAFETY: Setting env vars for X11 compatibility is safe in this test context before app initialization
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::remove_var("TONARACK_HEADLESS");
        std::env::set_var("TONARACK_INITIAL_PRESET", "Empty");
        std::env::set_var("TONARACK_NO_CPAL", "1");
        if std::env::var_os("TONARACK_RECORD_AUDIO_PATH").is_none() {
            std::env::set_var("TONARACK_RECORD_AUDIO_PATH", &default_wav);
        }
    }
    tonarack::audio::backend::enable_frame_synced_audio_recording();

    let mut app = App::new();

    // Register modules & metadata
    let mut module_registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut module_registry);
    for module in module_registry.modules.values() {
        module.register_metadata();
        module.plugin(&mut app);
    }
    app.insert_resource(module_registry);

    // Add DefaultPlugins with WinitPlugin run_on_any_thread enabled for test harness
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: screenshot_ui::resolve_workspace_assets_dir(),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Tona UI Visual Test".into(),
                    resolution: WindowResolution::new(1600, 900).with_scale_factor_override(1.0),
                    present_mode: bevy::window::PresentMode::AutoVsync,
                    mode: WindowMode::Windowed,
                    ..default()
                }),
                ..default()
            })
            .set(ImagePlugin::default_nearest())
            .set(bevy::winit::WinitPlugin {
                run_on_any_thread: true,
            }),
    );

    app.add_plugins(tonarack::GamePlugin);
    app.add_plugins(tonarack::audio::backend::CpalBackendPlugin);

    screenshot_ui::prepare_screenshot_dirs();

    app.init_resource::<TestState>();
    app.add_systems(
        Update,
        phase_controller
            .after(tonarack::ui::interaction::handle_interactions)
            .after(tonarack::ui::editor::sync_graph_scale)
            .after(tonarack::core::handlers::handle_app_events)
            .before(tonarack::ui::widgets::cables_3d::sync_drag_cable_3d)
            .before(tonarack::ui::widgets::scroll_container::handle_scroll_containers),
    );
    app.add_observer(handle_screenshot);

    app.run();
    drop(app);
    screenshot_ui::verify_sampler_e2e_workflow();
    let frames_dir = screenshot_ui::video_frames_dir();
    screenshot_ui::encode_overhaul_video(
        &screenshot_ui::artifact_dir().join("tona_overhaul_demo.mp4"),
        &frames_dir.to_string_lossy(),
        &default_wav.to_string_lossy(),
    );
    screenshot_ui::cleanup_screenshot_test_temp();
}

#[derive(bevy::ecs::system::SystemParam)]
struct PhaseControllerQueries<'w, 's> {
    window_query: Query<'w, 's, (Entity, &'static Window), With<bevy::window::PrimaryWindow>>,
    camera_query: Query<'w, 's, Entity, With<Camera>>,
    overlay_cam_query: Query<'w, 's, Entity, With<tonarack::ui::editor::OverlayCamera>>,
    cable_cam_query: Query<
        'w,
        's,
        (
            &'static Camera,
            &'static GlobalTransform,
            &'static Projection,
        ),
        With<tonarack::ui::editor::CableCamera>,
    >,
    modal_query: Query<'w, 's, Entity, With<tonarack::ui::library_browser::LibraryBrowserModal>>,
    world_style_query:
        Query<'w, 's, &'static mut Node, With<tonarack::ui::editor::GraphEditorWorld>>,
    modules_query: Query<'w, 's, (Entity, &'static tonarack::core::module::ModuleTypeComponent)>,
    ui_scale: Res<'w, UiScale>,
    scaler_query: Query<'w, 's, &'static UiTransform, With<tonarack::ui::editor::GraphScaler>>,
    audio_graph: ResMut<'w, tonarack::audio::graph::AudioGraph>,
    tonarack_state: ResMut<'w, tonarack::core::state::TonaRackState>,
    port_map: Option<Res<'w, tonarack::ui::widgets::cables_3d::PortVisualMap>>,
    port_query: screenshot_ui::PortNodeQuery<'w, 's>,
    cable_query: Query<'w, 's, &'static tonarack::ui::widgets::cables_3d::Cable3d>,
    scroll_query: Query<
        'w,
        's,
        (
            Entity,
            &'static mut tonarack::ui::widgets::scroll_container::ScrollContainer,
            Option<&'static mut bevy::ui::RelativeCursorPosition>,
        ),
    >,
    context_menu_state: Option<ResMut<'w, tonarack::ui::context_menu::ContextMenuState>>,
    transport: Option<ResMut<'w, tonarack::audio::music::Transport>>,
    mouse_wheel_writer: MessageWriter<'w, bevy::input::mouse::MouseWheel>,
    mouse_motion_writer: MessageWriter<'w, bevy::input::mouse::MouseMotion>,
    file_browser_query: Query<
        'w,
        's,
        &'static bevy::camera::visibility::RenderLayers,
        With<tonarack::ui::file_browser::FileBrowserPanel>,
    >,
    minimap_query: Query<
        'w,
        's,
        &'static bevy::camera::visibility::RenderLayers,
        With<tonarack::ui::widgets::minimap::Minimap>,
    >,
    knob_queries: screenshot_ui::KnobDemoQueries<'w, 's>,
}

fn phase_controller(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut test_state: ResMut<TestState>,
    mut interaction: Option<ResMut<tonarack::ui::interaction::InteractionState>>,
    mut queries: PhaseControllerQueries,
) {
    if test_state.taking_screenshot {
        return;
    }

    if test_state.in_video_phase {
        run_video_phase(
            &mut commands,
            &asset_server,
            &mut test_state,
            &mut interaction,
            &mut queries,
        );
        return;
    }

    test_state.frames_in_task += 1;

    let idx = test_state.current_index;
    if idx >= test_state.tasks.len() {
        return;
    }

    let task = test_state.tasks[idx].clone();

    // On frame 10 of task 0 (once cameras and canvas are ready) or frame 1 of subsequent tasks, handle preset loading
    let should_load = if idx == 0 {
        test_state.frames_in_task == 10
    } else {
        test_state.frames_in_task == 1
    };
    if should_load {
        // Clean up modal if previously open
        for modal_entity in queries.modal_query.iter() {
            commands.entity(modal_entity).try_despawn();
        }

        if let Some(preset) = task.preset {
            info!("Phase controller: Loading preset {:?}", preset);
            commands.write_message(LoadPresetEvent(preset));
            if let Some(ref mut t) = queries.transport {
                t.is_playing = true;
            }
        }

        if task.open_library
            && let Some(overlay_cam) = queries.overlay_cam_query.iter().next()
        {
            info!("Phase controller: Opening Library Browser Modal");
            tonarack::ui::library_browser::spawn_library_browser_modal(
                &mut commands,
                &asset_server,
                overlay_cam,
            );
        }
    }

    // Spawn the minimal preset graph after Preset::Empty has cleared the canvas
    if task.setup_minimal && test_state.frames_in_task == 4 {
        commands.queue(|world: &mut World| {
            bevy::ecs::system::RunSystemOnce::run_system_once(
                world,
                tonarack::ui::presets::setup_minimal_graph_system,
            )
            .expect("setup minimal graph system");
        });
    }
    if task.setup_minimal
        && test_state.frames_in_task == 6
        && let Some((_, window)) = queries.window_query.iter().next()
    {
        tonarack::ui::library::frame_graph_to_viewport(
            (50.0, 1350.0, 50.0, 340.0),
            window,
            &mut interaction,
            &mut queries.world_style_query,
        );
    }

    // Select a target module for close-up inspection if requested
    if let Some(target_mod) = task.select_module
        && test_state.frames_in_task == 8
    {
        for (entity, mod_type) in queries.modules_query.iter() {
            if mod_type.0 == target_mod {
                commands
                    .entity(entity)
                    .insert(tonarack::ui::widgets::Selected);
            } else {
                commands
                    .entity(entity)
                    .remove::<tonarack::ui::widgets::Selected>();
            }
        }
    }

    // Apply zoom override if requested
    if let Some(zoom) = task.zoom
        && let Some(ref mut is) = interaction
    {
        is.zoom_level = zoom;
        is.target_zoom_level = zoom;
        if let Some(mut style) = queries.world_style_query.iter_mut().next() {
            let win_center_x = 700.0;
            let win_center_y = 350.0;
            let center_x = 720.0;
            let center_y = 330.0;
            style.left = Val::Px(win_center_x / zoom - center_x);
            style.top = Val::Px(win_center_y / zoom - center_y);
        }
    }

    // Wait frames for layout and rendering to settle
    if test_state.frames_in_task == 20 || test_state.frames_in_task == 38 {
        screenshot_ui::inject_demo_chord(&mut queries.knob_queries);
    }
    let wait_frames = if idx == 0 { 90 } else { 50 };
    if test_state.frames_in_task >= wait_frames {
        for (_, port, _) in queries.port_query.iter() {
            assert_ne!(
                port.node_id,
                tonarack::audio::graph::NodeId(uuid::Uuid::nil()),
                "Orphaned nil-NodeId port ('{}') found in {}",
                port.pin_id,
                task.filename
            );
        }
        for cam in queries.camera_query.iter() {
            commands.entity(cam).insert((
                bevy::core_pipeline::tonemapping::Tonemapping::None,
                bevy::render::view::ColorGrading::default(),
            ));
        }

        if let Some((window, _)) = queries.window_query.iter().next() {
            info!("Triggering screenshot for {}", task.filename);
            commands.spawn(Screenshot::window(window));
            test_state.taking_screenshot = true;
        }
    }
}

fn run_video_phase(
    commands: &mut Commands,
    asset_server: &Res<AssetServer>,
    test_state: &mut ResMut<TestState>,
    interaction: &mut Option<ResMut<tonarack::ui::interaction::InteractionState>>,
    queries: &mut PhaseControllerQueries,
) {
    // Warmup: load EurorackVibes, close modals, start transport, and let layout & cables settle.
    if test_state.video_warmup_frames < 55 {
        test_state.video_warmup_frames += 1;
        if test_state.video_warmup_frames == 1 {
            for modal_entity in queries.modal_query.iter() {
                commands.entity(modal_entity).try_despawn();
            }
            commands.write_message(LoadPresetEvent(Preset::EurorackVibes));
            if let Some(ref mut t) = queries.transport {
                t.is_playing = true;
            }
        }
        if test_state.video_warmup_frames == 12 {
            screenshot_ui::spawn_tonalang_into_graph(
                commands,
                &mut test_state.knob_demo,
                &queries.modules_query,
                &queries.knob_queries,
            );
        }
        if test_state.video_warmup_frames == 22 || test_state.video_warmup_frames == 40 {
            screenshot_ui::inject_demo_chord(&mut queries.knob_queries);
        }
        if test_state.video_warmup_frames == 35
            && let Some((_, window)) = queries.window_query.iter().next()
        {
            let bounds = tonarack::ui::library::calculate_graph_bounds(&queries.tonarack_state)
                .unwrap_or((50.0, 2180.0, 50.0, 860.0));
            tonarack::ui::library::frame_graph_to_viewport(
                bounds,
                window,
                interaction,
                &mut queries.world_style_query,
            );
        }
        if test_state.video_warmup_frames == 50 {
            let fb_layers = queries
                .file_browser_query
                .iter()
                .next()
                .expect("FileBrowserPanel must have RenderLayers");
            assert!(
                fb_layers.intersects(&bevy::camera::visibility::RenderLayers::layer(1)),
                "FileBrowserPanel must be on OverlayCamera RenderLayers::layer(1)"
            );
            let minimap_layers = queries
                .minimap_query
                .iter()
                .next()
                .expect("Minimap must have RenderLayers");
            assert!(
                minimap_layers.intersects(&bevy::camera::visibility::RenderLayers::layer(1)),
                "Minimap must be on OverlayCamera RenderLayers::layer(1)"
            );
        }
        return;
    }

    let vf = test_state.video_frame;
    if vf >= TOTAL_VIDEO_FRAMES {
        return;
    }

    if !test_state.video_step_ready {
        tonarack::audio::backend::allow_audio_recording_samples(2 * 512 * 2);
        drive_video_frame_step(vf, commands, asset_server, test_state, interaction, queries);
        test_state.video_step_ready = true;
        return;
    }

    let rem_chunks = if vf.is_multiple_of(8) && vf < 168 {
        2
    } else {
        1
    };
    tonarack::audio::backend::allow_audio_recording_samples(rem_chunks * 512 * 2);
    tonarack::audio::backend::wait_for_recorded_samples_drain(std::time::Duration::from_millis(25));

    // Verify post-step invariants before capturing this video frame
    verify_video_frame_invariants(vf, test_state, interaction.as_ref(), queries);

    if let Some((window, _)) = queries.window_query.iter().next() {
        commands.spawn(Screenshot::window(window));
        test_state.taking_screenshot = true;
    }
}

fn drive_video_frame_step(
    vf: u32,
    commands: &mut Commands,
    asset_server: &Res<AssetServer>,
    test_state: &mut ResMut<TestState>,
    interaction: &mut Option<ResMut<tonarack::ui::interaction::InteractionState>>,
    queries: &mut PhaseControllerQueries,
) {
    if vf == 55
        && let Some((_, window)) = queries.window_query.iter().next()
    {
        let bounds = tonarack::ui::library::calculate_graph_bounds(&queries.tonarack_state)
            .unwrap_or((50.0, 2180.0, 50.0, 860.0));
        tonarack::ui::library::frame_graph_to_viewport(
            bounds,
            window,
            interaction,
            &mut queries.world_style_query,
        );
    }

    let Some(is) = interaction.as_mut() else {
        return;
    };

    if vf.is_multiple_of(18) || vf == 131 {
        screenshot_ui::inject_demo_chord_for_frame(vf, &mut queries.knob_queries);
    } else if vf % 18 == 6 && vf != 132 {
        screenshot_ui::release_demo_chord(&mut queries.knob_queries);
    }

    match vf {
        0..=9 => {
            is.cursor_pos = Vec2::new(630.0, 390.0);
        }
        10..=26 => {
            // Smooth cursor-anchored zoom in via MouseWheel events (centered on Note to Freq + Wavetable)
            is.cursor_pos = Vec2::new(630.0, 390.0);
            queries
                .mouse_wheel_writer
                .write(bevy::input::mouse::MouseWheel {
                    unit: bevy::input::mouse::MouseScrollUnit::Line,
                    x: 0.0,
                    y: 0.58,
                    phase: bevy::input::touch::TouchPhase::Moved,
                    window: Entity::PLACEHOLDER,
                });
        }
        27..=37 => {
            // Let exponential zoom smoothing finish converging smoothly
            is.cursor_pos = Vec2::new(630.0, 390.0);
        }
        38..=52 => {
            // Smooth zoom out + background pan
            is.cursor_pos = Vec2::new(630.0, 390.0);
            queries
                .mouse_wheel_writer
                .write(bevy::input::mouse::MouseWheel {
                    unit: bevy::input::mouse::MouseScrollUnit::Line,
                    x: 0.0,
                    y: -0.50,
                    phase: bevy::input::touch::TouchPhase::Moved,
                    window: Entity::PLACEHOLDER,
                });
            is.mode = tonarack::ui::interaction::InteractionMode::Panning;
            queries
                .mouse_motion_writer
                .write(bevy::input::mouse::MouseMotion {
                    delta: Vec2::new(-12.0, -5.0),
                });
        }
        53..=61 => {
            is.mode = tonarack::ui::interaction::InteractionMode::Idle;
            if vf == 61
                && let Some(ref pvm) = queries.port_map
            {
                test_state.knob_demo.baseline_port_positions = pvm
                    .map
                    .iter()
                    .map(|(k, (pos, _))| (k.clone(), *pos))
                    .collect();
            }
        }
        62 => {
            // Unplug an existing visual cable and plan a drag to an invalid port then back to the valid port
            if let Some((cam, cam_gt, _)) = queries.cable_cam_query.iter().next()
                && let Some(ref pvm) = queries.port_map
                && let Some(wire) = queries
                    .audio_graph
                    .wires
                    .iter()
                    .find(|w| {
                        w.source_pin == "out"
                            && w.target_pin == "in"
                            && pvm
                                .get_port(w.source_node, &w.source_pin)
                                .is_some_and(|(p, _)| {
                                    cam.world_to_viewport(cam_gt, *p).is_ok_and(|s| {
                                        s.x > 260.0 && s.x < 1350.0 && s.y > 70.0 && s.y < 720.0
                                    })
                                })
                            && pvm
                                .get_port(w.target_node, &w.target_pin)
                                .is_some_and(|(p, _)| {
                                    cam.world_to_viewport(cam_gt, *p).is_ok_and(|s| {
                                        s.x > 260.0 && s.x < 1350.0 && s.y > 70.0 && s.y < 720.0
                                    })
                                })
                    })
                    .cloned()
            {
                let src_world = pvm
                    .get_port(wire.source_node, &wire.source_pin)
                    .map_or(Vec3::ZERO, |(p, _)| *p);
                let dst_world = pvm
                    .get_port(wire.target_node, &wire.target_pin)
                    .map_or(Vec3::new(200.0, 0.0, 0.0), |(p, _)| *p);
                let valid_screen = cam
                    .world_to_viewport(cam_gt, dst_world)
                    .unwrap_or(Vec2::new(900.0, 420.0));
                let start_screen = cam
                    .world_to_viewport(cam_gt, src_world)
                    .unwrap_or(Vec2::new(700.0, 420.0));

                // Find another visible output port (cand_is_input == false) on a different node for invalid snap demo
                let invalid_cand = pvm.map.iter().find_map(|((nid, pin), (pos, is_in))| {
                    if *nid != wire.source_node
                        && !*is_in
                        && let Ok(s) = cam.world_to_viewport(cam_gt, *pos)
                        && s.x > 160.0
                        && s.x < 1500.0
                        && s.y > 50.0
                        && s.y < 840.0
                        && s.distance(valid_screen) > 60.0
                    {
                        Some(((*nid, pin.clone()), s))
                    } else {
                        None
                    }
                });
                let invalid_port = invalid_cand.as_ref().map(|(k, _)| k.clone());
                let invalid_screen =
                    invalid_cand.map_or(start_screen + Vec2::new(120.0, -80.0), |(_, s)| s);

                let src_entity = queries
                    .port_query
                    .iter()
                    .find_map(|(e, p, _)| {
                        (p.node_id == wire.source_node && p.pin_id == wire.source_pin).then_some(e)
                    })
                    .unwrap_or(Entity::PLACEHOLDER);

                tonarack::ui::ui_actions::remove_connection(
                    &mut queries.audio_graph,
                    &mut queries.tonarack_state,
                    &wire.source_node,
                    &wire.source_pin,
                    &wire.target_node,
                    &wire.target_pin,
                );
                commands.write_message(tonarack::audio::graph::WireDisconnected(wire.clone()));

                is.cursor_pos = valid_screen;
                is.drag_start_screen_pos = Some(Vec2::splat(f32::MAX / 2.0));
                is.detached_port = Some((wire.target_node, wire.target_pin.clone()));
                is.mode = tonarack::ui::interaction::InteractionMode::DraggingWire {
                    source_node: wire.source_node,
                    source_pin: wire.source_pin.clone(),
                    source_entity: src_entity,
                };

                test_state.wire_plan = Some(WireDemoPlan {
                    src_node: wire.source_node,
                    src_pin: wire.source_pin,
                    src_entity,
                    dst_node: wire.target_node,
                    dst_pin: wire.target_pin,
                    invalid_port,
                    start_screen: valid_screen,
                    invalid_screen,
                    valid_screen,
                });
            }
        }
        63..=77 => {
            if let Some(ref mut plan) = test_state.wire_plan {
                if let Some((cam, cam_gt, _)) = queries.cable_cam_query.iter().next()
                    && let Some(ref pvm) = queries.port_map
                {
                    if let Some((ref inv_nid, ref inv_pin)) = plan.invalid_port
                        && let Some((pos, _)) = pvm.get_port(*inv_nid, inv_pin)
                        && let Ok(s) = cam.world_to_viewport(cam_gt, *pos)
                    {
                        plan.invalid_screen = s;
                    } else if let Some(((nid, pin), s)) =
                        pvm.map.iter().find_map(|((nid, pin), (pos, is_in))| {
                            if *nid != plan.src_node
                                && !*is_in
                                && let Ok(s) = cam.world_to_viewport(cam_gt, *pos)
                                && s.distance(plan.valid_screen) > 45.0
                            {
                                Some(((*nid, pin.clone()), s))
                            } else {
                                None
                            }
                        })
                    {
                        plan.invalid_port = Some((nid, pin));
                        plan.invalid_screen = s;
                    }
                }
                let t = ((vf - 62) as f32 / 12.0).clamp(0.0, 1.0);
                is.cursor_pos = plan.start_screen.lerp(plan.invalid_screen, t);
            }
        }
        78..=93 => {
            if let Some(ref mut plan) = test_state.wire_plan {
                if let Some((cam, cam_gt, _)) = queries.cable_cam_query.iter().next()
                    && let Some(ref pvm) = queries.port_map
                    && let Some((pos, _)) = pvm.get_port(plan.dst_node, &plan.dst_pin)
                    && let Ok(s) = cam.world_to_viewport(cam_gt, *pos)
                {
                    plan.valid_screen = s;
                }
                let t = ((vf - 78) as f32 / 12.0).clamp(0.0, 1.0);
                is.cursor_pos = plan.invalid_screen.lerp(plan.valid_screen, t);
            }
        }
        94 => {
            // Plug the cable into the valid target port
            if let Some(plan) = test_state.wire_plan.clone() {
                assert_ne!(plan.src_entity, Entity::PLACEHOLDER);
                assert!(
                    tonarack::ui::ui_actions::spawn_connection(
                        &mut queries.audio_graph,
                        &mut queries.tonarack_state,
                        plan.src_node,
                        plan.src_pin.clone(),
                        plan.dst_node,
                        plan.dst_pin.clone(),
                    )
                    .is_none()
                );
                commands.write_message(tonarack::audio::graph::WireConnected(
                    tonarack::audio::graph::Wire {
                        source_node: plan.src_node,
                        source_pin: plan.src_pin,
                        target_node: plan.dst_node,
                        target_pin: plan.dst_pin,
                    },
                ));
                is.mode = tonarack::ui::interaction::InteractionMode::Idle;
                is.hovered_port = None;
                is.detached_port = None;
            }
        }
        95..=99 => {
            let cam_opt = queries.cable_cam_query.iter().next();
            screenshot_ui::drive_stem_routing_step(
                vf,
                commands,
                &test_state.knob_demo,
                is,
                queries.port_map.as_deref(),
                cam_opt,
                (
                    &mut queries.audio_graph,
                    &mut queries.tonarack_state,
                    &queries.port_query,
                ),
            );
        }
        101..=149 => {
            screenshot_ui::drive_knob_and_widget_steps(
                vf,
                commands,
                &mut test_state.knob_demo,
                is,
                &queries.modules_query,
                &mut queries.tonarack_state,
                &mut queries.knob_queries,
            );
        }
        150 => {
            screenshot_ui::set_virtual_keyboard_open(commands, &mut queries.knob_queries, false);
            test_state.zoom_before_modal_scroll = is.target_zoom_level;
            if let Some(overlay_cam) = queries.overlay_cam_query.iter().next() {
                tonarack::ui::library_browser::spawn_library_browser_modal(
                    commands,
                    asset_server,
                    overlay_cam,
                );
            }
        }
        151..=160 => {
            for (_, _, opt_rcp) in &mut queries.scroll_query {
                if let Some(mut rcp) = opt_rcp {
                    rcp.cursor_over = true;
                    rcp.normalized = Some(Vec2::ZERO);
                }
            }
            queries
                .mouse_wheel_writer
                .write(bevy::input::mouse::MouseWheel {
                    unit: bevy::input::mouse::MouseScrollUnit::Pixel,
                    x: 0.0,
                    y: -12.4,
                    phase: bevy::input::touch::TouchPhase::Moved,
                    window: Entity::PLACEHOLDER,
                });
        }
        161 => {
            for modal_entity in queries.modal_query.iter() {
                commands.entity(modal_entity).try_despawn();
            }
            screenshot_ui::open_file_browser_for_demo(commands, &queries.knob_queries);
            if let Some(ref mut cm) = queries.context_menu_state {
                cm.is_open = true;
                cm.position = Vec2::new(680.0, 220.0);
                cm.world_position = Vec2::new(680.0, 220.0);
                cm.context = tonarack::ui::context_menu::MenuContext::Global;
            }
        }
        162..=169 => {
            for (_, _, opt_rcp) in &mut queries.scroll_query {
                if let Some(mut rcp) = opt_rcp {
                    rcp.cursor_over = true;
                    rcp.normalized = Some(Vec2::ZERO);
                }
            }
            let row_step_px = (130.0 / queries.ui_scale.0.max(0.01)) / 8.0;
            queries
                .mouse_wheel_writer
                .write(bevy::input::mouse::MouseWheel {
                    unit: bevy::input::mouse::MouseScrollUnit::Pixel,
                    x: 0.0,
                    y: -row_step_px,
                    phase: bevy::input::touch::TouchPhase::Moved,
                    window: Entity::PLACEHOLDER,
                });
        }
        _ => {}
    }
}

fn verify_video_frame_invariants(
    vf: u32,
    test_state: &mut ResMut<TestState>,
    interaction: Option<&ResMut<tonarack::ui::interaction::InteractionState>>,
    queries: &PhaseControllerQueries,
) {
    let Some(is) = interaction else {
        return;
    };

    // 1. Verify effective UI zoom (`UiScale * GraphScaler.UiTransform`) and CableCamera stay locked
    if let Some((_, _, Projection::Orthographic(ortho))) = queries.cable_cam_query.iter().next() {
        let cam_zoom = 1.0 / ortho.scale;
        let effective_zoom = tonarack::ui::editor::effective_graph_zoom(
            queries.ui_scale.0,
            queries.scaler_query.iter().next(),
        );
        assert!(
            (effective_zoom - cam_zoom).abs() < 0.001,
            "Frame {vf}: effective UI zoom ({effective_zoom}) must match 1.0 / ortho.scale ({cam_zoom})"
        );
    }

    if matches!(vf, 5 | 61 | 100) {
        if vf == 5 {
            screenshot_ui::verify_visualizer_and_layout(&queries.knob_queries);
        }
        screenshot_ui::verify_dynamic_n_plus_1_ports(
            &queries.audio_graph,
            &queries.modules_query,
            &queries.port_query,
            &queries.knob_queries,
        );
    }

    if matches!(vf, 64 | 76 | 92 | 100)
        && let Some(ref pvm) = queries.port_map
    {
        for ((nid, pin), (pos, _)) in &pvm.map {
            if let Some(base_pos) = test_state
                .knob_demo
                .baseline_port_positions
                .get(&(*nid, pin.clone()))
            {
                let jump = (*pos - *base_pos).length();
                assert!(
                    jump < 1.0,
                    "Frame {vf}: Port {nid:?}:{pin} jumped by {jump:.2}px during wire drag!"
                );
            }
        }
    }

    if vf == 9 {
        test_state.zoom_history.clear();
        test_state.zoom_history.push(is.zoom_level);
    }
    if (10..=37).contains(&vf) {
        test_state.zoom_history.push(is.zoom_level);
    }
    if vf == 37 {
        let start_zoom = match test_state.zoom_history.first() {
            Some(&z) => z.max(0.01),
            None => 1.0,
        };
        let zoom_ratio = is.zoom_level / start_zoom;
        assert!(
            zoom_ratio > 1.35,
            "Smooth zoom-in ratio should exceed 1.35x (start={start_zoom}, end={}, ratio={zoom_ratio})",
            is.zoom_level
        );
        for pair in test_state.zoom_history.windows(2) {
            assert!(
                pair[1] >= pair[0] - 1e-5,
                "Zoom-in must be monotonically non-decreasing: {} -> {}",
                pair[0],
                pair[1]
            );
        }
    }

    if vf == 76 {
        let drag_cable = queries
            .cable_query
            .iter()
            .find(|c| c.is_drag)
            .expect("Drag cable must exist at frame 76");
        assert_eq!(
            drag_cable.color,
            tonarack::ui::widgets::cables_3d::WIRE_SNAP_INVALID,
            "Dragging cable over an output port must show WIRE_SNAP_INVALID (red)"
        );
    }

    if vf == 92 {
        let drag_cable = queries
            .cable_query
            .iter()
            .find(|c| c.is_drag)
            .expect("Drag cable must exist at frame 92");
        assert_eq!(
            drag_cable.color,
            tonarack::ui::widgets::cables_3d::WIRE_SNAP_VALID,
            "Dragging cable over a compatible input port must show WIRE_SNAP_VALID (green)"
        );
    }

    if vf == 100
        && let Some(ref plan) = test_state.wire_plan
    {
        let connected = queries.audio_graph.wires.iter().any(|w| {
            w.source_node == plan.src_node
                && w.source_pin == plan.src_pin
                && w.target_node == plan.dst_node
                && w.target_pin == plan.dst_pin
        });
        assert!(
            connected,
            "Replugged cable must be present in AudioGraph.wires"
        );
        if let (Some(vs_id), Some(m_id)) = (
            test_state.knob_demo.tonalang_node_id,
            test_state.knob_demo.mixer_node_id,
        ) {
            let stem_routed = queries.audio_graph.wires.iter().any(|w| {
                w.source_node == vs_id
                    && w.source_pin == "stem_synth"
                    && w.target_node == m_id
                    && w.target_pin == "in4"
            });
            assert!(
                stem_routed,
                "Newly routed Tona:stem_synth -> Mixer:in4 cable must be present in AudioGraph.wires"
            );
            let mixer_out1_routed = queries
                .audio_graph
                .wires
                .iter()
                .any(|w| w.source_node == m_id && w.source_pin == "out1");
            assert!(
                mixer_out1_routed,
                "Newly routed Mixer:out1 cable must be present in AudioGraph.wires"
            );
        }
    }

    if (101..=149).contains(&vf) {
        screenshot_ui::verify_knob_and_widget_invariants(
            vf,
            &mut test_state.knob_demo,
            is,
            &queries.tonarack_state,
            &queries.knob_queries,
        );
        if vf == 104 {
            screenshot_ui::verify_visualizer_and_layout(&queries.knob_queries);
            let any_translucent = queries
                .cable_query
                .iter()
                .any(|c| !c.is_drag && c.current_opacity <= 0.25);
            assert!(
                any_translucent,
                "Frame 104: Cables crossing in front of selected Wavetable node must become translucent (opacity <= 0.25)"
            );
        }
        if vf == 133 {
            screenshot_ui::verify_visualizer_and_layout(&queries.knob_queries);
        }
        if vf == 110 {
            let any_manip_translucent = queries
                .cable_query
                .iter()
                .any(|c| !c.is_drag && c.current_opacity <= 0.16);
            assert!(
                any_manip_translucent,
                "Frame 110: Cables crossing in front of actively manipulated Wavetable node must fade further (opacity <= 0.16)"
            );
        }
    }

    if vf == 160 {
        assert!(
            (is.target_zoom_level - test_state.zoom_before_modal_scroll).abs() < 1e-4,
            "Scrolling inside LibraryBrowserModal must not zoom the background graph!"
        );
        let scroll_states: Vec<_> = queries
            .scroll_query
            .iter()
            .map(|(ent, sc, rcp)| {
                (
                    ent,
                    sc.scroll_offset,
                    sc.content_height,
                    rcp.map(|r| (r.cursor_over, r.normalized)),
                )
            })
            .collect();
        let any_scrolled = scroll_states.iter().any(|(_, off, _, _)| *off < -50.0);
        assert!(
            any_scrolled,
            "ScrollContainer inside LibraryBrowserModal must scroll when MouseWheel events arrive (ui_scale={}, containers={scroll_states:?})",
            queries.ui_scale.0
        );
    }
}

fn handle_screenshot(
    trigger: On<ScreenshotCaptured>,
    mut state: ResMut<TestState>,
    mut exit: bevy::prelude::MessageWriter<bevy::app::AppExit>,
) {
    let img = trigger.event().image.clone().try_into_dynamic().unwrap();

    if state.in_video_phase {
        let vf = state.video_frame;
        let frame_path = screenshot_ui::video_frames_dir().join(format!("frame_{vf:04}.ppm"));
        if let Err(e) = screenshot_ui::save_ppm(&img, &frame_path) {
            eprintln!(
                "Warning: Failed to save video frame {}: {e}",
                frame_path.display()
            );
        }

        let keyframe_name = match vf {
            5 => Some("tona_01_eurorack_vibes.png"),
            36 => Some("tona_02_zoom_in_smooth.png"),
            60 => Some("tona_03_zoom_out_overview.png"),
            61 => Some("tona_16_tona_we_have_to_go_deeper.png"),
            76 => Some("tona_04_cable_unplug_and_drag_invalid_red.png"),
            92 => Some("tona_05_cable_drag_valid_green_snap.png"),
            98 => Some("tona_17_tona_stem_to_mixer_in4.png"),
            100 => Some("tona_06_cable_replugged.png"),
            104 => Some("tona_09_node_expanded_knobs_initial.png"),
            114 => Some("tona_10_knobs_swept_high.png"),
            126 => Some("tona_11_knobs_momentum_coasted.png"),
            133 => Some("tona_12_radio_seed_snap_knobs.png"),
            135 => Some("tona_13_node_bypass_freeze.png"),
            143 => Some("tona_14_node_drag_cable_flex.png"),
            147 => Some("tona_15_node_header_collapsed.png"),
            160 => Some("tona_07_preset_library_scroll.png"),
            169 => Some("tona_08_context_menu_and_file_browser_scroll.png"),
            _ => None,
        };
        if let Some(name) = keyframe_name {
            let artifact_path = screenshot_ui::artifact_dir().join(name);
            if let Err(e) = img.save(&artifact_path) {
                eprintln!(
                    "Warning: Failed to save keyframe {}: {e}",
                    artifact_path.display()
                );
            } else {
                println!("Saved overhaul keyframe: {}", artifact_path.display());
            }
        }

        state.video_frame += 1;
        state.taking_screenshot = false;
        state.video_step_ready = false;

        if state.video_frame >= TOTAL_VIDEO_FRAMES {
            exit.write(bevy::app::AppExit::Success);
        }
        return;
    }

    let idx = state.current_index;

    if idx < state.tasks.len() {
        let task = &state.tasks[idx];
        let screenshots_dir = screenshot_ui::preset_screenshots_dir();
        let dest_path = screenshots_dir.join(&task.filename);
        if let Err(e) = std::fs::create_dir_all(&screenshots_dir) {
            eprintln!("Warning: Failed to create screenshot dir: {e}");
        }
        if let Err(e) = img.save(&dest_path) {
            eprintln!(
                "Warning: Failed to save screenshot to {}: {e}",
                dest_path.display()
            );
        }
        info!("Saved screenshot to {}", dest_path.display());
        println!(
            "SUCCESS: Visual test saved screenshot to {}",
            dest_path.display()
        );

        state.current_index += 1;
        state.frames_in_task = 0;
        state.taking_screenshot = false;

        if state.current_index >= state.tasks.len() {
            println!(
                "All {} preset screenshots captured! Starting 120-frame overhaul video & interaction phase...",
                state.tasks.len()
            );
            state.in_video_phase = true;
        }
    }
}

#[test]
fn test_sampler_e2e_workflow() {
    bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    screenshot_ui::verify_sampler_e2e_workflow();
}
