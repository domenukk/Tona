//! Integration tests for `tona_video` GPU compute shader pipeline and container exporters.

use audio_engine::modules::video_out::VisualFrameUniforms;
use bytemuck::Zeroable;
use serial_test::serial;
use tona_video::{
    GifVideoWriter, GpuVideoRenderer, Mp4VideoWriter, PngSequenceWriter, VideoPreset,
    VideoRenderConfig, Y4mVideoWriter,
};

fn build_synthetic_uniforms(frame_idx: u32, energy: f32) -> VisualFrameUniforms {
    let mut u = VisualFrameUniforms::zeroed();
    u.frame_index = frame_idx;
    u.time_seconds = (frame_idx as f32) / 60.0;
    u.beat_position = (frame_idx as f32) * 0.08;
    u.bpm = 128.0;
    u.resolution = [320, 180];
    u.fps = 60.0;
    u.palette_id = 0;
    u.master_rms = [energy * 0.7, energy * 0.7];
    u.master_peak = [energy, energy];
    u.stereo_correlation = 0.95;
    u.spectral_centroid_hz = 1000.0 + energy * 2500.0;
    u.spectral_flux = energy * 0.6;
    u.transient_gate = energy * 0.9;
    u.shader_params[0] = 0.45 + energy * 0.85; // bloom

    u.stems[0].rms = energy * 0.8;
    u.stems[0].peak = energy;
    u.stems[0].envelope = energy * 0.85;
    u.stems[0].spectral_flux = energy * 0.7;
    u.stems[0].spectral_centroid_norm = 0.35;
    u.stems[0].sub_energy = energy;
    u.stems[0].mid_energy = energy * 0.5;
    u.stems[0].high_energy = energy * 0.35;

    // 1 kHz peak around bin 32 plus sub-bass shelf
    for (bin, slot) in u.spectrum_bins.iter_mut().enumerate() {
        let dist = ((bin as f32) - 32.0).abs();
        let peak_1khz = (-dist * 0.18).exp() * energy;
        let sub_shelf = if bin < 12 { energy * 0.85 } else { 0.0 };
        *slot = (peak_1khz + sub_shelf).clamp(0.0, 1.0);
    }

    for (i, pair) in u.scope_xy.iter_mut().enumerate() {
        let phase = (i as f32) / (256.0_f32) * core::f32::consts::TAU * 2.0;
        *pair = [phase.sin() * energy, phase.cos() * energy];
    }

    u
}

fn mean_u8(bytes: &[u8]) -> f64 {
    if bytes.is_empty() {
        return 0.0;
    }
    let sum: u64 = bytes.iter().map(|&b| u64::from(b)).sum();
    (sum as f64) / (bytes.len() as f64)
}

#[test]
#[serial]
fn test_gpu_video_renderer_lavapipe_shader_pipeline_deterministic() {
    let config = VideoRenderConfig {
        width: 320,
        height: 180,
        fps: 60.0,
        preset: VideoPreset::CyberpunkSpectrum,
    };

    let mut renderer_a = GpuVideoRenderer::new(config)
        .expect("GpuVideoRenderer A must initialize on Vulkan/Lavapipe");
    let mut renderer_b = GpuVideoRenderer::new(config)
        .expect("GpuVideoRenderer B must initialize on Vulkan/Lavapipe");

    let mut silent_mean_luma = 0.0;
    let mut peak_mean_luma = 0.0;
    let mut silent_mean_rgb = 0.0;
    let mut peak_mean_rgb = 0.0;

    for frame_idx in 0..30u32 {
        let energy = if frame_idx == 0 {
            0.0
        } else {
            (frame_idx as f32) / 29.0
        };
        let uniforms = build_synthetic_uniforms(frame_idx, energy);

        let frame_a = renderer_a
            .render_frame(&uniforms)
            .expect("renderer_a render_frame must succeed");
        let frame_b = renderer_b
            .render_frame(&uniforms)
            .expect("renderer_b render_frame must succeed");

        assert_eq!(frame_a.frame_index, u64::from(frame_idx));
        assert_eq!(frame_a.width, 320);
        assert_eq!(frame_a.height, 180);
        assert_eq!(frame_a.rgba8.len(), 320 * 180 * 4);
        assert_eq!(frame_a.yuv420_y.len(), 320 * 180);
        assert_eq!(frame_a.yuv420_u.len(), 160 * 90);
        assert_eq!(frame_a.yuv420_v.len(), 160 * 90);

        // Bit-exact determinism between two independent GPU renderer instances
        assert_eq!(
            frame_a.rgba8, frame_b.rgba8,
            "RGBA8 frame {frame_idx} must be bit-exact across two GpuVideoRenderer runs"
        );
        assert_eq!(
            frame_a.yuv420_y, frame_b.yuv420_y,
            "YUV420p Y plane {frame_idx} must be bit-exact across two GpuVideoRenderer runs"
        );
        assert_eq!(
            frame_a.yuv420_u, frame_b.yuv420_u,
            "YUV420p U plane {frame_idx} must be bit-exact across two GpuVideoRenderer runs"
        );
        assert_eq!(
            frame_a.yuv420_v, frame_b.yuv420_v,
            "YUV420p V plane {frame_idx} must be bit-exact across two GpuVideoRenderer runs"
        );

        // Verify non-zero, non-uniform pixel content
        let min_y = *frame_a.yuv420_y.iter().min().unwrap_or(&0);
        let max_y = *frame_a.yuv420_y.iter().max().unwrap_or(&0);
        assert!(
            max_y > min_y + 10,
            "frame {frame_idx} Y plane must not be uniform (min={min_y}, max={max_y})"
        );

        let luma = mean_u8(&frame_a.yuv420_y);
        let rgb = mean_u8(&frame_a.rgba8);
        if frame_idx == 0 {
            silent_mean_luma = luma;
            silent_mean_rgb = rgb;
        } else if frame_idx == 29 {
            peak_mean_luma = luma;
            peak_mean_rgb = rgb;
        }
    }

    assert!(
        peak_mean_luma > silent_mean_luma + 8.0,
        "high-amplitude frame 29 must have measurably higher mean Y luma ({peak_mean_luma:.2}) than silent frame 0 ({silent_mean_luma:.2})"
    );
    assert!(
        peak_mean_rgb > silent_mean_rgb + 5.0,
        "high-amplitude frame 29 must have measurably higher mean RGBA bloom intensity ({peak_mean_rgb:.2}) than silent frame 0 ({silent_mean_rgb:.2})"
    );
}

