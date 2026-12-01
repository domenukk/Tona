use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use std::{process::Command, time::Duration};

use bevy::prelude::*;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use tempfile::tempdir;

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use super::worker::{compute_cache_frame_budget, video_worker};
use super::*;
use crate::widgets::arrangement_timeline::PlaybackPosition;

fn make_video_test_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::asset::AssetPlugin::default(),
        bevy::image::ImagePlugin::default(),
    ));
    app.init_asset::<Image>();
    app
}

fn spawn_video_harness(
    app: &mut App,
    state: VideoPlayerState,
    beat: f64,
) -> (Entity, Entity, Entity) {
    let container = app.world_mut().spawn((VideoPlayerContainer, state)).id();
    let timeline = app.world_mut().spawn(PlaybackPosition(beat)).id();
    let playhead = app
        .world_mut()
        .spawn((Node::default(), VideoTimelinePlayhead))
        .id();
    app.world_mut().spawn(VideoFrameDisplayBg);
    (container, timeline, playhead)
}

fn marker_entities(app: &mut App) -> Vec<Entity> {
    let mut q = app
        .world_mut()
        .query_filtered::<Entity, With<VideoTimelineMarker>>();
    q.iter(app.world()).collect()
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
#[test]
fn test_video_worker_invalid_file() {
    let (_tx, rx) = mpsc::channel();
    let cache = Arc::new(Mutex::new(HashMap::new()));
    let video_data_arc = Arc::new(Mutex::new(None));

    video_worker(
        "nonexistent_video_123.mp4".to_string(),
        rx,
        cache,
        video_data_arc.clone(),
    );

    let data = video_data_arc.lock().unwrap();
    assert!(data.as_ref().is_some_and(Result::is_err));
    drop(data);
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
#[test]
fn test_video_worker_valid_file() {
    let dir = tempdir().unwrap();
    let video_path = dir.path().join("test_video.mp4");
    let path_str = video_path.to_str().unwrap().to_string();

    let spawn_result = Command::new("ffmpeg")
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x240:rate=10",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            &path_str,
        ])
        .status();

    let status = spawn_result.expect("ffmpeg CLI must be available for video_player test");
    assert!(
        status.success() && video_path.exists(),
        "ffmpeg testsrc generation failed with status {status}"
    );

    let (tx, rx) = mpsc::channel();
    let cache = Arc::new(Mutex::new(HashMap::new()));
    let video_data_arc = Arc::new(Mutex::new(None));

    let (cache_clone, video_data_clone) = (cache.clone(), video_data_arc.clone());
    let handle = std::thread::spawn(move || {
        video_worker(path_str, rx, cache_clone, video_data_clone);
    });

    std::thread::sleep(Duration::from_millis(500));

    {
        let data = video_data_arc.lock().unwrap();
        let video_data = data.as_ref().unwrap().as_ref().unwrap();
        let (w, h, fps) = (video_data.width, video_data.height, video_data.fps);
        drop(data);
        assert_eq!((w, h, fps), (320, 240, 10.0));
    }

    tx.send(VideoCommand::Seek(5)).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    {
        let data = video_data_arc.lock().unwrap();
        let frame = data
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .current_stream_frame;
        drop(data);
        assert!(frame >= 5);
    }

    tx.send(VideoCommand::Stop).unwrap();
    handle.join().unwrap();

    let cache_len = cache.lock().unwrap().len();
    assert_ne!(cache_len, 0);
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
fn run_worker_decode_and_seek(
    path_str: String,
    expected_w: u32,
    expected_h: u32,
    expected_fps: f32,
    seek_target: u32,
) {
    let (tx, rx) = mpsc::channel();
    let cache = Arc::new(Mutex::new(HashMap::new()));
    let video_data_arc = Arc::new(Mutex::new(None));

    let (cache_clone, video_data_clone) = (cache.clone(), video_data_arc.clone());
    let handle = std::thread::spawn(move || {
        video_worker(path_str, rx, cache_clone, video_data_clone);
    });

    let mut ready = None;
    for _ in 0..100 {
        {
            let guard = video_data_arc.lock().unwrap();
            if let Some(res) = guard.as_ref() {
                ready = Some(res.clone());
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let meta = ready
        .expect("worker must populate metadata")
        .expect("worker must decode cleanly");
    assert_eq!((meta.width, meta.height), (expected_w, expected_h));
    assert!(
        (meta.fps - expected_fps).abs() < 0.5,
        "expected fps ~{expected_fps}, got {}",
        meta.fps
    );

    tx.send(VideoCommand::Seek(seek_target)).unwrap();
    let mut sought_frame_present = false;
    for _ in 0..200 {
        {
            let guard = cache.lock().unwrap();
            let cleared = seek_target == 0 || !guard.contains_key(&0);
            if cleared && let Some(rgba) = guard.get(&seek_target) {
                assert_eq!(
                    rgba.len(),
                    (expected_w as usize) * (expected_h as usize) * 4
                );
                assert!(
                    rgba.iter().any(|&b| b != 0),
                    "decoded RGBA frame must be non-empty"
                );
                sought_frame_present = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    tx.send(VideoCommand::Stop).unwrap();
    handle.join().unwrap();
    assert!(
        sought_frame_present,
        "expected frame {seek_target} in cache after seek"
    );
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
#[test]
fn test_video_worker_pure_rust_y4m_and_gif_without_external_tools() {
    let dir = tempdir().unwrap();

    // 1. Self-contained pure-Rust Y4M (YUV420p) fixture
    let y4m_path = dir.path().join("synthetic.y4m");
    {
        let file = std::fs::File::create(&y4m_path).unwrap();
        let mut enc = y4m::encode(16, 16, y4m::Ratio::new(10, 1))
            .with_colorspace(y4m::Colorspace::C420)
            .write_header(file)
            .unwrap();
        for idx in 0u8..8 {
            let y_plane = vec![32u8.saturating_add(idx * 24); 16 * 16];
            let u_plane = vec![128u8; 8 * 8];
            let v_plane = vec![128u8; 8 * 8];
            let frame = y4m::Frame::new([&y_plane, &u_plane, &v_plane], None);
            enc.write_frame(&frame).unwrap();
        }
    }
    run_worker_decode_and_seek(y4m_path.to_string_lossy().into_owned(), 16, 16, 10.0, 5);

    // 2. Self-contained pure-Rust animated GIF fixture (10 cs/frame == 10 fps)
    let gif_path = dir.path().join("synthetic.gif");
    {
        let mut file = std::fs::File::create(&gif_path).unwrap();
        let palette = [0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00];
        let mut enc = gif::Encoder::new(&mut file, 16, 16, &palette).unwrap();
        for idx in 0u8..6 {
            let mut frame = gif::Frame::default();
            frame.width = 16;
            frame.height = 16;
            frame.delay = 10;
            frame.buffer = std::borrow::Cow::Owned(vec![idx % 2; 16 * 16]);
            enc.write_frame(&frame).unwrap();
        }
    }
    run_worker_decode_and_seek(gif_path.to_string_lossy().into_owned(), 16, 16, 10.0, 4);
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
#[test]
fn test_video_worker_decodes_mkv_webm_ivf_and_annex_b() {
    let dir = tempdir().unwrap();
    let cases: &[(&str, &[&str])] = &[
        ("sample.mkv", &["-c:v", "libx264", "-pix_fmt", "yuv420p"]),
        (
            "sample.webm",
            &["-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p"],
        ),
        ("sample.ivf", &["-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p"]),
        ("sample.h264", &["-c:v", "libx264", "-pix_fmt", "yuv420p"]),
    ];

    for (filename, codec_args) in cases {
        let out_path = dir.path().join(filename);
        let out_str = out_path.to_string_lossy().into_owned();
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.8:size=64x48:rate=10",
            ])
            .args(*codec_args)
            .arg(&out_str)
            .status()
            .expect("ffmpeg CLI must be available to generate multi-format fixtures");
        assert!(
            status.success(),
            "ffmpeg failed generating {filename}: {status}"
        );
        run_worker_decode_and_seek(out_str, 64, 48, 10.0, 4);
    }

    // Unsupported H.264 High 4:4:4 Predictive streams must fail loudly instead of silently stalling.
    let h264_444_path = dir.path().join("unsupported_444.mp4");
    let h264_444_str = h264_444_path.to_string_lossy().into_owned();
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.4:size=32x32:rate=10",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv444p",
            &h264_444_str,
        ])
        .status()
        .expect("ffmpeg CLI must be available to generate 4:4:4 fixture");
    assert!(status.success(), "ffmpeg failed generating 4:4:4 mp4");
    let (tx, rx) = mpsc::channel();
    drop(tx);
    let cache = Arc::new(Mutex::new(HashMap::new()));
    let video_data_arc = Arc::new(Mutex::new(None));
    video_worker(h264_444_str, rx, cache, video_data_arc.clone());
    let result = video_data_arc.lock().unwrap().clone();
    assert!(
        matches!(result, Some(Err(ref msg)) if msg.contains("chroma_format_idc=3")),
        "expected loud chroma_format_idc=3 error for unsupported H.264 4:4:4 stream, got {result:?}"
    );
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
#[test]
fn test_video_worker_cache_budget_coalesced_scrub_and_tagged_y4m() {
    assert_eq!(compute_cache_frame_budget(0, 0), 4);
    assert_eq!(compute_cache_frame_budget(320, 240), 100);
    assert_eq!(compute_cache_frame_budget(1920, 1080), 16);
    assert_eq!(compute_cache_frame_budget(3840, 2160), 4);

    let dir = tempdir().unwrap();
    // Variable per-frame tagged Y4M exercises the non-uniform SeekFrom header-index fallback.
    let tagged_y4m = dir.path().join("tagged.y4m");
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tagged_y4m).unwrap();
        writeln!(f, "YUV4MPEG2 W16 H16 F24:1 Ip C420").unwrap();
        for idx in 0u8..30 {
            writeln!(f, "FRAME Xidx={idx}").unwrap();
            f.write_all(&vec![20u8.saturating_add(idx * 7); 16 * 16])
                .unwrap();
            f.write_all(&[128u8; 8 * 8 * 2]).unwrap();
        }
    }

    let (tx, rx) = mpsc::channel();
    let cache = Arc::new(Mutex::new(HashMap::new()));
    let video_data_arc = Arc::new(Mutex::new(None));
    let cache_bg = cache.clone();
    let path_str = tagged_y4m.to_string_lossy().into_owned();
    let handle = std::thread::spawn(move || {
        video_worker(path_str, rx, cache_bg, video_data_arc);
    });

    // Wait for EOF so the worker enters blocking recv() idle state.
    let mut reached_eof = false;
    for _ in 0..100 {
        if cache.lock().unwrap().contains_key(&29) {
            reached_eof = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(reached_eof, "worker should decode all 30 tagged Y4M frames");

    // Burst 25 rapid scrub seeks — worker must coalesce to frame 24, clearing pre-seek frame 0.
    for target in 0u32..=24 {
        tx.send(VideoCommand::Seek(target)).unwrap();
    }
    let mut got_24 = false;
    for _ in 0..200 {
        let guard = cache.lock().unwrap();
        if !guard.contains_key(&0)
            && let Some(rgba) = guard.get(&24)
        {
            assert_eq!(rgba.len(), 16 * 16 * 4);
            assert!(
                !guard.contains_key(&23),
                "pre-roll frame 23 must not be populated after coalesced seek to 24"
            );
            got_24 = true;
            break;
        }
        drop(guard);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        got_24,
        "worker must wake from EOF and emit coalesced frame 24"
    );

    tx.send(VideoCommand::Stop).unwrap();
    handle.join().unwrap();
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
#[test]
fn test_video_worker_multi_gop_keyframe_seek_and_1080p_timing() {
    let dir = tempdir().unwrap();

    // Multi-GOP Annex-B H.264 & VP9 IVF (keyint=8 across 24 frames) to verify keyframe index seek.
    for (name, args) in [
        (
            "multi_gop.h264",
            &["-c:v", "libx264", "-g", "8", "-pix_fmt", "yuv420p"][..],
        ),
        (
            "multi_gop.ivf",
            &["-c:v", "libvpx-vp9", "-g", "8", "-pix_fmt", "yuv420p"][..],
        ),
    ] {
        let p = dir.path().join(name);
        let p_str = p.to_string_lossy().into_owned();
        let st = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1.0:size=64x48:rate=24",
            ])
            .args(args)
            .arg(&p_str)
            .status()
            .expect("ffmpeg CLI available");
        assert!(st.success(), "ffmpeg failed generating {name}");
        run_worker_decode_and_seek(p_str, 64, 48, 24.0, 19);
    }

    // Measure 1080p decode + mid-GOP seek throughput on H.264 MP4 and VP9 WebM.
    for (name, args) in [
        (
            "bench_1080p.mp4",
            &[
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-g",
                "12",
                "-pix_fmt",
                "yuv420p",
            ][..],
        ),
        (
            "bench_1080p.webm",
            &[
                "-c:v",
                "libvpx-vp9",
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-g",
                "12",
                "-pix_fmt",
                "yuv420p",
            ][..],
        ),
    ] {
        let p = dir.path().join(name);
        let p_str = p.to_string_lossy().into_owned();
        let st = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.5:size=1920x1080:rate=24",
            ])
            .args(args)
            .arg(&p_str)
            .status()
            .expect("ffmpeg CLI available");
        assert!(st.success(), "ffmpeg failed generating {name}");

        let t0 = std::time::Instant::now();
        let (tx, rx) = mpsc::channel();
        let cache = Arc::new(Mutex::new(HashMap::new()));
        let data_arc = Arc::new(Mutex::new(None));
        let c_bg = cache.clone();
        let handle = std::thread::spawn(move || video_worker(p_str, rx, c_bg, data_arc));
        let decode_deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !cache.lock().unwrap().contains_key(&11) {
            assert!(
                std::time::Instant::now() < decode_deadline,
                "timed out waiting for frame 11 of {name}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let decode_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let cached_after_decode = cache.lock().unwrap().len();
        assert!(
            cached_after_decode <= compute_cache_frame_budget(1920, 1080),
            "cache exceeded 128 MiB frame budget: {cached_after_decode}"
        );

        let t_seek = std::time::Instant::now();
        let seek_deadline = t_seek + Duration::from_secs(20);
        tx.send(VideoCommand::Seek(9)).unwrap();
        loop {
            let done = {
                let guard = cache.lock().unwrap();
                !guard.contains_key(&0) && guard.contains_key(&9)
            };
            if done {
                break;
            }
            assert!(
                std::time::Instant::now() < seek_deadline,
                "timed out waiting for seek(9) of {name}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let seek_ms = t_seek.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "[bench] {name} 1920x1080: 12 frames decoded in {decode_ms:.1} ms ({:.1} fps), seek(9) in {seek_ms:.1} ms",
            12_000.0 / decode_ms.max(0.1)
        );
        tx.send(VideoCommand::Stop).unwrap();
        handle.join().unwrap();
    }
}

#[test]
fn test_video_playback_synchronization() {
    let mut app = make_video_test_app();
    let (container, timeline_entity, _) =
        spawn_video_harness(&mut app, VideoPlayerState::default(), 0.0);
    app.add_systems(Update, update_video_player);

    for (beat, expected_frame) in [(0.0, 0), (2.0, 24), (4.0, 48)] {
        app.world_mut()
            .get_mut::<PlaybackPosition>(timeline_entity)
            .unwrap()
            .0 = beat;
        app.update();
        assert_eq!(
            app.world()
                .get::<VideoPlayerState>(container)
                .unwrap()
                .current_frame,
            expected_frame
        );
    }
}

#[test]
fn test_video_rendering_behavior() {
    let mut app = make_video_test_app();
    let mut cache = HashMap::new();
    cache.insert(24, vec![255u8; 320 * 240 * 4]);

    let (container, _, _) = spawn_video_harness(
        &mut app,
        VideoPlayerState {
            frame_cache: Arc::new(Mutex::new(cache)),
            ..default()
        },
        2.0,
    );

    app.add_systems(Update, update_video_player);
    app.update();
    app.world_mut().flush();

    let state = app.world().get::<VideoPlayerState>(container).unwrap();
    assert_eq!(state.current_frame, 24);

    let handle = state.frame_texture.clone().unwrap();
    let images = app.world().resource::<Assets<Image>>();
    let image = images.get(&handle).unwrap();
    let data = image.data.as_ref().expect("Image data should be present");
    assert_eq!((data.len(), data[0]), (320 * 240 * 4, 255));
}

#[test]
fn test_paused_seek_storm_prevented_and_drop_stops_worker() {
    let mut app = make_video_test_app();
    app.add_systems(Update, update_video_player);

    let (tx, rx) = mpsc::channel();
    let stopped = Arc::new(AtomicBool::new(false));
    let seek_frames = Arc::new(Mutex::new(Vec::<u32>::new()));
    let (stopped_bg, seeks_bg) = (stopped.clone(), seek_frames.clone());
    let worker_handle = std::thread::spawn(move || {
        for cmd in rx {
            match cmd {
                VideoCommand::Seek(frame) => seeks_bg.lock().unwrap().push(frame),
                VideoCommand::Stop => {
                    stopped_bg.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
    });

    let mut cache = HashMap::new();
    cache.insert(0, vec![42u8; 320 * 240 * 4]);
    let video_data = Arc::new(Mutex::new(Some(Ok(VideoData {
        width: 320,
        height: 240,
        fps: 24.0,
        duration_frames: 1000,
        current_stream_frame: 100,
    }))));

    let (container, timeline, _) = spawn_video_harness(
        &mut app,
        VideoPlayerState {
            frame_cache: Arc::new(Mutex::new(cache)),
            video_data,
            command_sender: Some(tx.clone()),
            worker_guard: Some(VideoWorkerGuard {
                sender: tx,
                handle: Some(worker_handle),
            }),
            loading_started: true,
            ..default()
        },
        0.0,
    );

    for _ in 0..10 {
        app.update();
    }
    app.world_mut()
        .get_mut::<PlaybackPosition>(timeline)
        .unwrap()
        .0 = 40.0;
    for _ in 0..5 {
        app.update();
    }

    app.world_mut().despawn(container);
    assert!(stopped.load(Ordering::SeqCst));
    let recorded = seek_frames.lock().unwrap().clone();
    assert_eq!(recorded, vec![480]);
}

#[test]
fn test_sync_video_markers_gated_and_zero_divisors_safe() {
    let mut app = make_video_test_app();
    app.add_systems(Update, (update_video_player, sync_video_markers));

    let (container, _, playhead) = spawn_video_harness(&mut app, VideoPlayerState::default(), 0.0);
    app.world_mut().spawn((Node::default(), VideoTimelineFrame));

    app.update();
    let first_ids = marker_entities(&mut app);
    assert_eq!(first_ids.len(), 2);

    app.update();
    assert_eq!(first_ids, marker_entities(&mut app));

    {
        let mut state = app
            .world_mut()
            .get_mut::<VideoPlayerState>(container)
            .unwrap();
        (state.bpm, state.fps, state.duration_frames) = (0.0, 0.0, 0);
    }
    app.update();
    let state = app.world().get::<VideoPlayerState>(container).unwrap();
    assert_eq!(
        (state.current_frame, beat_for_progress(state, 0.5)),
        (0, None)
    );
    if let Val::Percent(p) = app.world().get::<Node>(playhead).unwrap().left {
        assert!(p.is_finite() && (0.0..=100.0).contains(&p));
    } else {
        panic!("Playhead left must remain Val::Percent");
    }

    #[cfg(not(feature = "video"))]
    {
        let mut disabled_app = make_video_test_app();
        let (ent, _, _) = spawn_video_harness(
            &mut disabled_app,
            VideoPlayerState {
                video_path: String::from("clip.mp4"),
                ..default()
            },
            0.0,
        );
        disabled_app.add_systems(Update, update_video_player);
        disabled_app.update();
        let st = disabled_app
            .world()
            .get::<VideoPlayerState>(ent)
            .expect("state");
        assert!(
            st.error
                .as_deref()
                .is_some_and(|msg| msg.contains("vut-audio/video")),
            "Expected explicit feature-disabled diagnostic, got: {:?}",
            st.error
        );
    }
}
