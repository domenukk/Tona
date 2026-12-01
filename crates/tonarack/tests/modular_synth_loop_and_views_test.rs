//! Multi-cycle loop animation, view coverage, and zero-jitter HUD test suite.
//!
//! Exercises expanded modules, interactive minimap, modals/overlays, multi-viewport
//! `UiScale` invariance, and contiguous 48 kHz loop audio for `TonaRack` modular synth.
#![cfg(not(target_os = "macos"))]

mod modular_synth_loop;

use std::path::{Path, PathBuf};

use bevy::{
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured},
    window::{PresentMode, PrimaryWindow, WindowMode, WindowResolution},
};
use modular_synth_loop::{
    LoopSuiteState, LoopTelemetryQueries, sample_frame_telemetry, schedule_frame_actions,
    verify_final_loop_invariants,
};

const INIT_WINDOW_W: u32 = 1600;
const INIT_WINDOW_H: u32 = 900;
const WARMUP_FRAMES: u32 = 28;
const TOTAL_LOOP_FRAMES: u32 = 180;
const SAMPLES_PER_VIDEO_FRAME: usize = 3200; // 48_000 Hz stereo / 30 FPS = 1600 frames * 2 ch

fn loop_temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("tona_loop_suite_{}", std::process::id()))
}

fn loop_artifact_dir() -> PathBuf {
    std::env::var_os("TONA_LOOP_ARTIFACT_DIR")
        .map_or_else(|| loop_temp_root().join("artifacts"), PathBuf::from)
}

fn loop_frames_dir() -> PathBuf {
    loop_temp_root().join("frames")
}

fn loop_wav_path() -> PathBuf {
    std::env::var_os("TONARACK_RECORD_AUDIO_PATH").map_or_else(
        || loop_artifact_dir().join("modular_synth_seamless_loop.wav"),
        PathBuf::from,
    )
}

fn write_ppm(img: &image::DynamicImage, path: &Path) {
    use std::io::Write;
    let rgb = img.to_rgb8();
    let mut f = std::fs::File::create(path).expect("create frame ppm");
    write!(f, "P6\n{} {}\n255\n", rgb.width(), rgb.height()).expect("write ppm header");
    f.write_all(rgb.as_raw()).expect("write ppm body");
}

fn encode_loop_mp4(frames_dir: &Path, wav_path: &Path, out_mp4: &Path) {
    let pattern = frames_dir.join("frame_%04d.ppm");
    let has_audio = wav_path.metadata().is_ok_and(|m| m.len() > 1024);
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-loglevel", "warning", "-y", "-framerate", "30", "-i"]);
    cmd.arg(&pattern);
    if has_audio {
        cmd.arg("-i").arg(wav_path);
    }
    cmd.args([
        "-vf",
        "scale=1600:900:force_original_aspect_ratio=decrease,pad=1600:900:(ow-iw)/2:(oh-ih)/2",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-crf",
        "18",
    ]);
    if has_audio {
        cmd.args(["-c:a", "aac", "-b:a", "192k", "-shortest"]);
    }
    cmd.arg(out_mp4);
    let status = cmd.status().expect("spawn ffmpeg for loop video");
    assert!(
        status.success(),
        "ffmpeg failed encoding {}",
        out_mp4.display()
    );
}

const fn keyframe_name_for(vf: u32) -> Option<&'static str> {
    match vf {
        6 => Some("loop_01_overview_cycle1_start.png"),
        36 => Some("loop_02_overview_cycle1_mid.png"),
        66 => Some("loop_03_expanded_universal_sequencer.png"),
        78 => Some("loop_04_sequencer_sy1_track_and_32_steps.png"),
        88 => Some("loop_05_sequencer_velocity_automation.png"),
        102 => Some("loop_06_expanded_poly_synth_morph_orbit.png"),
        116 => Some("loop_07_transport_paused_clean.png"),
        128 => Some("loop_08_keyboard_grid_mode_octave_up.png"),
        136 => Some("loop_09_top_panel_file_and_edit_menus.png"),
        142 => Some("loop_10_documentation_modal_uiscale.png"),
        148 => Some("loop_11_diagnostics_overlay_and_minimap_pan.png"),
        162 => Some("loop_12_compact_1280x720_highzoom_library.png"),
        176 => Some("loop_13_fullhd_1920x1080_seamless_loop_end.png"),
        _ => None,
    }
}