#[test]
#[serial]
fn test_video_exporters_y4m_gif_png_mp4_roundtrip() {
    let config = VideoRenderConfig {
        width: 160,
        height: 90,
        fps: 30.0,
        preset: VideoPreset::CyberpunkSpectrum,
    };
    let mut renderer = GpuVideoRenderer::new(config).expect("GpuVideoRenderer must initialize");

    let mut y4m_bytes = Vec::new();
    let mut gif_bytes = Vec::new();
    let mut mp4_cursor = std::io::Cursor::new(Vec::new());
    let temp_dir = std::env::temp_dir().join(format!("tona_video_test_{}", std::process::id()));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("remove stale temp_dir");
    }

    {
        let mut y4m_writer = Y4mVideoWriter::new(&mut y4m_bytes, config).expect("y4m init");
        let mut gif_writer = GifVideoWriter::new(&mut gif_bytes, config).expect("gif init");
        let mut png_writer = PngSequenceWriter::new(&temp_dir).expect("png init");
        let mut mp4_writer = Mp4VideoWriter::new(&mut mp4_cursor, config).expect("mp4 init");

        for idx in 0..4u32 {
            let frame = renderer
                .render_frame(&build_synthetic_uniforms(idx, (idx as f32) / 3.0))
                .expect("render frame");
            y4m_writer.write_frame(&frame).expect("write y4m");
            gif_writer.write_frame(&frame).expect("write gif");
            let png_path = png_writer.write_frame(&frame).expect("write png");
            assert!(
                png_path.exists(),
                "PNG frame must exist at {}",
                png_path.display()
            );
            mp4_writer.write_frame(&frame).expect("write mp4");
        }

        assert_eq!(y4m_writer.frames_written(), 4);
        assert_eq!(gif_writer.frames_written(), 4);
        assert_eq!(png_writer.frames_written(), 4);
        assert_eq!(mp4_writer.finish().expect("finish mp4"), 4);
    }

    // Verify Y4M header and decode all 4 frames via y4m::Decoder
    let header_preview = String::from_utf8_lossy(&y4m_bytes[..y4m_bytes.len().min(64)]);
    assert!(
        y4m_bytes.starts_with(b"YUV4MPEG2 W160 H90 F30:1"),
        "unexpected y4m header (len={}): {header_preview:?}",
        y4m_bytes.len()
    );
    let mut y4m_decoder = y4m::decode(y4m_bytes.as_slice()).expect("decode y4m");
    assert_eq!(y4m_decoder.get_width(), 160);
    assert_eq!(y4m_decoder.get_height(), 90);
    let mut decoded_y4m_frames = 0;
    while let Ok(frame) = y4m_decoder.read_frame() {
        assert_eq!(frame.get_y_plane().len(), 160 * 90);
        decoded_y4m_frames += 1;
    }
    assert_eq!(decoded_y4m_frames, 4);

    // Verify GIF magic header and decode all 4 frames via gif::DecodeOptions
    assert!(gif_bytes.starts_with(b"GIF89a"));
    let mut gif_opts = gif::DecodeOptions::new();
    gif_opts.set_color_output(gif::ColorOutput::RGBA);
    let mut gif_decoder = gif_opts
        .read_info(gif_bytes.as_slice())
        .expect("decode gif");
    assert_eq!(gif_decoder.width(), 160);
    assert_eq!(gif_decoder.height(), 90);
    let mut decoded_gif_frames = 0;
    while let Some(_frame) = gif_decoder.read_next_frame().expect("next gif frame") {
        decoded_gif_frames += 1;
    }
    assert_eq!(decoded_gif_frames, 4);

    // Verify MP4 container has valid ISO BMFF ftyp/moov structure via mp4::Mp4Reader
    let mp4_bytes = mp4_cursor.into_inner();
    let mp4_len = mp4_bytes.len() as u64;
    assert!(mp4_len > 256);
    let mp4_reader =
        mp4::Mp4Reader::read_header(std::io::Cursor::new(mp4_bytes), mp4_len).expect("read mp4");
    assert_eq!(mp4_reader.tracks().len(), 1);
    assert_eq!(mp4_reader.sample_count(1).expect("sample count"), 4);

    std::fs::remove_dir_all(&temp_dir).expect("clean temp_dir");
}

