//! Headless Vulkan screenshot, video, and `AccessKit` showcase for VUT v2.
//!
//! Usage:
//!   `cargo run --example vut_showcase -- --mode <mode> --out-dir <dir>`
//!
//! Modes:
//!   - `gallery`          (1440x900: 4 theme/RTL PNGs of ALL widgets + `a11y_tree_dump.txt`)
//!   - `overlay-2d`       (1280x720: `Camera2d` sprites behind frosted/liquid glass -> PNG)
//!   - `overlay-3d`       (1280x720: `Camera3d` lit PBR scene behind glass HUD + `RadialMenu` -> PNG)
//!   - `mobile-portrait`  (390x844: notch safe-area + 48dp touch targets + keyboard lift -> PNG)
//!   - `mobile-landscape` (844x390: `NavigationRail` + `ResponsiveStack` -> PNG)
//!   - `video-keyboard`   (1280x720 @ 30fps MP4: Tab, modal trap, Escape, IME, `AccessKit`, themes)
//!   - `video-touch-3d`   (1280x720 @ 30fps MP4: 3D glass + simulated touch, pinch, swipe, diurnal)

#![forbid(unsafe_code)]

mod capture;
mod cli;
mod contours_scene;
mod docking_scene;
mod game_world_3d;
mod markdown_scene;
mod mobile_and_hud_scenes;
mod nav_video_scene;
mod navigator_scene;
mod perf_videos;
mod responsive_video_scene;
mod scenes;
mod spatial_3d_scene;
mod vector_scene;

use std::{path::PathBuf, time::Duration};

use accesskit::{Action, ActionData};
use bevy::{
    a11y::{AccessibilityNode, ActionRequest},
    app::{AppExit, RunMode, ScheduleRunnerPlugin},
    asset::AssetPlugin,
    camera::{ImageRenderTarget, RenderTarget},
    core_pipeline::tonemapping::Tonemapping,
    input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    render::{
        RenderPlugin,
        settings::{Backends, PowerPreference, RenderCreation, WgpuSettings},
    },
    text::FontSource,
    time::TimeUpdateStrategy,
    window::{ExitCondition, Ime},
    winit::WinitPlugin,
};
use capture::{
    CaptureController, Mp4Pipe, OffscreenTarget, PendingPng, create_offscreen_target,
    ensure_readback_attached, on_readback_complete, verify_golden_dir,
};
use cli::{ShowcaseMode, VIDEO_TOTAL_FRAMES, dump_a11y_tree, parse_cli};
use contours_scene::spawn_contours_and_skins_scene;
use docking_scene::{spawn_docking_scene, spawn_mobile_native_flat_scene};
use markdown_scene::spawn_markdown_and_md_tmpl_scene;
use mobile_and_hud_scenes::{spawn_game_hud_suite_scene, spawn_mobile_hybrid_suite_scene};
use navigator_scene::spawn_navigator_showcase_scene;
use perf_videos::{
    PERF_VIDEO_FRAMES, PerfBenchmarkTracker, PerfOverlayAnchor, PerfVideoDriver,
    spawn_animations_perf_scene, spawn_perf_overlay_hud, step_video_animations, step_video_docking,
    step_video_hud, update_telemetry_label,
};
use scenes::{
    ShowcaseActors, ShowcaseSpinner, spawn_all_widgets_gallery, spawn_mobile_scene,
    spawn_overlay_2d_scene, spawn_overlay_3d_scene, spawn_rich_2d_backdrop, spawn_rich_3d_scene,
    spawn_video_keyboard_scene,
};
use spatial_3d_scene::{
    SpatialDiegeticCounter, SpatialDiegeticMeter, SpatialDiegeticPlane,
    spawn_spatial_3d_glass_scene, step_video_spatial_3d,
};
use vut::{
    A11yAnnouncer, A11yPreferencesRes, ActiveFocusScope, AnimatedNumber, FocusManager,
    FocusScopeStackRes, HostInsets, InputModality, OverlayCameraTarget, Presence, RadialMenuState,
    SegmentedControlState, SelectThemeId, SubtitleQueue, TextDirectionRes, ThemeBlenderRes,
    ThemeFonts, ToastQueue, ViewportMetricsRes, VutGamePlugin, pop_focus_trap, push_focus_trap,
    set_focus,
};
use vut_core::{
    SafeAreaInsets, SoftwareKeyboardInset, TextDirection, ThemeBlender, ViewportMetrics,
    tokens::presets,
};

#[derive(Resource, Debug)]
struct ShowcaseConfig {
    mode: ShowcaseMode,
    out_dir: PathBuf,
    no_ui: bool,
    frame: u32,
    a11y_dumped: bool,
    gallery_stage: u8,
    stage_readbacks: u32,
}

#[derive(Resource, Debug, Clone)]
struct ShowcaseFontHandles {
    sans: Handle<Font>,
    display: Handle<Font>,
    mono: Handle<Font>,
}

fn apply_showcase_proportional_fonts(
    handles: Option<Res<ShowcaseFontHandles>>,
    mut theme_fonts: ResMut<ThemeFonts>,
    mut raw_texts: Query<&mut TextFont, Without<vut::ThemedStyle>>,
) {
    let Some(h) = handles else {
        return;
    };
    let target_sans = FontSource::Handle(h.sans.clone());
    let target_display = FontSource::Handle(h.display.clone());
    let target_mono = FontSource::Handle(h.mono.clone());
    if theme_fonts.sans != target_sans
        || theme_fonts.display != target_display
        || theme_fonts.mono != target_mono
    {
        theme_fonts.sans = target_sans.clone();
        theme_fonts.display = target_display;
        theme_fonts.mono = target_mono;
    }
    for mut tf in &mut raw_texts {
        if tf.font != target_sans {
            tf.font = target_sans.clone();
        }
    }
}

