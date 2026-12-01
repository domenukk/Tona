//! Integration test for live video stage frame rendering and video container export via FFI.

use tonalang::ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance};

#[test]
fn test_render_video_stage_frame_and_export_video_via_ffi() {
    let storage_dir = std::env::temp_dir().join(format!(
        "tona_video_stage_ffi_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(42, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&storage_dir).expect("create storage_dir");

    let instance = TonaNativeStudioInstance::new(44100.0, storage_dir.clone())
        .expect("Failed to create studio instance");

    let test_script = r#"
        bpm: 130;
        kick = Drum(type: #kick, punch: 0.85);
        sub = PolySynth(waveform: #saw, cutoff: 1200.hz);
        kick > out;
        sub > out;
        section("verse", bars: 1) {
            kick.four();
            sub.play([C2 G2 C3], dur: 0.5.beats);
        }
    "#;

    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: test_script.to_string(),
        quantized: false,
    });
    assert!(
        matches!(load_resp, StudioBridgeResponse::DocumentUpdated { .. }),
        "LoadScript should succeed, got {load_resp:?}"
    );

    // Step audio so telemetry is populated
    let step_resp =
        instance.execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 });
    assert!(
        matches!(step_resp, StudioBridgeResponse::Telemetry { .. }),
        "StepAudioAndCaptureTelemetry should return Telemetry"
    );

    // 1. Test RenderVideoStageFrame (Live GPU Viewport)
    let frame_resp = instance.execute_command(StudioBridgeRequest::RenderVideoStageFrame {
        width: Some(160),
        height: Some(90),
        preset: Some(String::from("cyberpunk_default")),
        shader_params: Some(vec![0.85, 0.5]),
    });

    match frame_resp {
        StudioBridgeResponse::VideoStageFrameRendered {
            width,
            height,
            rgba_bytes,
            frame_index,
            preset,
        } => {
            assert_eq!(width, 160);
            assert_eq!(height, 90);
            assert_eq!(
                rgba_bytes.len(),
                160 * 90 * 4,
                "RGBA8 pixel buffer size must equal width * height * 4"
            );
            assert!(
                rgba_bytes.iter().any(|&b| b > 0),
                "Rendered frame must contain non-zero pixels"
            );
            assert_eq!(frame_index, 1);
            assert_eq!(preset, "cyberpunk_spectrum");
        }
        other => panic!("Expected VideoStageFrameRendered, got {other:?}"),
    }

    // 2. Test ExportVideo with GIF format
    let gif_export_resp = instance.execute_command(StudioBridgeRequest::ExportVideo {
        format: Some(String::from("gif")),
        width: Some(128),
        height: Some(72),
        fps: Some(12.0),
        preset: Some(String::from("retro_grid")),
        duration_seconds: Some(0.25),
        start_beat: None,
        end_beat: None,
        section_name: None,
    });

    match gif_export_resp {
        StudioBridgeResponse::VideoExported {
            video_bytes,
            format,
            width,
            height,
            fps,
            frame_count,
            duration_seconds,
        } => {
            assert_eq!(format, "gif");
            assert_eq!(width, 128);
            assert_eq!(height, 72);
            assert_eq!(fps, 12.0);
            assert!(frame_count >= 2, "Should have rendered at least 2 frames");
            assert!(duration_seconds >= 0.25);
            assert!(
                video_bytes.starts_with(b"GIF89a") || video_bytes.starts_with(b"GIF87a"),
                "Exported GIF must have valid GIF header magic"
            );
        }
        other => panic!("Expected VideoExported for GIF, got {other:?}"),
    }

    // 3. Test ExportVideo with MP4 format
    let mp4_export_resp = instance.execute_command(StudioBridgeRequest::ExportVideo {
        format: Some(String::from("mp4")),
        width: Some(160),
        height: Some(90),
        fps: Some(12.0),
        preset: Some(String::from("solar_eclipse")),
        duration_seconds: Some(0.25),
        start_beat: None,
        end_beat: None,
        section_name: None,
    });

    match mp4_export_resp {
        StudioBridgeResponse::VideoExported {
            video_bytes,
            format,
            width,
            height,
            fps,
            frame_count,
            duration_seconds,
        } => {
            assert_eq!(format, "mp4");
            assert_eq!(width, 160);
            assert_eq!(height, 90);
            assert_eq!(fps, 12.0);
            assert!(frame_count >= 2, "Should have rendered at least 2 frames");
            assert!(duration_seconds >= 0.25);
            assert!(
                video_bytes.len() >= 32,
                "Exported MP4 must contain binary data"
            );
            // MP4 container has 'ftyp' in first 16 bytes
            let has_ftyp = video_bytes.windows(4).take(32).any(|w| w == b"ftyp");
            assert!(has_ftyp, "Exported MP4 must contain 'ftyp' box");
        }
        other => panic!("Expected VideoExported for MP4, got {other:?}"),
    }

    match std::fs::remove_dir_all(&storage_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", storage_dir.display()),
    }
}