#[test]
#[serial]
fn test_all_sixteen_video_presets_render_distinct_vivid_scenes() {
    assert_eq!(VideoPreset::ALL.len(), 18);
    let mut rendered_rgba_per_preset: Vec<(VideoPreset, Vec<u8>)> = Vec::with_capacity(18);

    for (expected_id, preset) in VideoPreset::ALL.into_iter().enumerate() {
        assert_eq!(preset.preset_id(), expected_id as u32);
        assert_eq!(VideoPreset::from_id(preset.preset_id()), preset);
        assert_eq!(
            VideoPreset::from_name(preset.as_str()).expect("from_name must parse canonical as_str"),
            preset
        );
        assert_ne!(preset.title(), "");
        assert_ne!(preset.description(), "");

        let config = VideoRenderConfig {
            width: 240,
            height: 136,
            fps: 60.0,
            preset,
        };
        let mut renderer = GpuVideoRenderer::new(config)
            .unwrap_or_else(|e| panic!("GpuVideoRenderer init failed for {preset:?}: {e}"));

        // Warm up 3 frames so waterfall history and time/beat uniforms advance
        let mut last_frame = None;
        for f_idx in 10..13u32 {
            let mut u = build_synthetic_uniforms(f_idx, 0.85);
            u.palette_id = preset.preset_id();
            u.shader_params[1] = if preset == VideoPreset::MinimalSpline {
                1.0
            } else {
                8.0
            }; // kaleidoscope folds
            u.shader_params[2] = 1.3; // reactivity
            u.shader_params[3] = 0.3; // camera_shake
            u.shader_params[4] = 1.0; // zoom
            u.shader_params[5] = if preset == VideoPreset::MinimalSpline {
                0.0
            } else {
                0.25
            }; // rotation
            for (s_idx, stem) in u.stems.iter_mut().enumerate().take(6).skip(1) {
                stem.envelope = 0.45 + 0.08 * (s_idx as f32);
            }
            last_frame = Some(
                renderer
                    .render_frame(&u)
                    .unwrap_or_else(|e| panic!("render_frame failed for {preset:?}: {e}")),
            );
        }

        let frame = last_frame.expect("rendered 3 frames");
        let min_y = *frame.yuv420_y.iter().min().unwrap_or(&0);
        let max_y = *frame.yuv420_y.iter().max().unwrap_or(&0);
        let mean_rgb = mean_u8(&frame.rgba8);
        assert!(
            max_y > min_y + 25,
            "Preset {preset:?} must produce high-contrast luma (min_y={min_y}, max_y={max_y})"
        );
        let min_mean_rgb = if preset == VideoPreset::MinimalSpline {
            1.5
        } else {
            12.0
        };
        assert!(
            mean_rgb > min_mean_rgb,
            "Preset {preset:?} must produce vivid non-black RGBA output (mean_rgb={mean_rgb:.2})"
        );

        rendered_rgba_per_preset.push((preset, frame.rgba8));
    }

    // Verify all 17 presets produce pairwise distinct visual outputs
    for i in 0..rendered_rgba_per_preset.len() {
        for j in (i + 1)..rendered_rgba_per_preset.len() {
            let (p_a, ref rgba_a) = rendered_rgba_per_preset[i];
            let (p_b, ref rgba_b) = rendered_rgba_per_preset[j];
            assert_ne!(
                rgba_a, rgba_b,
                "Presets {p_a:?} and {p_b:?} must produce distinct visual renders"
            );
        }
    }
}

#[test]
#[serial]
fn test_modular_spectrum_scope_theme_mirror_overrides_produce_distinct_renders() {
    use tona_video::{VisualColorTheme, VisualMirrorMode, VisualScopeMode, VisualSpectrumMode};

    assert_eq!(
        VisualSpectrumMode::from_name("#bottom_flame").expect("parse bottom_flame"),
        VisualSpectrumMode::BottomFlame
    );
    assert_eq!(
        VisualScopeMode::from_name("#circular_halo").expect("parse circular_halo"),
        VisualScopeMode::CircularHalo
    );
    assert_eq!(
        VisualColorTheme::from_name("#solar_gold").expect("parse solar_gold"),
        VisualColorTheme::SolarGold
    );
    assert_eq!(
        VisualMirrorMode::from_name("#quad").expect("parse quad"),
        VisualMirrorMode::Quad
    );

    let config = VideoRenderConfig {
        width: 240,
        height: 136,
        fps: 60.0,
        preset: VideoPreset::SynthwaveCanyon,
    };
    let mut renderer = GpuVideoRenderer::new(config).expect("GpuVideoRenderer init");

    let mut u_base = build_synthetic_uniforms(18, 0.85);
    u_base.palette_id = VideoPreset::SynthwaveCanyon.preset_id();
    u_base.shader_params[2] = 1.25;
    let base_frame = renderer.render_frame(&u_base).expect("base frame");

    // Override spectrum_mode ->BottomFlame (6.0) and scope_mode -> CircularHalo (5.0)
    let mut u_polar = u_base;
    u_polar.shader_params[6] = VisualSpectrumMode::BottomFlame.id() as f32;
    u_polar.shader_params[7] = VisualScopeMode::CircularHalo.id() as f32;
    let polar_frame = renderer.render_frame(&u_polar).expect("polar frame");
    assert_ne!(
        base_frame.rgba8, polar_frame.rgba8,
        "Overriding spectrum_mode + scope_mode must alter rendered output"
    );

    // Override color_theme -> EmeraldCrt (2.0) + mirror_mode -> Quad (3.0) + hue_shift -> 0.35
    let mut u_themed = u_polar;
    u_themed.shader_params[8] = VisualColorTheme::EmeraldCrt.id() as f32;
    u_themed.shader_params[9] = 0.35;
    u_themed.shader_params[12] = VisualMirrorMode::Quad.id() as f32;
    u_themed.shader_params[14] = 1.35; // contrast
    let themed_frame = renderer.render_frame(&u_themed).expect("themed frame");
    assert_ne!(
        polar_frame.rgba8, themed_frame.rgba8,
        "Overriding color_theme + mirror_mode + hue_shift must alter rendered output"
    );
}

