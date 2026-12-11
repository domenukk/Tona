//! Video export and live video stage frame rendering FFI integration.

use crate::ffi::{StudioBridgeResponse, StudioInnerState};
pub use crate::workspace::export_and_bundle::{
    compute_full_song_video_duration_seconds, resolve_scoped_video_export_window,
};

/// Parameters controlling native MP4 and animated `GIF89a` export (`M40.4`).
#[derive(Debug, Clone, Default)]
pub(crate) struct VideoExportParams {
    pub format: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f32>,
    pub preset: Option<String>,
    pub duration_seconds: Option<f64>,
    pub start_beat: Option<f64>,
    pub end_beat: Option<f64>,
    pub section_name: Option<String>,
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
fn resolve_explicit_video_preset(preset_opt: Option<&str>) -> Option<tona_video::VideoPreset> {
    let name = preset_opt.map(str::trim).filter(|s| !s.is_empty())?;
    if name.eq_ignore_ascii_case("from_script") || name.eq_ignore_ascii_case("auto") {
        return None;
    }
    match tona_video::VideoPreset::from_name(name) {
        Ok(preset) => Some(preset),
        Err(err) => {
            tracing::warn!(preset = %name, error = %err, "Unknown video preset; using script VideoOut scene");
            None
        }
    }
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
fn resolve_video_preset(preset_opt: Option<&str>) -> tona_video::VideoPreset {
    resolve_explicit_video_preset(preset_opt).unwrap_or(tona_video::VideoPreset::CyberpunkSpectrum)
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
pub(crate) fn handle_export_video(
    state: &StudioInnerState,
    params: VideoExportParams,
) -> StudioBridgeResponse {
    let format = params
        .format
        .unwrap_or_else(|| String::from("mp4"))
        .to_ascii_lowercase();
    let ext = if format == "gif" { "gif" } else { "mp4" };
    let width = (params.width.unwrap_or(1280).clamp(16, 3840) & !1).max(2);
    let height = (params.height.unwrap_or(720).clamp(16, 2160) & !1).max(2);
    let fps = params.fps.unwrap_or(30.0).clamp(1.0, 120.0);

    let preset_override = resolve_explicit_video_preset(params.preset.as_deref());

    let temp_dir = std::env::temp_dir();
    let random_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(12345, |d| d.as_nanos());
    let temp_path = temp_dir.join(format!("tona_export_{random_id}.{ext}"));

    let mut effective_ws_files = state.workspace_files.clone();
    for (track_id, src) in &state.workspace.track_sources {
        let rel = if track_id.starts_with("tracks/") {
            track_id.clone()
        } else {
            format!("tracks/{track_id}.tona")
        };
        let alt_vs = format!("tracks/{track_id}.vs");
        if !effective_ws_files.contains_key(&rel) && !effective_ws_files.contains_key(&alt_vs) {
            effective_ws_files.insert(rel, src.clone());
        }
    }
    let effective_source = crate::ffi_offline_render::recompose_workspace_source_for_export(
        &state.source,
        &effective_ws_files,
    );
    let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    let compile_res = crate::evaluator::bounce::compile_source_with_sample_keys(
        &effective_source,
        Some(&state.storage_dir),
        &sample_keys,
    );
    let Some(graph) = compile_res
        .graph
        .or_else(|| crate::compile_with_base_dir(&effective_source, &state.storage_dir).graph)
        .or_else(|| state.workspace.compile_full_workspace().graph)
        .or_else(|| state.runtime.current_graph.clone())
    else {
        return StudioBridgeResponse::Error {
            message: String::from("Failed to compile audio graph for video export"),
        };
    };

    let (start_beat, duration_secs) = resolve_scoped_video_export_window(
        &effective_source,
        &graph,
        params.duration_seconds,
        params.start_beat,
        params.end_beat,
        params.section_name.as_deref(),
    );

    let effective_bpm = if graph.bpm.is_finite() && graph.bpm > 0.0 {
        graph.bpm.max(20.0)
    } else {
        120.0
    };
    let tempo_map =
        crate::ffi_offline_render::build_tempo_map_with_fallback_bpm(Some(&graph), effective_bpm);
    let end_beat = tempo_map.beat_after_duration_secs(start_beat, duration_secs);
    let render_beats = (end_beat - start_beat)
        .max(duration_secs * (effective_bpm / 60.0))
        .max(1.0);

    let mut runtime = crate::runtime::AudioRuntime::new(state.runtime.sample_rate);
    runtime.sample_bank.clone_from(&state.runtime.sample_bank);
    runtime.load_graph(graph, false);
    crate::ffi_offline_render::prepare_offline_runtime_window(
        &mut runtime,
        start_beat,
        render_beats,
    );

    let result = runtime.render_offline_with_video(
        duration_secs as f32,
        &temp_path,
        (width, height),
        fps,
        preset_override,
        false,
    );

    match result {
        Ok((_l, _r, frame_count)) => match std::fs::read(&temp_path) {
            Ok(bytes) => {
                if let Err(err) = std::fs::remove_file(&temp_path) {
                    tracing::warn!(error = %err, path = %temp_path.display(), "Failed to remove temporary video export file");
                }
                StudioBridgeResponse::VideoExported {
                    video_bytes: bytes,
                    format: String::from(ext),
                    width,
                    height,
                    fps,
                    frame_count: frame_count as usize,
                    duration_seconds: duration_secs,
                }
            }
            Err(read_err) => {
                if let Err(err) = std::fs::remove_file(&temp_path) {
                    tracing::warn!(error = %err, path = %temp_path.display(), "Failed to remove temporary video export file after read failure");
                }
                StudioBridgeResponse::Error {
                    message: format!("Failed to read exported video file: {read_err}"),
                }
            }
        },
        Err(render_err) => {
            if let Err(err) = std::fs::remove_file(&temp_path)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(error = %err, path = %temp_path.display(), "Failed to remove temporary video export file after render failure");
            }
            StudioBridgeResponse::Error {
                message: format!("Video rendering failed: {render_err}"),
            }
        }
    }
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
pub(crate) fn handle_render_video_stage_frame(
    state: &mut StudioInnerState,
    width_opt: Option<u32>,
    height_opt: Option<u32>,
    preset_opt: Option<String>,
    shader_params_opt: Option<Vec<f32>>,
) -> StudioBridgeResponse {
    use audio_engine::modules::video_out::{
        VISUAL_SCOPE_SAMPLES, VISUAL_SHADER_PARAMS, VISUAL_SPECTRUM_BINS, VideoOutNode,
        VisualFrameUniforms,
    };

    let width = (width_opt.unwrap_or(320).clamp(16, 1920) & !1).max(2);
    let height = (height_opt.unwrap_or(180).clamp(16, 1080) & !1).max(2);
    let preset = resolve_video_preset(preset_opt.as_deref());

    // 1. Persisted GPU Video Renderer: reuse state.live_gpu_renderer to avoid catastrophic 10-Hz Vulkan recreation.
    let need_new_renderer = match &state.live_gpu_renderer {
        Some(r) => {
            r.config().width != width || r.config().height != height || r.config().preset != preset
        }
        None => true,
    };

    if need_new_renderer {
        let render_config = tona_video::VideoRenderConfig {
            width,
            height,
            fps: 30.0,
            preset,
        };
        match tona_video::GpuVideoRenderer::new(render_config) {
            Ok(r) => state.live_gpu_renderer = Some(r),
            Err(err) => {
                return StudioBridgeResponse::Error {
                    message: format!("Failed to initialize GPU video renderer: {err}"),
                };
            }
        }
    }

    let Some(gpu_renderer) = state.live_gpu_renderer.as_mut() else {
        return StudioBridgeResponse::Error {
            message: String::from("GPU video renderer is unavailable"),
        };
    };

    // 2. Obtain VisualFrameUniforms from audio engine's VideoOutNode if present; otherwise fallback to telemetry.
    let mut uniforms = VisualFrameUniforms::default();
    let mut found_video_node = false;
    let mut video_node_id = None;

    for (&nid, &did) in &state.runtime.context.state.node_id_to_dense {
        if let Some(Some(node)) = state.runtime.context.state.nodes.get(did)
            && let Some(video_node) = node.as_any().downcast_ref::<VideoOutNode>()
        {
            uniforms = *video_node.last_frame();
            found_video_node = true;
            video_node_id = Some(nid);
            break;
        }
    }

    let is_legacy_ui_pair = shader_params_opt.as_ref().is_some_and(|params| {
        params.len() <= 2
            || (params.len() == VISUAL_SHADER_PARAMS
                && params[2..13].iter().all(|&v| (v - 0.5).abs() < 1e-6)
                && params[14..].iter().all(|&v| (v - 0.5).abs() < 1e-6))
    });

    // Forward any user slider parameters to the in-graph VideoOutNode
    if let (Some(nid), Some(params)) = (video_node_id, &shader_params_opt) {
        const PARAM_NAMES: [&str; 20] = [
            "bloom",
            "kaleidoscope",
            "reactivity",
            "camera_shake",
            "zoom",
            "rotation",
            "spectrum_mode",
            "scope_mode",
            "color_theme",
            "hue_shift",
            "aberration",
            "vignette",
            "mirror_mode",
            "speed",
            "contrast",
            "strobe",
            "morph",
            "target_scene",
            "scene_mix",
            "transition_mode",
        ];
        let sender = state.runtime.context.command_sender();
        let send_video_param = |name: &'static str, val: f32| {
            if let Err(err) = sender.send(audio_engine::commands::AudioCommand::UpdateParam(
                nid,
                alloc::borrow::Cow::Borrowed(name),
                val,
            )) {
                tracing::debug!(
                    param = name,
                    error = ?err,
                    "Failed to enqueue VideoOutNode UpdateParam"
                );
            }
        };
        if is_legacy_ui_pair {
            if let Some(&bloom_ui) = params.first() {
                send_video_param("bloom", (bloom_ui * 1.6).clamp(0.0, 2.0));
            }
            if let Some(&strobe_ui) = params.get(1) {
                send_video_param("strobe", strobe_ui.clamp(0.0, 1.0));
            }
            if let Some(&morph_ui) = params.get(13)
                && (morph_ui - 0.5).abs() > 1e-3
            {
                send_video_param("morph", morph_ui.clamp(0.0, 1.0));
            }
        } else {
            for (idx, &param_name) in PARAM_NAMES.iter().enumerate() {
                if let Some(&val) = params.get(idx) {
                    send_video_param(param_name, val);
                }
            }
        }
        let rx = sender.receiver();
        state.runtime.context.state.process_incoming_commands(&rx);
    }

    if !found_video_node {
        uniforms.shader_params = [
            0.85, // [0] bloom
            1.00, // [1] kaleidoscope
            1.15, // [2] reactivity
            0.10, // [3] camera_shake
            1.00, // [4] zoom
            0.00, // [5] rotation
            0.00, // [6] spectrum_mode
            0.00, // [7] scope_mode
            0.00, // [8] color_theme
            0.00, // [9] hue_shift
            0.18, // [10] aberration
            0.40, // [11] vignette
            0.00, // [12] mirror_mode
            1.00, // [13] speed
            1.08, // [14] contrast
            0.00, // [15] strobe
            0.25, // [16] morph
            -1.0, // [17] target_scene
            0.00, // [18] scene_mix
            0.00, // [19] transition_mode
        ];
        let telemetry = state
            .runtime
            .capture_telemetry_frame(&state.last_left, &state.last_right);
        uniforms.master_rms = [telemetry.rms_l, telemetry.rms_r];
        uniforms.master_peak = [telemetry.peak_l, telemetry.peak_r];
        uniforms.stereo_correlation = telemetry.phase_correlation;

        for (bin_idx, &val) in telemetry
            .spectrum_bins
            .iter()
            .take(VISUAL_SPECTRUM_BINS)
            .enumerate()
        {
            uniforms.spectrum_bins[bin_idx] = ((val + 85.0) / 85.0).clamp(0.0, 1.0);
        }

        let scope_frames = state
            .runtime
            .scope_buffer_l
            .len()
            .min(state.runtime.scope_buffer_r.len())
            .min(VISUAL_SCOPE_SAMPLES);
        for i in 0..scope_frames {
            uniforms.scope_xy[i] = [
                state.runtime.scope_buffer_l[i],
                state.runtime.scope_buffer_r[i],
            ];
        }
    }

    // 3. Apply explicit shader parameters onto uniforms without clobbering canonical slots
    if let Some(params) = &shader_params_opt {
        if is_legacy_ui_pair {
            if let Some(&bloom_ui) = params.first() {
                uniforms.shader_params[0] = (bloom_ui * 1.6).clamp(0.0, 2.0);
            }
            if let Some(&strobe_ui) = params.get(1) {
                uniforms.shader_params[15] = strobe_ui.clamp(0.0, 1.0);
            }
            if let Some(&morph_ui) = params.get(13)
                && (morph_ui - 0.5).abs() > 1e-3
            {
                uniforms.shader_params[16] = morph_ui.clamp(0.0, 1.0);
            }
        } else {
            for (i, &val) in params.iter().take(VISUAL_SHADER_PARAMS).enumerate() {
                uniforms.shader_params[i] = val;
            }
        }
    }

    uniforms.resolution = [width, height];
    uniforms.fps = 30.0;
    uniforms.palette_id = preset.preset_id();
    uniforms.bpm = state.runtime.bpm as f32;
    uniforms.beat_position = state.runtime.current_beat as f32;
    let safe_bpm = state.runtime.bpm.max(20.0);
    uniforms.time_seconds = (state.runtime.current_beat / safe_bpm * 60.0) as f32;
    uniforms.frame_index = state.video_dispatch_count as u32;

    let mut frame_buf = tona_video::RenderedVideoFrame::new(width, height);
    if let Err(err) = gpu_renderer.render_frame_rgba_into(&uniforms, &mut frame_buf) {
        return StudioBridgeResponse::Error {
            message: format!("Failed to render GPU video frame: {err}"),
        };
    }

    state.video_subsystem_enabled = true;
    state.video_dispatch_count = state.video_dispatch_count.saturating_add(1);

    StudioBridgeResponse::VideoStageFrameRendered {
        width,
        height,
        rgba_bytes: frame_buf.rgba8,
        frame_index: state.video_dispatch_count,
        preset: String::from(preset.as_str()),
    }
}

#[cfg(any(not(feature = "video"), target_arch = "wasm32"))]
pub(crate) fn handle_export_video(
    _state: &StudioInnerState,
    params: VideoExportParams,
) -> StudioBridgeResponse {
    tracing::debug!(
        format = ?params.format,
        width = ?params.width,
        height = ?params.height,
        fps = ?params.fps,
        preset = ?params.preset,
        duration_seconds = ?params.duration_seconds,
        start_beat = ?params.start_beat,
        end_beat = ?params.end_beat,
        section_name = ?params.section_name,
        "Rejected video export request: built without native `video` feature"
    );
    StudioBridgeResponse::Error {
        message: String::from("Video export requires native target with the `video` feature"),
    }
}

#[cfg(any(not(feature = "video"), target_arch = "wasm32"))]
pub(crate) fn handle_render_video_stage_frame(
    _state: &mut StudioInnerState,
    _width_opt: Option<u32>,
    _height_opt: Option<u32>,
    _preset_opt: Option<String>,
    _shader_params_opt: Option<Vec<f32>>,
) -> StudioBridgeResponse {
    StudioBridgeResponse::Error {
        message: String::from(
            "Video stage frame rendering requires native target with the `video` feature",
        ),
    }
}

#[cfg(all(test, feature = "video", not(target_arch = "wasm32")))]
mod tests {
    use crate::ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance};

    #[test]
    fn test_video_stage_shader_params_mapping_and_custom_sample_export() {
        let dir =
            std::env::temp_dir().join(format!("tona_ffi_video_unit_test_{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("remove stale ffi_video test dir");
        }
        let inst = TonaNativeStudioInstance::new(44_100.0, dir.clone()).expect("studio");

        let (wav_bytes, _) = audio_engine::engine::input_capture::encode_wav_bytes(
            &vec![0.5_f32; 8820],
            2,
            44_100,
            audio_engine::engine::input_capture::WavEncodingFormat::Pcm16,
        );
        let load_wav = inst.execute_command(StudioBridgeRequest::LoadCustomSampleWav {
            sample_name: String::from("custom_vid_tone.wav"),
            wav_bytes,
        });
        assert!(matches!(
            load_wav,
            StudioBridgeResponse::WaveformPyramidReady { .. }
        ));

        let load_script = inst.execute_command(StudioBridgeRequest::LoadScript {
            code: String::from(
                r#"bpm: 120
let smp = Sample("@user/custom_vid_tone.wav")
smp > out
#main 1.bars { smp[x _ x _] }
"#,
            ),
            quantized: false,
        });
        assert!(matches!(
            load_script,
            StudioBridgeResponse::DocumentUpdated { .. }
        ));

        let mut params_a = vec![0.0_f32; 20];
        params_a[0] = 0.8; // bloom
        params_a[1] = 1.0; // kaleidoscope
        params_a[13] = 1.0; // speed
        params_a[15] = 0.0; // strobe
        params_a[16] = 0.1; // morph
        params_a[17] = -1.0; // target_scene

        let mut params_b = params_a.clone();
        params_b[1] = 8.0; // kaleidoscope should not clobber strobe [15]
        params_b[16] = 0.9; // morph should not be clobbered by speed [13]

        let StudioBridgeResponse::VideoStageFrameRendered {
            rgba_bytes: rgba_a, ..
        } = inst.execute_command(StudioBridgeRequest::RenderVideoStageFrame {
            width: Some(64),
            height: Some(36),
            preset: Some(String::from("cyberpunk_spectrum")),
            shader_params: Some(params_a),
        })
        else {
            panic!("Expected VideoStageFrameRendered A");
        };
        let StudioBridgeResponse::VideoStageFrameRendered {
            rgba_bytes: rgba_b, ..
        } = inst.execute_command(StudioBridgeRequest::RenderVideoStageFrame {
            width: Some(64),
            height: Some(36),
            preset: Some(String::from("cyberpunk_spectrum")),
            shader_params: Some(params_b),
        })
        else {
            panic!("Expected VideoStageFrameRendered B");
        };
        assert_ne!(rgba_a, rgba_b);

        let export_resp = inst.execute_command(StudioBridgeRequest::ExportVideo {
            format: Some(String::from("gif")),
            width: Some(64),
            height: Some(36),
            fps: Some(10.0),
            preset: Some(String::from("cyberpunk_spectrum")),
            duration_seconds: Some(0.2),
            start_beat: None,
            end_beat: None,
            section_name: None,
        });
        assert!(matches!(
            export_resp,
            StudioBridgeResponse::VideoExported { ref video_bytes, .. } if video_bytes.starts_with(b"GIF89a")
        ));

        std::fs::remove_dir_all(&dir).expect("cleanup ffi_video test dir");
    }
}