fn main() {
    let cli = match parse_cli() {
        Ok(v) => v,
        Err(err) => {
            eprintln!("vut_showcase CLI error: {err}");
            std::process::exit(2);
        }
    };
    if let Some(ref golden_dir) = cli.verify_golden {
        if let Err(err) = verify_golden_dir(&cli.out_dir, golden_dir, cli.min_ssim, cli.max_delta) {
            eprintln!("vut_showcase SSIM FAIL: {err}");
            std::process::exit(1);
        }
        return;
    }

    let mode = cli.mode;
    let out_dir = cli.out_dir;
    let bench_frames = cli.bench_frames;
    let (w, h) = mode.dimensions();
    let scale = if bench_frames.is_some() {
        1.0
    } else {
        mode.default_scale_factor()
    };
    let frame_dt = Duration::from_secs_f64(1.0 / f64::from(mode.fps()));
    let assets_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");

    let mut app = App::new();
    app.add_plugins((
        DefaultPlugins
            .set(AssetPlugin {
                file_path: assets_path.to_string_lossy().into_owned(),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                    backends: Some(Backends::VULKAN),
                    power_preference: PowerPreference::HighPerformance,
                    ..default()
                })),
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<WinitPlugin>(),
        ScheduleRunnerPlugin {
            run_mode: RunMode::Loop { wait: None },
        },
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(frame_dt))
    .insert_resource(ClearColor(
        if matches!(mode, ShowcaseMode::VideoNavigation) {
            Color::srgb(0.963, 0.960, 0.953)
        } else if matches!(
            mode,
            ShowcaseMode::Svg | ShowcaseMode::VideoVectors | ShowcaseMode::VideoResponsive
        ) {
            Color::srgb(0.953, 0.957, 0.969)
        } else if matches!(
            mode,
            ShowcaseMode::GameHud
                | ShowcaseMode::VideoHud
                | ShowcaseMode::Overlay3d
                | ShowcaseMode::VideoTouch3d
                | ShowcaseMode::Contours
        ) {
            game_world_3d::GAME_WORLD_SKY_COLOR
        } else {
            Color::srgb(0.024, 0.032, 0.068)
        },
    ))
    .insert_resource(vut::MotionClockOverride {
        fixed_dt_secs: bench_frames.is_none().then_some(frame_dt.as_secs_f32()),
    })
    .insert_resource(ShowcaseConfig {
        mode,
        out_dir,
        no_ui: cli.no_ui,
        frame: 0,
        a11y_dumped: false,
        gallery_stage: 0,
        stage_readbacks: 0,
    })
    .insert_resource(PerfBenchmarkTracker::new(bench_frames, mode.label()))
    .insert_resource(ShowcaseActors::default())
    .insert_resource(CaptureController::default())
    .add_plugins(VutGamePlugin)
    .add_message::<ActionRequest>()
    .add_message::<Ime>()
    .add_systems(Startup, setup_scene)
    .add_systems(
        Update,
        (
            apply_showcase_proportional_fonts,
            animate_3d_spinners,
            drive_showcase_timeline,
            drive_spatial_3d_scene,
            drive_vector_scene,
            drive_navigation_video_scene,
            drive_responsive_video_scene,
            drive_perf_videos_and_bench,
        )
            .chain(),
    )
    .insert_resource(ViewportMetricsRes(ViewportMetrics::from_logical(
        w as f32, h as f32, scale,
    )));

    if bench_frames.is_none() {
        app.add_observer(on_readback_complete).add_systems(
            Update,
            ensure_readback_attached.before(drive_showcase_timeline),
        );
    }

    let exit = app.run();
    if exit != AppExit::Success {
        std::process::exit(1);
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct SetupSceneCtx<'w> {
    cfg: Res<'w, ShowcaseConfig>,
    asset_server: Res<'w, AssetServer>,
    images: ResMut<'w, Assets<Image>>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    actors: ResMut<'w, ShowcaseActors>,
    theme_select: MessageWriter<'w, SelectThemeId>,
    host_insets: ResMut<'w, HostInsets>,
    modality: ResMut<'w, InputModality>,
    overlay_cam: ResMut<'w, OverlayCameraTarget>,
    viewport: Res<'w, ViewportMetricsRes>,
    toast_queue: ResMut<'w, ToastQueue>,
    subtitle_queue: ResMut<'w, SubtitleQueue>,
}

fn setup_scene(
    mut commands: Commands,
    mut ctx: SetupSceneCtx,
    mut theme_fonts: ResMut<ThemeFonts>,
) {
    let sans = ctx.asset_server.load("fonts/NotoSans-Regular.ttf");
    let display = ctx.asset_server.load("fonts/PlusJakartaSans-SemiBold.ttf");
    let mono = ctx.asset_server.load("fonts/NotoSansMono-Regular.ttf");
    theme_fonts.sans = FontSource::Handle(sans.clone());
    theme_fonts.display = FontSource::Handle(display.clone());
    theme_fonts.mono = FontSource::Handle(mono.clone());
    commands.insert_resource(ShowcaseFontHandles {
        sans,
        display,
        mono,
    });

    let (w, h) = ctx.cfg.mode.dimensions();
    let scale = ctx.viewport.0.scale_factor.max(1.0);
    let phys_w = ((w as f32) * scale).round() as u32;
    let phys_h = ((h as f32) * scale).round() as u32;
    let target_img = create_offscreen_target(&mut ctx.images, phys_w, phys_h);
    commands.insert_resource(OffscreenTarget {
        image: target_img.clone(),
        width: phys_w,
        height: phys_h,
    });
    let render_target = RenderTarget::Image(ImageRenderTarget {
        handle: target_img,
        scale_factor: scale,
    });

    let uses_game_world = matches!(
        ctx.cfg.mode,
        ShowcaseMode::GameHud
            | ShowcaseMode::VideoHud
            | ShowcaseMode::Overlay3d
            | ShowcaseMode::VideoTouch3d
            | ShowcaseMode::Contours
    );
    let camera = if ctx.cfg.mode.uses_3d() {
        if uses_game_world {
            game_world_3d::spawn_game_world_3d_scene(
                &mut commands,
                &mut ctx.meshes,
                &mut ctx.materials,
            );
            commands
                .spawn((
                    Camera3d::default(),
                    Camera::default(),
                    render_target,
                    Tonemapping::AcesFitted,
                    DistanceFog {
                        color: game_world_3d::GAME_WORLD_FOG_COLOR,
                        falloff: FogFalloff::Linear {
                            start: 10.0,
                            end: 42.0,
                        },
                        ..default()
                    },
                    Transform::from_xyz(0.0, 2.35, 8.6)
                        .looking_at(Vec3::new(0.0, 1.35, -3.2), Vec3::Y),
                ))
                .id()
        } else {
            spawn_rich_3d_scene(&mut commands, &mut ctx.meshes, &mut ctx.materials);
            commands
                .spawn((
                    Camera3d::default(),
                    Camera::default(),
                    render_target,
                    Tonemapping::AcesFitted,
                    Transform::from_xyz(0.0, 2.8, 8.8)
                        .looking_at(Vec3::new(0.0, 1.0, -2.5), Vec3::Y),
                ))
                .id()
        }
    } else {
        if !matches!(
            ctx.cfg.mode,
            ShowcaseMode::Svg
                | ShowcaseMode::VideoVectors
                | ShowcaseMode::VideoNavigation
                | ShowcaseMode::VideoResponsive
                | ShowcaseMode::VideoAnimations
                | ShowcaseMode::MobileNative
        ) {
            spawn_rich_2d_backdrop(&mut commands, w as f32, h as f32);
        }
        commands
            .spawn((Camera2d, Camera::default(), render_target))
            .id()
    };
    ctx.overlay_cam.0 = Some(camera);
    ctx.theme_select
        .write(SelectThemeId(String::from("frosted_dark")));
    if ctx.cfg.no_ui {
        return;
    }

    match ctx.cfg.mode {
        ShowcaseMode::Gallery => {
            spawn_all_widgets_gallery(&mut commands, camera, &mut ctx.actors);
        }
        ShowcaseMode::Overlay2d => {
            spawn_overlay_2d_scene(&mut commands, camera);
        }
        ShowcaseMode::Overlay3d => {
            spawn_overlay_3d_scene(&mut commands, camera, &mut ctx.actors, false);
        }
        ShowcaseMode::Docking => {
            spawn_docking_scene(&mut commands, camera);
        }
        ShowcaseMode::MobilePortrait => {
            *ctx.modality = InputModality::Touch;
            ctx.host_insets.safe_area = SafeAreaInsets {
                top: 47.0,
                right: 0.0,
                bottom: 34.0,
                left: 0.0,
            };
            ctx.host_insets.keyboard = SoftwareKeyboardInset {
                height_px: 180.0,
                animating: false,
            };
            spawn_mobile_scene(&mut commands, camera, false);
        }
        ShowcaseMode::MobileLandscape => {
            *ctx.modality = InputModality::Touch;
            ctx.host_insets.safe_area = SafeAreaInsets {
                top: 10.0,
                right: 34.0,
                bottom: 18.0,
                left: 34.0,
            };
            spawn_mobile_scene(&mut commands, camera, true);
        }
        ShowcaseMode::MobileNative => {
            *ctx.modality = InputModality::Touch;
            ctx.theme_select
                .write(SelectThemeId(String::from("mobile_native_light")));
            spawn_mobile_native_flat_scene(&mut commands, camera);
        }
        ShowcaseMode::MobileHybrid => {
            spawn_mobile_hybrid_suite_scene(&mut commands, camera, &mut ctx.toast_queue);
        }
        ShowcaseMode::GameHud => {
            spawn_game_hud_suite_scene(&mut commands, camera, &mut ctx.subtitle_queue);
        }
        ShowcaseMode::Markdown => {
            spawn_markdown_and_md_tmpl_scene(&mut commands, camera);
        }
        ShowcaseMode::Navigator => {
            spawn_navigator_showcase_scene(&mut commands, camera);
        }
        ShowcaseMode::Contours => {
            spawn_contours_and_skins_scene(&mut commands, camera);
        }
        ShowcaseMode::Svg | ShowcaseMode::VideoVectors => {
            ctx.theme_select
                .write(SelectThemeId(String::from("editorial_light")));
            vector_scene::spawn_svg_and_vectors_scene(&mut commands, camera);
        }
        ShowcaseMode::VideoKeyboard => {
            spawn_video_keyboard_scene(&mut commands, camera, &mut ctx.actors);
        }
        ShowcaseMode::VideoTouch3d => {
            spawn_overlay_3d_scene(&mut commands, camera, &mut ctx.actors, true);
        }
        ShowcaseMode::VideoAnimations => {
            spawn_animations_perf_scene(&mut commands, camera, &mut ctx.toast_queue);
        }
        ShowcaseMode::VideoDocking => {
            spawn_docking_scene(&mut commands, camera);
            spawn_perf_overlay_hud(&mut commands, camera, true, PerfOverlayAnchor::BottomRight);
        }
        ShowcaseMode::VideoHud => {
            spawn_game_hud_suite_scene(&mut commands, camera, &mut ctx.subtitle_queue);
            spawn_perf_overlay_hud(&mut commands, camera, false, PerfOverlayAnchor::TopLeft);
        }
        ShowcaseMode::VideoSpatial3d => {
            spawn_spatial_3d_glass_scene(
                &mut commands,
                camera,
                &mut ctx.images,
                &mut ctx.meshes,
                &mut ctx.materials,
            );
        }
        ShowcaseMode::VideoNavigation => {
            ctx.theme_select
                .write(SelectThemeId(String::from("editorial_light")));
            nav_video_scene::spawn_navigation_video_scene(&mut commands, camera);
        }
        ShowcaseMode::VideoResponsive => {
            ctx.theme_select
                .write(SelectThemeId(String::from("editorial_light")));
            responsive_video_scene::spawn_responsive_video_scene(&mut commands, camera);
        }
    }
}

fn animate_3d_spinners(time: Res<Time>, mut q: Query<(&ShowcaseSpinner, &mut Transform)>) {
    let dt = time.delta_secs();
    for (sp, mut tf) in &mut q {
        tf.rotate_y(sp.0 * dt);
        tf.rotate_x(sp.0 * 0.45 * dt);
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct TimelineResources<'w, 's> {
    cfg: ResMut<'w, ShowcaseConfig>,
    ctrl: ResMut<'w, CaptureController>,
    actors: Res<'w, ShowcaseActors>,
    theme_select: MessageWriter<'w, SelectThemeId>,
    kb_writer: MessageWriter<'w, KeyboardInput>,
    touch_writer: MessageWriter<'w, TouchInput>,
    ime_writer: MessageWriter<'w, Ime>,
    action_writer: MessageWriter<'w, ActionRequest>,
    a11y_prefs: ResMut<'w, A11yPreferencesRes>,
    announcer: ResMut<'w, A11yAnnouncer>,
    text_dir: ResMut<'w, TextDirectionRes>,
    blender: ResMut<'w, ThemeBlenderRes>,
    focus_stack: ResMut<'w, FocusScopeStackRes>,
    active_scope: ResMut<'w, ActiveFocusScope>,
    focus_mgr: ResMut<'w, FocusManager>,
    exit_writer: MessageWriter<'w, AppExit>,
    a11y_q: Query<'w, 's, (Entity, &'static AccessibilityNode)>,
    text_q: Query<'w, 's, &'static mut Text>,
    anim_num_q: Query<'w, 's, &'static mut AnimatedNumber>,
    presence_q: Query<'w, 's, &'static mut Presence>,
    seg_q: Query<'w, 's, &'static mut SegmentedControlState>,
    radial_q: Query<'w, 's, &'static mut RadialMenuState>,
    node_q: Query<'w, 's, &'static mut Node>,
    cam_tf_q: Query<'w, 's, &'static mut Transform, With<Camera3d>>,
}

fn drive_showcase_timeline(
    mut t: TimelineResources,
    tracker: Res<PerfBenchmarkTracker>,
    font_handles: Option<Res<ShowcaseFontHandles>>,
    fonts: Res<Assets<Font>>,
    mut commands: Commands,
) {
    if let Some(ref err) = t.ctrl.last_error {
        eprintln!("vut_showcase capture error: {err}");
        t.exit_writer.write(AppExit::error());
        return;
    }

    let f = t.cfg.frame;
    let fonts_ready = font_handles.as_deref().is_none_or(|h| {
        fonts.contains(&h.sans) && fonts.contains(&h.display) && fonts.contains(&h.mono)
    });
    if tracker.target_frames.is_none()
        && f > 4
        && f < 240
        && (!fonts_ready || t.ctrl.total_readbacks == 0)
    {
        // Wait for async font assets and initial GPU readback under heavy host I/O before capturing.
        return;
    }
    t.cfg.frame += 1;
    if tracker.target_frames.is_some() {
        return;
    }

    match t.cfg.mode {
        ShowcaseMode::Gallery => drive_gallery(f, &mut t),
        ShowcaseMode::Overlay2d => drive_single_png(f, "05_overlay_2d_canvas.png", &mut t),
        ShowcaseMode::Overlay3d => drive_single_png(f, "06_overlay_3d_scene.png", &mut t),
        ShowcaseMode::Docking => drive_single_png(f, "09_windows_and_docking.png", &mut t),
        ShowcaseMode::MobilePortrait => {
            drive_single_png(f, "07_responsive_mobile_portrait.png", &mut t);
        }
        ShowcaseMode::MobileLandscape => {
            drive_single_png(f, "08_responsive_mobile_landscape.png", &mut t);
        }
        ShowcaseMode::MobileNative => {
            drive_single_png(f, "10_mobile_native_flat.png", &mut t);
        }
        ShowcaseMode::MobileHybrid => {
            drive_single_png(f, "11_mobile_hybrid_suite.png", &mut t);
        }
        ShowcaseMode::GameHud => {
            drive_single_png(f, "12_game_hud_suite.png", &mut t);
        }
        ShowcaseMode::Markdown => {
            drive_single_png(f, "13_markdown_and_md_tmpl.png", &mut t);
        }
        ShowcaseMode::Navigator => {
            drive_single_png(f, "14_adaptive_navigator_suite.png", &mut t);
        }
        ShowcaseMode::Contours => {
            drive_single_png(f, "15_contours_and_skins.png", &mut t);
        }
        ShowcaseMode::VideoKeyboard => drive_video_keyboard(f, &mut t, &mut commands),
        ShowcaseMode::VideoTouch3d => drive_video_touch_3d(f, &mut t),
        ShowcaseMode::VideoAnimations => drive_perf_mp4(
            f,
            &mut t,
            "video_03_animations_and_springs.mp4",
            "video_03_keyframes",
        ),
        ShowcaseMode::VideoDocking => drive_perf_mp4(
            f,
            &mut t,
            "video_04_docking_and_motion.mp4",
            "video_04_keyframes",
        ),
        ShowcaseMode::VideoHud => drive_perf_mp4(
            f,
            &mut t,
            "video_05_hud_combat_60fps.mp4",
            "video_05_keyframes",
        ),
        ShowcaseMode::VideoSpatial3d => drive_perf_mp4(
            f,
            &mut t,
            "video_06_spatial_glass_3d_windows.mp4",
            "video_06_keyframes",
        ),
        ShowcaseMode::Svg => drive_single_png(f, "16_svg_and_vectors.png", &mut t),
        ShowcaseMode::VideoVectors => drive_perf_mp4(
            f,
            &mut t,
            "video_07_svg_and_vectors.mp4",
            "video_07_keyframes",
        ),
        ShowcaseMode::VideoNavigation => drive_perf_mp4(
            f,
            &mut t,
            "video_08_navigation_transitions.mp4",
            "video_08_keyframes",
        ),
        ShowcaseMode::VideoResponsive => drive_perf_mp4(
            f,
            &mut t,
            "video_09_responsive_fold_dpi.mp4",
            "video_09_keyframes",
        ),
    }
}

fn drive_vector_scene(
    cfg: Res<ShowcaseConfig>,
    actors: Option<Res<vector_scene::VectorVideoActors>>,
    menus: Query<&mut vut::RadialMenuState>,
    segs: Query<&mut SegmentedControlState>,
    blender: ResMut<ThemeBlenderRes>,
    commands: Commands,
) {
    if cfg.mode != ShowcaseMode::VideoVectors {
        return;
    }
    vector_scene::drive_vector_video(
        cfg.frame.saturating_sub(6),
        actors,
        menus,
        segs,
        blender,
        commands,
    );
}

fn drive_navigation_video_scene(
    cfg: Res<ShowcaseConfig>,
    mut params: nav_video_scene::NavVideoParams<'_, '_>,
    mut commands: Commands,
) {
    if cfg.mode != ShowcaseMode::VideoNavigation || cfg.frame < 6 {
        return;
    }
    nav_video_scene::step_navigation_video(cfg.frame - 6, &mut params, &mut commands);
}

fn drive_responsive_video_scene(
    cfg: Res<ShowcaseConfig>,
    mut params: responsive_video_scene::ResponsiveVideoParams<'_, '_>,
    mut commands: Commands,
) {
    if cfg.mode != ShowcaseMode::VideoResponsive || cfg.frame < 6 {
        return;
    }
    responsive_video_scene::step_responsive_video(cfg.frame - 6, &mut params, &mut commands);
}

fn drive_perf_mp4(f: u32, t: &mut TimelineResources, mp4: &str, kf: &str) {
    if f == 5 && !start_mp4_capture(t, mp4, kf) {
        return;
    }
    finish_video_if_complete(t);
}

fn drive_spatial_3d_scene(
    cfg: Res<ShowcaseConfig>,
    mut planes: Query<&mut Transform, (With<SpatialDiegeticPlane>, Without<Camera3d>)>,
    mut cams: Query<&mut Transform, (With<Camera3d>, Without<SpatialDiegeticPlane>)>,
    mut meters: Query<&mut vut::widgets::progress::ProgressBarState, With<SpatialDiegeticMeter>>,
    mut counters: Query<&mut AnimatedNumber, With<SpatialDiegeticCounter>>,
) {
    if cfg.mode != ShowcaseMode::VideoSpatial3d {
        return;
    }
    let f = cfg.frame.saturating_sub(1);
    step_video_spatial_3d(f, &mut planes, &mut cams, &mut meters, &mut counters);
}

fn drive_perf_videos_and_bench(
    cfg: Res<ShowcaseConfig>,
    mut tracker: ResMut<PerfBenchmarkTracker>,
    mut driver: PerfVideoDriver<'_, '_>,
    all_nodes: Query<(), With<Node>>,
    mut exit_writer: MessageWriter<AppExit>,
) {
    let f = cfg.frame.saturating_sub(1);
    if let Some(frame_ms) = tracker.record_frame()
        && !frame_ms.is_finite()
    {
        tracing::warn!("Non-finite showcase frame timing sample ignored: {frame_ms}");
    }

    match cfg.mode {
        ShowcaseMode::VideoAnimations => {
            step_video_animations(f, &mut driver);
            update_telemetry_label(&mut driver, &tracker, f);
        }
        ShowcaseMode::VideoDocking => {
            step_video_docking(f, &mut driver);
            update_telemetry_label(&mut driver, &tracker, f);
        }
        ShowcaseMode::VideoHud => {
            step_video_hud(f, &mut driver);
            update_telemetry_label(&mut driver, &tracker, f);
        }
        ShowcaseMode::VideoSpatial3d => {
            update_telemetry_label(&mut driver, &tracker, f);
        }
        _ => {}
    }

    if tracker.is_bench_complete() {
        let animated_widgets = driver.tiles.iter().len()
            + driver.tile_bars.iter().len()
            + driver.resource_bars.iter().len()
            + driver.cooldowns.iter().len()
            + driver.windows.iter().len();
        tracker.print_report(all_nodes.iter().len(), animated_widgets);
        exit_writer.write(AppExit::Success);
    }
}

fn set_banner(t: &mut TimelineResources, msg: &str) {
    if let Some(ent) = t.actors.banner_text
        && let Ok(mut txt) = t.text_q.get_mut(ent)
    {
        txt.0 = String::from(msg);
    }
}

fn drive_single_png(f: u32, filename: &str, t: &mut TimelineResources) {
    if f == 12 {
        t.ctrl.pending_png = Some(PendingPng {
            path: t.cfg.out_dir.join(filename),
        });
    } else if f >= 18 && t.ctrl.saved_pngs >= 1 {
        t.exit_writer.write(AppExit::Success);
    }
}

fn drive_gallery(_f: u32, t: &mut TimelineResources) {
    let rb = t.ctrl.total_readbacks;
    match t.cfg.gallery_stage {
        0 if rb >= 8 => {
            if !t.cfg.a11y_dumped {
                if let Err(err) =
                    dump_a11y_tree(&t.cfg.out_dir.join("a11y_tree_dump.txt"), &t.a11y_q)
                {
                    t.ctrl.last_error = Some(err);
                    return;
                }
                t.cfg.a11y_dumped = true;
            }
            t.ctrl.pending_png = Some(PendingPng {
                path: t.cfg.out_dir.join("01_widgets_frosted_dark.png"),
            });
            t.cfg.gallery_stage = 1;
        }
        1 if t.ctrl.saved_pngs >= 1 => {
            t.theme_select
                .write(SelectThemeId(String::from("editorial_light")));
            set_banner(
                t,
                "Active Preset: Editorial Light  |  Live Hot-Swap  |  Zero Relayout Flash",
            );
            t.cfg.stage_readbacks = rb;
            t.cfg.gallery_stage = 2;
        }
        2 if rb >= t.cfg.stage_readbacks + 18 => {
            t.ctrl.pending_png = Some(PendingPng {
                path: t.cfg.out_dir.join("02_widgets_editorial_light.png"),
            });
            t.cfg.gallery_stage = 3;
        }
        3 if t.ctrl.saved_pngs >= 2 => {
            t.theme_select
                .write(SelectThemeId(String::from("warm_sunset")));
            set_banner(
                t,
                "Active Preset: Warm Sunset  |  OKLCH Palette  |  Liquid Glass & Shadows",
            );
            t.cfg.stage_readbacks = rb;
            t.cfg.gallery_stage = 4;
        }
        4 if rb >= t.cfg.stage_readbacks + 18 => {
            t.ctrl.pending_png = Some(PendingPng {
                path: t.cfg.out_dir.join("03_widgets_warm_sunset.png"),
            });
            t.cfg.gallery_stage = 5;
        }
        5 if t.ctrl.saved_pngs >= 3 => {
            t.theme_select
                .write(SelectThemeId(String::from("high_contrast_dark")));
            t.text_dir.0 = TextDirection::Rtl;
            t.a11y_prefs.0.reduced_transparency = true;
            set_banner(
                t,
                "Active Preset: High Contrast Dark (WCAG AAA)  |  RTL Mirrored  |  Opaque Glass Fallback",
            );
            t.cfg.stage_readbacks = rb;
            t.cfg.gallery_stage = 6;
        }
        6 if rb >= t.cfg.stage_readbacks + 18 => {
            t.ctrl.pending_png = Some(PendingPng {
                path: t.cfg.out_dir.join("04_widgets_high_contrast_rtl.png"),
            });
            t.cfg.gallery_stage = 7;
        }
        7 if t.ctrl.saved_pngs >= 4 => {
            t.exit_writer.write(AppExit::Success);
        }
        _ => {}
    }
}

fn press_key(writer: &mut MessageWriter<KeyboardInput>, code: KeyCode, logical: Key) {
    writer.write(KeyboardInput {
        key_code: code,
        logical_key: logical,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
}

fn start_mp4_capture(t: &mut TimelineResources, mp4_name: &str, kf_name: &str) -> bool {
    let (lw, lh) = t.cfg.mode.dimensions();
    let scale = t.cfg.mode.default_scale_factor().max(1.0);
    let w = ((lw as f32) * scale).round() as u32;
    let h = ((lh as f32) * scale).round() as u32;
    let fps = t.cfg.mode.fps();
    let total = t.cfg.mode.video_total_frames();
    let mp4_path = t.cfg.out_dir.join(mp4_name);
    let kf_dir = t.cfg.out_dir.join(kf_name);
    t.ctrl.keyframe_dir = Some(kf_dir);
    t.ctrl.keyframe_indices = if total >= PERF_VIDEO_FRAMES {
        vec![25, 115, 225, 320]
    } else {
        vec![15, 55, 95, 135]
    };
    let store_res = Mp4Pipe::spawn(&mp4_path, w, h, fps).and_then(|pipe| {
        t.ctrl
            .mp4
            .lock()
            .map(|mut guard| {
                *guard = Some(pipe);
            })
            .map_err(|err| format!("mp4 mutex poisoned: {err}"))
    });
    if let Err(err) = store_res {
        t.ctrl.last_error = Some(err);
        return false;
    }
    true
}

fn finish_video_if_complete(t: &mut TimelineResources) {
    if t.ctrl.video_frames_written < t.cfg.mode.video_total_frames() {
        return;
    }
    let finish_res = t
        .ctrl
        .mp4
        .lock()
        .map_err(|err| format!("mp4 mutex poisoned: {err}"))
        .and_then(|mut guard| match guard.take() {
            Some(mut pipe) => pipe.finish().map(|_frames| ()),
            None => Ok(()),
        });
    match finish_res {
        Ok(()) => {
            t.exit_writer.write(AppExit::Success);
        }
        Err(err) => {
            t.ctrl.last_error = Some(err);
        }
    }
}

fn drive_video_keyboard(f: u32, t: &mut TimelineResources, commands: &mut Commands) {
    if f == 5 && !start_mp4_capture(t, "video_01_keyboard_a11y_themes.mp4", "video_01_keyframes") {
        return;
    }

    match f {
        6 => {
            t.focus_mgr.ring_style = vut::FocusRingStyle::Outline;
            if let Some(tr) = t.actors.trigger_btn {
                set_focus(&mut t.focus_mgr, commands, tr);
            }
        }
        10 => {
            set_banner(t, "Step 1: Tab Focus Traversal + Glow Focus Ring");
            press_key(&mut t.kb_writer, KeyCode::Tab, Key::Tab);
        }
        28 => {
            set_banner(t, "Step 2: IME Preedit Composition -> Commit");
            if let Some(ti) = t.actors.text_input_entity {
                set_focus(&mut t.focus_mgr, commands, ti);
            }
            t.ime_writer.write(Ime::Preedit {
                window: Entity::PLACEHOLDER,
                value: String::from("vut_glass"),
                cursor: Some((0, 9)),
            });
        }
        40 => {
            t.ime_writer.write(Ime::Commit {
                window: Entity::PLACEHOLDER,
                value: String::from("VUT v2 Accessible UI"),
            });
        }
        54 => {
            set_banner(
                t,
                "Step 3: AccessKit ActionRequest -> Slider & Spring Counter",
            );
            if let Some(sl) = t.actors.slider_entity {
                t.action_writer
                    .write(ActionRequest(accesskit::ActionRequest {
                        action: Action::SetValue,
                        target_tree: accesskit::TreeId::ROOT,
                        target_node: accesskit::NodeId(sl.to_bits()),
                        data: Some(ActionData::NumericValue(84.5)),
                    }));
            }
            if let Some(cnt) = t.actors.counter_entity
                && let Ok(mut anim) = t.anim_num_q.get_mut(cnt)
            {
                anim.set_target(84.5);
            }
            t.announcer.0.polite("Audio Gain updated to 84.5 percent");
        }
        75 => {
            set_banner(t, "Step 4: Modal Focus Trap (Scrim + Presence Spring)");
            if let Some(tr) = t.actors.trigger_btn {
                set_focus(&mut t.focus_mgr, commands, tr);
            }
            if let Some(scrim) = t.actors.modal_scrim {
                if let Ok(mut pr) = t.presence_q.get_mut(scrim) {
                    pr.visible = true;
                } else {
                    commands.entity(scrim).insert(Presence::fade(true));
                }
            }
            if let Some(m) = t.actors.modal_card
                && let Ok(mut pr) = t.presence_q.get_mut(m)
            {
                pr.visible = true;
            }
            push_focus_trap(
                42,
                true,
                &mut t.focus_stack,
                &mut t.active_scope,
                &t.focus_mgr,
            );
            if let Some(close) = t.actors.modal_close_btn {
                set_focus(&mut t.focus_mgr, commands, close);
            }
        }
        102 => {
            set_banner(t, "Step 5: Escape Closes Modal & Returns Focus to Opener");
            press_key(&mut t.kb_writer, KeyCode::Escape, Key::Escape);
            if let Some(scrim) = t.actors.modal_scrim
                && let Ok(mut pr) = t.presence_q.get_mut(scrim)
            {
                pr.visible = false;
            }
            if let Some(m) = t.actors.modal_card
                && let Ok(mut pr) = t.presence_q.get_mut(m)
            {
                pr.visible = false;
            }
            if pop_focus_trap(
                &mut t.focus_stack,
                &mut t.active_scope,
                &mut t.focus_mgr,
                commands,
            )
            .is_none()
            {
                tracing::debug!("Modal focus trap closed without a stored opener entity");
            }
        }
        155 => {
            set_banner(t, "Step 6: Smooth Theme Blend -> Editorial Light");
            if let Some(seg) = t.actors.seg_entity
                && let Ok(mut st) = t.seg_q.get_mut(seg)
            {
                st.active = 1;
            }
        }
        156..=188 => {
            let u = ((f - 155) as f32 / 33.0).clamp(0.0, 1.0);
            let s = u * u * (3.0 - 2.0 * u);
            t.blender.0 =
                ThemeBlender::two_way(presets::frosted_dark(), presets::editorial_light(), s);
        }
        200 => {
            set_banner(t, "Step 7: Smooth Theme Blend -> Warm Sunset");
            if let Some(seg) = t.actors.seg_entity
                && let Ok(mut st) = t.seg_q.get_mut(seg)
            {
                st.active = 3;
            }
        }
        201..=234 => {
            let u = ((f - 200) as f32 / 34.0).clamp(0.0, 1.0);
            let s = u * u * (3.0 - 2.0 * u);
            t.blender.0 =
                ThemeBlender::two_way(presets::editorial_light(), presets::warm_sunset(), s);
        }
        _ => {}
    }

    finish_video_if_complete(t);
}

fn move_dot(node_q: &mut Query<&mut Node>, ent: Option<Entity>, pos: Option<Vec2>) {
    if let Some(e) = ent
        && let Ok(mut n) = node_q.get_mut(e)
    {
        if let Some(p) = pos {
            n.left = Val::Px(p.x - 23.0);
            n.top = Val::Px(p.y - 23.0);
        } else {
            n.left = Val::Px(-100.0);
            n.top = Val::Px(-100.0);
        }
    }
}

fn drive_video_touch_3d(f: u32, t: &mut TimelineResources) {
    // Configure smooth glass-only diurnal blend on frame 0 (before MP4 recording starts at f == 5)
    // so there is zero dark-to-white polarity flash at video start.
    if f == 0 {
        t.blender.0 = ThemeBlender::diurnal(
            presets::frosted_dark(),
            presets::warm_sunset(),
            presets::midnight_glass(),
        );
        t.blender.0.enabled = true;
        t.blender.0.set_diurnal_clock(14.0, 0.0);
    }

    if f == 5 && !start_mp4_capture(t, "video_02_touch_3d_overlay.mp4", "video_02_keyframes") {
        return;
    }

    if f >= 6 {
        let progress = ((f - 6) as f32 / (VIDEO_TOTAL_FRAMES as f32)).clamp(0.0, 1.0);
        let clock_h = 14.0 + progress * 8.0;
        t.blender.0.set_diurnal_clock(clock_h, 0.0);

        // Smoothly sweep the radial directional arrow across slices (Camera -> Lighting -> Glass -> Atlas -> Mixer)
        if let Some(rad_ent) = t.actors.radial_entity
            && let Ok(mut rad) = t.radial_q.get_mut(rad_ent)
        {
            let target_slot = match f {
                0..=29 => 0,
                30..=54 => 1,
                55..=79 => 2,
                80..=104 => 3,
                _ => 4,
            };
            if rad.as_ref().highlighted_index != Some(target_slot) {
                rad.highlighted_index = Some(target_slot);
            }
        }
    }

    match f {
        12 => {
            set_banner(
                t,
                "Touch 1: Single-Finger Tap -> Switches InputModality::Touch (48 dp)",
            );
            // Tap directly on the centered bottom-dock Recenter pill (48 dp touch target).
            let p = Vec2::new(536.0, 672.0);
            move_dot(&mut t.node_q, t.actors.touch_dot_a, Some(p));
            t.touch_writer.write(TouchInput {
                phase: TouchPhase::Started,
                position: p,
                window: Entity::PLACEHOLDER,
                force: None,
                id: 1,
            });
        }
        22 => {
            let p = Vec2::new(537.0, 673.0);
            t.touch_writer.write(TouchInput {
                phase: TouchPhase::Ended,
                position: p,
                window: Entity::PLACEHOLDER,
                force: None,
                id: 1,
            });
            move_dot(&mut t.node_q, t.actors.touch_dot_a, None);
        }
        35..=70 => {
            set_banner(
                t,
                "Touch 2: Two-Finger Pinch Zooms 3D Camera (HUD Stays Anchored)",
            );
            let k = (f - 35) as f32 / 35.0;
            let p1 = Vec2::new(980.0 - k * 65.0, 290.0 - k * 25.0);
            let p2 = Vec2::new(1080.0 + k * 65.0, 340.0 + k * 25.0);
            move_dot(&mut t.node_q, t.actors.touch_dot_a, Some(p1));
            move_dot(&mut t.node_q, t.actors.touch_dot_b, Some(p2));
            let phase = if f == 35 {
                TouchPhase::Started
            } else if f == 70 {
                TouchPhase::Ended
            } else {
                TouchPhase::Moved
            };
            t.touch_writer.write(TouchInput {
                phase,
                position: p1,
                window: Entity::PLACEHOLDER,
                force: None,
                id: 10,
            });
            t.touch_writer.write(TouchInput {
                phase,
                position: p2,
                window: Entity::PLACEHOLDER,
                force: None,
                id: 11,
            });
            // Pinch zooms ONLY the 3D viewport camera — floating HUD overlays stay anchored at 1.0x.
            let zoom_wave = (k * core::f32::consts::PI).sin();
            if let Some(cam) = t.actors.camera_3d
                && let Ok(mut tf) = t.cam_tf_q.get_mut(cam)
            {
                tf.translation.z = 8.8 - 2.3 * zoom_wave;
            }
            if f == 70 {
                move_dot(&mut t.node_q, t.actors.touch_dot_a, None);
                move_dot(&mut t.node_q, t.actors.touch_dot_b, None);
            }
        }
        85..=112 => {
            set_banner(
                t,
                "Touch 3: Native SwipeDismissible Dismisses Frosted BottomSheet",
            );
            // Native VutTouchPlugin::handle_swipe_dismiss_gestures reads these real TouchInput events!
            let k = (f - 85) as f32 / 27.0;
            let p = Vec2::new(640.0, 610.0 + k * 90.0);
            move_dot(&mut t.node_q, t.actors.touch_dot_a, Some(p));
            let phase = if f == 85 {
                TouchPhase::Started
            } else if f == 112 {
                TouchPhase::Ended
            } else {
                TouchPhase::Moved
            };
            t.touch_writer.write(TouchInput {
                phase,
                position: p,
                window: Entity::PLACEHOLDER,
                force: None,
                id: 20,
            });
            if f == 112 {
                move_dot(&mut t.node_q, t.actors.touch_dot_a, None);
            }
        }
        120 => {
            set_banner(t, "Diurnal Blend -> Midnight Glass over Live 3D World");
        }
        _ => {}
    }

    finish_video_if_complete(t);
}