#[test]
#[serial]
fn test_realtime_60fps_render_performance_all_presets() {
    for (width, height) in [(640u32, 360u32), (1280u32, 720u32)] {
        let config = VideoRenderConfig {
            width,
            height,
            fps: 60.0,
            preset: VideoPreset::CyberpunkSpectrum,
        };
        let mut renderer = GpuVideoRenderer::new(config).expect("GpuVideoRenderer init");
        let is_software_cpu = renderer.is_software_rasterizer();
        let mut frame_buf = tona_video::RenderedVideoFrame::new(width, height);

        println!(
            "\n=== GPU Render Benchmark ({width}x{height}, adapter='{}', software_cpu={is_software_cpu}) ===",
            renderer.device().name()
        );
        for preset in VideoPreset::ALL {
            renderer.set_preset(preset);
            let mut u = build_synthetic_uniforms(20, 0.85);
            u.palette_id = preset.preset_id();
            u.shader_params[1] = 8.0;
            u.shader_params[2] = 1.3;
            u.shader_params[3] = 0.3;
            u.shader_params[4] = 1.0;
            u.shader_params[5] = 0.25;
            for (s_idx, stem) in u.stems.iter_mut().enumerate().take(6).skip(1) {
                stem.envelope = 0.45 + 0.08 * (s_idx as f32);
            }

            // Warm-up frame
            renderer
                .render_frame_rgba_into(&u, &mut frame_buf)
                .expect("warmup frame");

            let iters = 10u32;
            let start_rgba = std::time::Instant::now();
            for i in 0..iters {
                u.frame_index = 21 + i;
                u.time_seconds = (u.frame_index as f32) / 60.0;
                renderer
                    .render_frame_rgba_into(&u, &mut frame_buf)
                    .expect("bench rgba frame");
            }
            let rgba_ms = start_rgba.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
            let rgba_fps = 1000.0 / rgba_ms;

            let start_full = std::time::Instant::now();
            for i in 0..iters {
                u.frame_index = 41 + i;
                u.time_seconds = (u.frame_index as f32) / 60.0;
                renderer
                    .render_frame_into(&u, &mut frame_buf)
                    .expect("bench full frame");
            }
            let full_ms = start_full.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
            let full_fps = 1000.0 / full_ms;

            println!(
                "  Preset {:<2} ({:<24}): RGBA {:>5.2} ms ({:>5.1} FPS) | Full RGBA+YUV {:>5.2} ms ({:>5.1} FPS)",
                preset.preset_id(),
                preset.as_str(),
                rgba_ms,
                rgba_fps,
                full_ms,
                full_fps
            );

            // Enforce strict 60/120 FPS hardware GPU budget while using calibrated CPU Lavapipe
            // bounds on headless software Vulkan rasterizers (`libvulkan_lvp.so` LLVM JIT).
            let max_budget_ms = if is_software_cpu {
                if cfg!(debug_assertions) {
                    if width <= 640 { 125.0 } else { 250.0 }
                } else if width <= 640 {
                    90.0
                } else {
                    220.0
                }
            } else if cfg!(debug_assertions) {
                50.0
            } else if width <= 640 {
                8.33 // >= 120 FPS at 360p
            } else {
                16.67 // >= 60 FPS at 720p HD
            };
            assert!(
                rgba_ms <= max_budget_ms,
                "Preset {preset:?} at {width}x{height} (software_cpu={is_software_cpu}) exceeded frame budget: {rgba_ms:.2} ms/frame (budget {max_budget_ms:.2} ms)"
            );
            assert!(
                full_ms <= max_budget_ms,
                "Preset {preset:?} full readback at {width}x{height} (software_cpu={is_software_cpu}) exceeded frame budget: {full_ms:.2} ms/frame (budget {max_budget_ms:.2} ms)"
            );
        }
    }
}