#[test]
fn test_modular_synth_multi_loop_video_views_and_zero_jitter() {
    if std::env::var_os("DISPLAY").is_none() {
        println!("Skipping windowed loop suite because DISPLAY is unset");
        return;
    }
    let art_dir = loop_artifact_dir();
    let frames_dir = loop_frames_dir();
    let wav_path = loop_wav_path();
    std::fs::create_dir_all(&art_dir).expect("create loop artifact dir");
    std::fs::create_dir_all(&frames_dir).expect("create loop frames dir");

    // SAFETY: Configured prior to Bevy App initialization on this test process.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::remove_var("TONARACK_HEADLESS");
        std::env::set_var("TONARACK_INITIAL_PRESET", "Eurorack Vibes");
        std::env::set_var("TONARACK_NO_CPAL", "1");
        std::env::set_var("TONARACK_RECORD_AUDIO_PATH", &wav_path);
    }
    tonarack::audio::backend::enable_frame_synced_audio_recording();

    let mut app = App::new();
    let mut registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    for module in registry.modules.values() {
        module.register_metadata();
        module.plugin(&mut app);
    }
    app.insert_resource(registry);

    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Tona Seamless Loop & Views Test".into(),
                    resolution: WindowResolution::new(INIT_WINDOW_W, INIT_WINDOW_H)
                        .with_scale_factor_override(1.0),
                    present_mode: PresentMode::AutoVsync,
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
    app.insert_resource(LoopSuiteState {
        lfo_min_pct: 100.0,
        lfo_max_pct: 0.0,
        ..default()
    });
    app.add_systems(
        Update,
        drive_loop_suite
            .after(tonarack::ui::interaction::handle_interactions)
            .after(tonarack::ui::editor::sync_graph_scale)
            .after(tonarack::core::handlers::handle_app_events),
    );
    app.add_observer(on_loop_screenshot_captured);

    app.run();
    drop(app);

    verify_continuous_loop_wav(&wav_path);

    let out_mp4 = art_dir.join("modular_synth_seamless_loop.mp4");
    encode_loop_mp4(&frames_dir, &wav_path, &out_mp4);
    assert!(
        out_mp4.is_file(),
        "Expected encoded loop MP4 at {}",
        out_mp4.display()
    );

    let temp_root = loop_temp_root();
    if std::env::var_os("TONA_LOOP_ARTIFACT_DIR").is_some() && temp_root.exists() {
        std::fs::remove_dir_all(&temp_root).expect("clean up temp loop frames");
    }
}

fn on_loop_screenshot_captured(
    trigger: On<ScreenshotCaptured>,
    mut suite: ResMut<LoopSuiteState>,
    mut exit: MessageWriter<AppExit>,
) {
    let img = trigger
        .event()
        .image
        .clone()
        .try_into_dynamic()
        .expect("convert screenshot to DynamicImage");
    let vf = suite.vf;
    let frame_path = loop_frames_dir().join(format!("frame_{vf:04}.ppm"));
    write_ppm(&img, &frame_path);

    if let Some(name) = keyframe_name_for(vf) {
        let png_path = loop_artifact_dir().join(name);
        img.save(&png_path).expect("save loop keyframe PNG");
        println!("LOOP_KEYFRAME saved: {}", png_path.display());
    }

    suite.vf += 1;
    suite.awaiting_capture = false;
    suite.step_prepared = false;

    if suite.vf >= TOTAL_LOOP_FRAMES {
        verify_final_loop_invariants(&suite);
        exit.write(AppExit::Success);
    }
}

fn drive_loop_suite(
    mut commands: Commands,
    mut suite: ResMut<LoopSuiteState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    telem: LoopTelemetryQueries,
) {
    if suite.awaiting_capture {
        return;
    }
    if suite.warmup < WARMUP_FRAMES {
        suite.warmup += 1;
        return;
    }
    let vf = suite.vf;
    if vf >= TOTAL_LOOP_FRAMES {
        return;
    }
    if !suite.step_prepared {
        schedule_frame_actions(&mut commands, &mut suite, vf);
        tonarack::audio::backend::allow_audio_recording_samples(SAMPLES_PER_VIDEO_FRAME / 2);
        tonarack::audio::backend::wait_for_recorded_samples_drain(
            std::time::Duration::from_millis(120),
        );
        suite.step_prepared = true;
        return;
    }

    tonarack::audio::backend::allow_audio_recording_samples(SAMPLES_PER_VIDEO_FRAME / 2);
    tonarack::audio::backend::wait_for_recorded_samples_drain(std::time::Duration::from_millis(
        120,
    ));
    if let Some(window) = windows.iter().next() {
        sample_frame_telemetry(&mut suite, vf, window, &telem);
    }
    commands.spawn(Screenshot::primary_window());
    suite.awaiting_capture = true;
}

fn verify_continuous_loop_wav(wav_path: &Path) {
    let decoded =
        tonarack::audio::decoder::decode_audio_file(wav_path).expect("decode recorded loop WAV");
    let frames_per_half_sec = (decoded.sample_rate as usize / 2) * decoded.channels as usize;
    assert!(
        decoded.samples.len() >= frames_per_half_sec * 10,
        "Recorded loop WAV too short: {} samples",
        decoded.samples.len()
    );
    for (win_idx, chunk) in decoded
        .samples
        .chunks_exact(frames_per_half_sec)
        .enumerate()
    {
        let mean_sq = chunk
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum::<f64>()
            / chunk.len() as f64;
        let rms = mean_sq.sqrt();
        assert!(
            rms >= 0.015,
            "Unexpected loop dropout in 0.5s window #{win_idx} ({:.1}..{:.1}s): rms={rms:.5} < 0.015",
            win_idx as f64 * 0.5,
            (win_idx + 1) as f64 * 0.5,
        );
    }
}