#[test]
#[serial]
fn test_scenic_presets_default_hud_clutter_disabled_unless_explicitly_enabled() {
    use tona_video::{VisualScopeMode, VisualSpectrumMode};

    for preset in &VideoPreset::ALL[3..17] {
        let config = VideoRenderConfig {
            width: 160,
            height: 90,
            fps: 60.0,
            preset: *preset,
        };
        let mut renderer = GpuVideoRenderer::new(config).expect("init renderer");

        let mut u_auto = build_synthetic_uniforms(15, 0.85);
        u_auto.palette_id = preset.preset_id();
        u_auto.shader_params[6] = VisualSpectrumMode::Auto.id() as f32;
        u_auto.shader_params[7] = VisualScopeMode::Auto.id() as f32;
        let frame_auto = renderer.render_frame(&u_auto).expect("render auto");

        let mut u_off = u_auto;
        u_off.shader_params[6] = VisualSpectrumMode::Off.id() as f32;
        u_off.shader_params[7] = VisualScopeMode::Off.id() as f32;
        let frame_off = renderer.render_frame(&u_off).expect("render off");

        assert_eq!(
            frame_auto.rgba8, frame_off.rgba8,
            "Art/Scenic preset {preset:?} must default to HUD spectrum/scope OFF when set to #auto"
        );

        let mut u_explicit_hud = u_auto;
        u_explicit_hud.shader_params[6] = VisualSpectrumMode::BottomFlame.id() as f32;
        u_explicit_hud.shader_params[7] = VisualScopeMode::CircularHalo.id() as f32;
        let frame_hud = renderer
            .render_frame(&u_explicit_hud)
            .expect("render explicit hud");
        assert_ne!(
            frame_auto.rgba8, frame_hud.rgba8,
            "Art/Scenic preset {preset:?} must render spectrum/scope overlays when explicitly enabled"
        );
    }
}

#[test]
#[serial]
fn test_custom_user_wgsl_scene_shader_compiles_validates_and_renders() {
    let custom_wgsl = r"
struct GpuStemFeatures {
    rms: f32,
    peak: f32,
    envelope: f32,
    spectral_flux: f32,
    spectral_centroid_norm: f32,
    sub_energy: f32,
    mid_energy: f32,
    high_energy: f32,
}

struct GpuVisualUniforms {
    time_seconds: f32,
    beat_position: f32,
    bpm: f32,
    frame_index: u32,
    resolution: vec2<u32>,
    fps: f32,
    palette_id: u32,
    master_rms: vec2<f32>,
    master_peak: vec2<f32>,
    stereo_correlation: f32,
    spectral_centroid_hz: f32,
    spectral_flux: f32,
    transient_gate: f32,
    shader_params: array<vec4<f32>, 5>,
    stems: array<GpuStemFeatures, 8>,
    spectrum_bins: array<vec4<f32>, 16>,
    scope_xy_packed: array<vec4<f32>, 128>,
}

@group(0) @binding(0) var<uniform> u: GpuVisualUniforms;
@group(0) @binding(1) var<storage, read_write> hdr_canvas: array<vec4<f32>>;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.resolution.x || gid.y >= u.resolution.y) {
        return;
    }
    let uv = (vec2<f32>(f32(gid.x), f32(gid.y)) / vec2<f32>(f32(u.resolution.x), f32(u.resolution.y))) * 2.0 - 1.0;
    let r = length(uv);
    let kick_env = u.stems[0].envelope;
    let ring = exp(-abs(r - (0.35 + kick_env * 0.25)) * 14.0);
    let col = vec3<f32>(0.15 + ring * 1.4, 0.08 + kick_env * 0.9, 0.35 + (1.0 - r) * 0.5);
    let idx = gid.y * u.resolution.x + gid.x;
    hdr_canvas[idx] = vec4<f32>(col, 1.0);
}
";

    let config = VideoRenderConfig {
        width: 160,
        height: 90,
        fps: 60.0,
        preset: VideoPreset::SynthwaveCanyon,
    };
    let mut custom_renderer = GpuVideoRenderer::with_custom_scene_wgsl(config, custom_wgsl)
        .expect("Custom user WGSL scene shader must compile and pass layout validation");

    let u_quiet = build_synthetic_uniforms(0, 0.05);
    let u_loud = build_synthetic_uniforms(1, 0.95);
    let frame_quiet = custom_renderer
        .render_frame(&u_quiet)
        .expect("render custom quiet");
    let frame_loud = custom_renderer
        .render_frame(&u_loud)
        .expect("render custom loud");

    assert_ne!(
        frame_quiet.rgba8, frame_loud.rgba8,
        "Custom user WGSL shader must react to audio stem envelopes"
    );
    assert!(
        mean_u8(&frame_loud.rgba8) > mean_u8(&frame_quiet.rgba8) + 5.0,
        "Custom user WGSL shader loud frame must be brighter than quiet frame"
    );

    // Verify that a malformed uniform binding struct is caught by layout reflection
    let bad_wgsl = r"
struct BadUniforms {
    wrong_field: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: BadUniforms;
@group(0) @binding(1) var<storage, read_write> hdr_canvas: array<vec4<f32>>;
@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    hdr_canvas[gid.x] = u.wrong_field;
}
";
    let bad_res = GpuVideoRenderer::with_custom_scene_wgsl(config, bad_wgsl);
    assert!(
        matches!(bad_res, Err(tona_video::VideoError::LayoutMismatch { .. })),
        "Expected LayoutMismatch error for mismatched custom shader uniform struct, got: {bad_res:?}"
    );
}

#[test]
#[serial]
fn test_seamless_inter_scene_morph_transitions_and_intra_scene_3d_morph() {
    use tona_video::VisualTransitionMode;

    let mut renderer = GpuVideoRenderer::new(VideoRenderConfig {
        width: 160,
        height: 90,
        fps: 60.0,
        preset: VideoPreset::CyberpunkSpectrum,
    })
    .expect("Failed to initialize GpuVideoRenderer");

    // 1. Verify intra-scene 3D geometry morphing (`shader_params[16]`) produces distinct frames
    for preset in [
        VideoPreset::CyberpunkSpectrum,
        VideoPreset::PlasmaAurora,
        VideoPreset::SynthwaveCanyon,
        VideoPreset::BlackholeGravitational,
        VideoPreset::CrystalCavern,
        VideoPreset::LotusZenGarden,
        VideoPreset::CelestialMagnetosphere,
        VideoPreset::MinimalSpline,
    ] {
        let mut u0 = build_synthetic_uniforms(4, 0.55);
        u0.palette_id = preset.preset_id();
        u0.shader_params[16] = 0.0;
        let frame_m0 = renderer.render_frame(&u0).expect("render morph 0.0");

        let mut u1 = u0;
        u1.shader_params[16] = 0.85;
        let frame_m1 = renderer.render_frame(&u1).expect("render morph 0.85");

        assert_ne!(
            frame_m0.rgba8, frame_m1.rgba8,
            "Intra-scene 3D morph (shader_params[16]) must visibly alter geometry for preset {preset:?}"
        );
    }

    // 2. Verify cross-shader inter-scene morphing (`CyberpunkRaymarch (0) -> LotusZenGarden (15)`)
    //    across all 5 transition modes (`Portal`, `Crossfade`, `Vortex`, `Shockwave`, `LumaBurn`)
    let mut u_scene_a = build_synthetic_uniforms(8, 0.65);
    u_scene_a.palette_id = VideoPreset::CyberpunkSpectrum.preset_id();
    u_scene_a.shader_params[18] = 0.0;
    let frame_a = renderer.render_frame(&u_scene_a).expect("render scene A");

    let mut u_scene_b = u_scene_a;
    u_scene_b.palette_id = VideoPreset::LotusZenGarden.preset_id();
    let frame_b = renderer.render_frame(&u_scene_b).expect("render scene B");
    assert_ne!(frame_a.rgba8, frame_b.rgba8);

    let mut mode_frames = Vec::new();
    for mode in [
        VisualTransitionMode::Portal,
        VisualTransitionMode::Crossfade,
        VisualTransitionMode::Vortex,
        VisualTransitionMode::Shockwave,
        VisualTransitionMode::LumaBurn,
    ] {
        let mut u_mid = u_scene_a;
        u_mid.palette_id = VideoPreset::CyberpunkSpectrum.preset_id();
        u_mid.shader_params[17] = VideoPreset::LotusZenGarden.preset_id() as f32;
        u_mid.shader_params[18] = 0.50;
        u_mid.shader_params[19] = mode.id() as f32;

        let frame_mid = renderer
            .render_frame(&u_mid)
            .unwrap_or_else(|e| panic!("Failed rendering morph transition {mode:?}: {e}"));
        assert!(
            mean_u8(&frame_mid.rgba8) > 2.0,
            "Transition {mode:?} mid-frame must be non-black"
        );
        assert_ne!(
            frame_mid.rgba8, frame_a.rgba8,
            "Transition {mode:?} at scene_mix=0.5 must differ from pure Scene A"
        );
        assert_ne!(
            frame_mid.rgba8, frame_b.rgba8,
            "Transition {mode:?} at scene_mix=0.5 must differ from pure Scene B"
        );
        mode_frames.push((mode, frame_mid.rgba8));
    }

    // Verify that different transition modes produce distinct spatial domain warps / composites
    for i in 0..mode_frames.len() {
        for j in (i + 1)..mode_frames.len() {
            assert_ne!(
                mode_frames[i].1, mode_frames[j].1,
                "Transition modes {:?} and {:?} must produce distinct visual transitions",
                mode_frames[i].0, mode_frames[j].0
            );
        }
    }

    // 3. Verify that scene_mix = 1.0 promotes directly to target_scene (`LotusZenGarden`)
    let mut u_complete = u_scene_a;
    u_complete.palette_id = VideoPreset::CyberpunkSpectrum.preset_id();
    u_complete.shader_params[17] = VideoPreset::LotusZenGarden.preset_id() as f32;
    u_complete.shader_params[18] = 1.0;
    let frame_complete = renderer
        .render_frame(&u_complete)
        .expect("render scene_mix=1.0");
    assert_eq!(
        frame_complete.rgba8, frame_b.rgba8,
        "scene_mix=1.0 must promote cleanly to pure target_scene without artifacts"
    );
}

#[test]
#[serial]
fn test_wgpu_and_vulkan_backends_compile_and_render_all_presets_and_wgsl_tmpl_hooks() {
    use tona_video::{BackendKind, TargetDialect};

    let config = VideoRenderConfig {
        width: 160,
        height: 90,
        fps: 60.0,
        preset: VideoPreset::CyberpunkSpectrum,
    };

    let mut renderer_vk =
        GpuVideoRenderer::new_vulkan(config).expect("GpuVideoRenderer::new_vulkan must initialize");
    let mut renderer_wgpu =
        GpuVideoRenderer::new_wgpu(config).expect("GpuVideoRenderer::new_wgpu must initialize");

    assert_eq!(renderer_vk.backend_kind(), BackendKind::Vulkan);
    assert_eq!(renderer_vk.dialect(), TargetDialect::Vulkan);
    assert_eq!(renderer_wgpu.backend_kind(), BackendKind::Wgpu);
    assert_eq!(renderer_wgpu.dialect(), TargetDialect::WebGpu);

    // 1. Verify all 18 built-in presets compile, pass 2704-byte layout verification, and render on both Vulkan and wgpu
    for preset in VideoPreset::ALL {
        let mut u = build_synthetic_uniforms(12, 0.80);
        u.palette_id = preset.preset_id();
        u.shader_params[2] = 1.25;
        u.shader_params[16] = 0.35; // intra-scene 3D morph

        let frame_vk = renderer_vk
            .render_frame(&u)
            .unwrap_or_else(|e| panic!("Vulkan render failed for {preset:?}: {e}"));
        let frame_wgpu = renderer_wgpu
            .render_frame(&u)
            .unwrap_or_else(|e| panic!("wgpu render failed for {preset:?}: {e}"));

        let mean_vk = mean_u8(&frame_vk.rgba8);
        let mean_wgpu = mean_u8(&frame_wgpu.rgba8);
        let min_luma = if preset == VideoPreset::MinimalSpline {
            1.5
        } else {
            10.0
        };
        assert!(
            mean_vk > min_luma && mean_wgpu > min_luma,
            "Preset {preset:?} must render vivid non-black frames on both Vulkan ({mean_vk:.2}) and wgpu ({mean_wgpu:.2})"
        );
        assert!(
            (mean_vk - mean_wgpu).abs() < 3.0,
            "Preset {preset:?} mean RGBA luma must match closely across Vulkan ({mean_vk:.2}) and wgpu ({mean_wgpu:.2})"
        );
    }

    // 2. Verify genuine wgsl-tmpl `user_scene_hooks` fragment compiles and renders `#custom` on both Vulkan and wgpu
    let hooks_tmpl = r#"/*! ---
name: user_scene_hooks
description: "Test user 2D pixel shader and 3D SDF raymarching evaluation hooks."
--- */

fn vs_eval_user_sdf(pos: vec3<f32>, t: f32) -> vec4<f32> {
    let q = vs_twist3(vs_rot_y(pos, t * 0.6), 0.35 + vs_morph * 0.8);
    let d1 = vs_sd_octahedron(q, 0.72 + vs_bass * 0.22);
    let d2 = vs_sd_torus(q, 1.05, 0.14 + vs_high * 0.06);
    let d = vs_smin(d1, d2, 0.18);
    return vec4<f32>(d, 0.3 + vs_morph * 0.4, 0.0, 0.0);
}

fn vs_eval_user_shader(p: vec2<f32>, t: f32) -> vec3<f32> {
    let q = vs_kaleido(p, 6.0);
    let w = vs_fbm(q * 2.2 + vec2<f32>(t * 0.2, -t * 0.15));
    let ring = vs_glow(vs_sd_ring(p, 0.65 + vs_bass * 0.2, 0.025), 0.025, 1.3);
    return vs_palette(w * 0.6 + vs_centroid * 0.3, 1.0) * (0.25 + ring * 0.75);
}
"#;

    renderer_vk
        .set_custom_scene_hooks(hooks_tmpl, true, true)
        .expect("Vulkan set_custom_scene_hooks must validate and compile wgsl-tmpl");
    renderer_wgpu
        .set_custom_scene_hooks(hooks_tmpl, true, true)
        .expect("wgpu set_custom_scene_hooks must validate and compile wgsl-tmpl");

    // Verify wgsl-tmpl frontmatter validation rejects fragments missing `description:`
    let invalid_hooks = r#"/*! --- name: user_scene_hooks --- */
fn vs_eval_user_sdf(p: vec3<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }"#;
    assert!(matches!(
        renderer_vk.set_custom_scene_hooks(invalid_hooks, false, true),
        Err(tona_video::VideoError::TemplateValidation(_))
    ));

    let mut u_custom = build_synthetic_uniforms(16, 0.90);
    u_custom.palette_id = VideoPreset::CustomShader.preset_id();
    u_custom.shader_params[16] = 0.50;

    let custom_vk = renderer_vk
        .render_frame(&u_custom)
        .expect("Vulkan render #custom wgsl-tmpl");
    let custom_wgpu = renderer_wgpu
        .render_frame(&u_custom)
        .expect("wgpu render #custom wgsl-tmpl");

    let custom_mean_vk = mean_u8(&custom_vk.rgba8);
    let custom_mean_wgpu = mean_u8(&custom_wgpu.rgba8);
    assert!(
        custom_mean_vk > 10.0 && custom_mean_wgpu > 10.0,
        "Custom wgsl-tmpl scene must render vivid non-black frames on both Vulkan ({custom_mean_vk:.2}) and wgpu ({custom_mean_wgpu:.2})"
    );
    assert!(
        (custom_mean_vk - custom_mean_wgpu).abs() < 3.0,
        "Custom wgsl-tmpl scene must match closely across Vulkan ({custom_mean_vk:.2}) and wgpu ({custom_mean_wgpu:.2})"
    );

    // 3. Verify reset_custom_scene() restores default_custom_bg and uniform indices (reactivity [0].z, speed [3].y, rotation [1].y, kaleido [0].y) work
    renderer_vk.reset_custom_scene();
    let reset_frame = renderer_vk
        .render_frame(&u_custom)
        .expect("Vulkan render after reset_custom_scene");
    assert_ne!(
        custom_vk.rgba8, reset_frame.rgba8,
        "reset_custom_scene must restore the default custom background kernel"
    );

    let uniform_hooks = r#"/*! ---
name: user_scene_hooks
description: "Verify vs_reactivity, vs_speed, vs_rotation, and vs_kaleido_folds uniform bindings."
--- */

fn vs_eval_user_shader(p: vec2<f32>, t: f32) -> vec3<f32> {
    let ang = atan2(p.y, p.x);
    let r = length(p);
    let wave = 0.5 + 0.5 * sin(ang * max(vs_kaleido_folds, 1.0) + t * 2.5 + vs_rotation);
    return vec3<f32>(wave * clamp(vs_rms, 0.1, 2.0), 0.25 + 0.5 * sin(t), 0.5 * (1.0 - r));
}
"#;
    renderer_vk
        .set_custom_scene_hooks(uniform_hooks, true, false)
        .expect("compile uniform_hooks");

    let mut u_base = build_synthetic_uniforms(24, 0.75);
    u_base.palette_id = VideoPreset::CustomShader.preset_id();
    u_base.shader_params[1] = 2.0; // kaleidoscope ([0].y)
    u_base.shader_params[2] = 0.5; // reactivity ([0].z)
    u_base.shader_params[5] = 0.0; // rotation ([1].y)
    u_base.shader_params[13] = 1.0; // speed ([3].y)
    let f_base = renderer_vk.render_frame(&u_base).expect("base frame");

    let mut u_kaleido = u_base;
    u_kaleido.shader_params[1] = 8.0;
    let f_kaleido = renderer_vk.render_frame(&u_kaleido).expect("kaleido frame");
    assert_ne!(
        f_base.rgba8, f_kaleido.rgba8,
        "vs_kaleido_folds (u.shader_params[0].y) must alter custom shader output"
    );

    let mut u_react = u_base;
    u_react.shader_params[2] = 2.5;
    let f_react = renderer_vk
        .render_frame(&u_react)
        .expect("reactivity frame");
    assert_ne!(
        f_base.rgba8, f_react.rgba8,
        "vs_reactivity (u.shader_params[0].z) must alter custom shader output"
    );

    let mut u_rot = u_base;
    u_rot.shader_params[5] = 1.2;
    let f_rot = renderer_vk.render_frame(&u_rot).expect("rotation frame");
    assert_ne!(
        f_base.rgba8, f_rot.rgba8,
        "vs_rotation (u.shader_params[1].y) must alter custom shader output"
    );

    let mut u_speed = u_base;
    u_speed.shader_params[13] = 3.0;
    let f_speed = renderer_vk.render_frame(&u_speed).expect("speed frame");
    assert_ne!(
        f_base.rgba8, f_speed.rgba8,
        "vs_speed (u.shader_params[3].y) must alter custom shader output"
    );
}

#[test]
#[serial]
fn test_per_device_memo_and_batched_readback_parity_across_backends() {
    use std::sync::Arc;

    use tona_video::{BackendKind, RenderedVideoFrame};

    let config = VideoRenderConfig {
        width: 160,
        height: 90,
        fps: 60.0,
        preset: VideoPreset::CyberpunkSpectrum,
    };

    for backend in [BackendKind::Vulkan, BackendKind::Wgpu] {
        let mut primary = GpuVideoRenderer::new_with_backend(config, backend)
            .unwrap_or_else(|e| panic!("init primary {backend:?}: {e}"));
        let shared_device = Arc::clone(primary.device());
        let compiles_before = shared_device.compile_count();

        let mut secondary_rgba = GpuVideoRenderer::with_device(Arc::clone(&shared_device), config)
            .unwrap_or_else(|e| panic!("with_device rgba {backend:?}: {e}"));
        let mut secondary_yuv = GpuVideoRenderer::with_device(Arc::clone(&shared_device), config)
            .unwrap_or_else(|e| panic!("with_device yuv {backend:?}: {e}"));

        assert_eq!(
            shared_device.compile_count(),
            compiles_before,
            "{backend:?} PerDevice memo must reuse compiled kernels across with_device instances"
        );

        let uniforms = build_synthetic_uniforms(7, 0.72);
        let mut full_frame = RenderedVideoFrame::new(config.width, config.height);
        let mut rgba_only = RenderedVideoFrame::new(config.width, config.height);
        let mut yuv_only = RenderedVideoFrame::new(config.width, config.height);

        primary
            .render_frame_into(&uniforms, &mut full_frame)
            .unwrap_or_else(|e| panic!("render_frame_into {backend:?}: {e}"));
        secondary_rgba
            .render_frame_rgba_into(&uniforms, &mut rgba_only)
            .unwrap_or_else(|e| panic!("render_frame_rgba_into {backend:?}: {e}"));
        secondary_yuv
            .render_frame_yuv420_into(&uniforms, &mut yuv_only)
            .unwrap_or_else(|e| panic!("render_frame_yuv420_into {backend:?}: {e}"));

        assert_eq!(
            full_frame.rgba8, rgba_only.rgba8,
            "{backend:?} batched 4-plane readback RGBA must match single-plane RGBA readback"
        );
        assert_eq!(
            full_frame.yuv420_y, yuv_only.yuv420_y,
            "{backend:?} batched 4-plane readback Y must match 3-plane YUV readback"
        );
        assert_eq!(
            full_frame.yuv420_u, yuv_only.yuv420_u,
            "{backend:?} batched 4-plane readback U must match 3-plane YUV readback"
        );
        assert_eq!(
            full_frame.yuv420_v, yuv_only.yuv420_v,
            "{backend:?} batched 4-plane readback V must match 3-plane YUV readback"
        );
    }
}
