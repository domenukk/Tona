//! Audio (`WAV` 16/24/32f, `FLAC` 16/24, `Stems ZIP`, parallel stems) and video
//! (`MP4`, `WebM`, `GIF`) rendering helpers for `tona_studio_native` (`M41.10`).

use std::{collections::BTreeMap, fs, path::Path, sync::atomic::Ordering};

use tona_studio_core::StudioCore;
use tonalang::{
    ffi_offline_render::{
        OfflineRenderDefaults, OfflineRenderRequest, OfflineStemsStreamSpec, StemRenderMode,
        TempoMapWindowQuery, compute_shared_master_normalization_gain,
        compute_tempo_map_song_duration_seconds, encode_mastered_stereo_audio_full,
        encode_stem_with_shared_gain, prepare_offline_runtime_window,
        resolve_tempo_map_window_duration_seconds, try_render_offline_audio_window_compiled,
        try_render_offline_stems_single_pass_compiled,
    },
    lens::{extract_document_lens, extract_lane_source_from_main},
    runtime::{AudioRuntime, types::SampleBuffer},
    workspace::{
        TonaWorkspace,
        export_and_bundle::{
            AudioDitherMode, AudioExportFormat, AudioExportMasteringOptions,
            AudioNormalizationMode, apply_audio_export_normalization, build_stems_zip_archive,
        },
        lanes::{explode_into_lane_files, lane_file_path},
        render_workspace_stems_parallel,
    },
};
use tracing::warn;

use super::{
    ATOMIC_TMP_SEQ, DEFAULT_VIDEO_EXPORT_FPS, DEFAULT_VIDEO_EXPORT_HEIGHT,
    DEFAULT_VIDEO_EXPORT_WIDTH, MIN_EXPORT_DURATION_SECONDS, NativeExportOptions,
    PROJECT_SAMPLE_SUBDIRS, cleanup_staging_file, encode_stereo_pcm_to_wav16,
    resolve_native_export_source, resolve_scope_bounds, write_bytes_atomically,
};

const SUPPORTED_PROJECT_AUDIO_EXTENSIONS: &[&str] = &[
    "wav", "flac", "ogg", "mp3", "opus", "aiff", "aif", "m4a", "aac",
];
const MIN_DECODED_SAMPLE_RATE_HZ: f32 = 8_000.0;

pub(super) fn export_offline_mastered_audio(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    target_path: &Path,
    options: &NativeExportOptions,
    format: AudioExportFormat,
    bit_depth: u16,
) -> Result<(), String> {
    let code = resolve_native_export_source(studio_core);
    let lens = extract_document_lens(&code);
    let decoded_samples = collect_decoded_project_samples(project_root, Some(&code));
    let defaults = OfflineRenderDefaults {
        sample_rate: options.sample_rate as f32,
        bpm: studio_core.state().transport.bpm.max(20.0),
    };
    let (start_beat, end_beat, section_name) = resolve_scope_bounds(studio_core, &options.scope);
    let request = OfflineRenderRequest {
        duration_seconds: None,
        track_id: options.track_id.clone(),
        bit_depth: Some(bit_depth),
        sample_rate: Some(options.sample_rate),
        start_beat,
        end_beat,
        section_name,
    };
    let sample_keys: Vec<String> = decoded_samples.keys().cloned().collect();
    let compiled = crate::worker::missing_policy::compile_native_driver_source_with_samples(
        &code,
        project_root,
        &studio_core.state().workspace_files,
        &sample_keys,
    );
    let is_plain_wav = format == AudioExportFormat::Wav
        && options.dither == AudioDitherMode::Off
        && options.normalize == AudioNormalizationMode::Off;
    if !is_plain_wav && options.track_id.is_none() {
        let rendered = try_render_offline_stems_single_pass_compiled(
            &code,
            &lens,
            &decoded_samples,
            OfflineStemsStreamSpec {
                defaults,
                request: &request,
                track_ids: &[],
                stem_mode: StemRenderMode::PostBusIsolated,
                base_dir: project_root,
            },
            compiled,
        )?;
        let master_opts = AudioExportMasteringOptions {
            format,
            sample_rate: rendered.sample_rate,
            bit_depth,
            dither: options.dither,
            normalize: options.normalize,
        };
        let (encoded, _) = encode_mastered_stereo_audio_full(
            &rendered.master_left,
            &rendered.master_right,
            master_opts,
        )?;
        return write_bytes_atomically(target_path, &encoded);
    }
    let payload = try_render_offline_audio_window_compiled(
        &code,
        &lens,
        &decoded_samples,
        defaults,
        request,
        compiled,
    )?;
    if is_plain_wav {
        if payload.wav_bytes.is_empty() {
            return Err(String::from("Offline audio render produced 0 WAV bytes"));
        }
        return write_bytes_atomically(target_path, &payload.wav_bytes);
    }
    let master_opts = AudioExportMasteringOptions {
        format,
        sample_rate: payload.sample_rate,
        bit_depth,
        dither: options.dither,
        normalize: options.normalize,
    };
    let (encoded, _) =
        encode_mastered_stereo_audio_full(&payload.left, &payload.right, master_opts)?;
    write_bytes_atomically(target_path, &encoded)
}

pub(super) fn export_stems_zip_archive(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    target_path: &Path,
    options: &NativeExportOptions,
    stem_codec_hint: Option<&str>,
) -> Result<(), String> {
    let code = resolve_native_export_source(studio_core);
    let lens = extract_document_lens(&code);
    let decoded_samples = collect_decoded_project_samples(project_root, Some(&code));
    let stem_format = AudioExportFormat::from_slug(stem_codec_hint);
    let hint_bits: u16 = match stem_codec_hint.map(str::to_ascii_lowercase).as_deref() {
        Some("flac24" | "wav24") => 24,
        Some("wav32" | "wav32f") => 32,
        _ => 16,
    };
    let raw_bits = options.bit_depth.unwrap_or(hint_bits);
    let bit_depth = if stem_format == AudioExportFormat::Flac && raw_bits == 32 {
        24
    } else {
        raw_bits
    };
    let ext = stem_format.extension();
    let defaults = OfflineRenderDefaults {
        sample_rate: options.sample_rate as f32,
        bpm: studio_core.state().transport.bpm.max(20.0),
    };
    let (start_beat, end_beat, section_name) = resolve_scope_bounds(studio_core, &options.scope);

    let mut track_ids: Vec<String> = Vec::new();
    for inst in &lens.instruments {
        if !track_ids.iter().any(|t| t == &inst.instrument_id) {
            track_ids.push(inst.instrument_id.clone());
        }
    }

    let request = OfflineRenderRequest {
        duration_seconds: None,
        track_id: None,
        bit_depth: Some(bit_depth),
        sample_rate: Some(options.sample_rate),
        start_beat,
        end_beat,
        section_name,
    };
    let sample_keys: Vec<String> = decoded_samples.keys().cloned().collect();
    let compiled = crate::worker::missing_policy::compile_native_driver_source_with_samples(
        &code,
        project_root,
        &studio_core.state().workspace_files,
        &sample_keys,
    );
    let single_pass = try_render_offline_stems_single_pass_compiled(
        &code,
        &lens,
        &decoded_samples,
        OfflineStemsStreamSpec {
            defaults,
            request: &request,
            track_ids: &track_ids,
            stem_mode: StemRenderMode::PostBusIsolated,
            base_dir: project_root,
        },
        compiled,
    )?;

    let (_gain_db, shared_linear_gain) = compute_shared_master_normalization_gain(
        &single_pass.master_left,
        &single_pass.master_right,
        single_pass.sample_rate,
        options.normalize,
    );
    let stem_opts = AudioExportMasteringOptions {
        format: stem_format,
        sample_rate: single_pass.sample_rate,
        bit_depth,
        dither: options.dither,
        normalize: options.normalize,
    };
    let encode_stereo = |left: &[f32],
                         right: &[f32],
                         seed_offset: u64|
     -> Result<Vec<u8>, String> {
        if stem_format == AudioExportFormat::Wav
            && bit_depth == 16
            && options.dither == AudioDitherMode::Off
            && options.normalize == AudioNormalizationMode::Off
        {
            let bytes = encode_stereo_pcm_to_wav16(left, right, single_pass.sample_rate);
            if bytes.is_empty() {
                return Err(String::from("Offline stem render produced 0 WAV bytes"));
            }
            return Ok(bytes);
        }
        let (bytes, _) =
            encode_stem_with_shared_gain(left, right, shared_linear_gain, stem_opts, seed_offset)?;
        Ok(bytes)
    };

    let mut rendered: Vec<(String, Vec<u8>)> = Vec::with_capacity(single_pass.stems.len() + 1);
    rendered.push((
        format!("master.{ext}"),
        encode_stereo(&single_pass.master_left, &single_pass.master_right, 0)?,
    ));
    for (idx, (tid, left, right)) in single_pass.stems.iter().enumerate() {
        rendered.push((
            format!("{tid}.{ext}"),
            encode_stereo(left, right, (idx + 1) as u64)?,
        ));
    }
    let entry_refs: Vec<(&str, &[u8])> = rendered
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let zip_bytes = build_stems_zip_archive(&entry_refs)?;
    write_bytes_atomically(target_path, &zip_bytes)
}

pub(super) fn export_parallel_stems(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    target_path: &Path,
    options: &NativeExportOptions,
) -> Result<(), String> {
    let sample_rate = options.sample_rate;
    let bit_depth = options.bit_depth.unwrap_or(16);
    let ws = build_synced_export_workspace(studio_core);
    let duration_secs = estimate_export_duration_seconds(studio_core, project_root);
    let (stems, (master_l, master_r)) =
        render_workspace_stems_parallel(&ws, duration_secs, sample_rate as f32)?;

    let (_gain_db, shared_linear_gain) = compute_shared_master_normalization_gain(
        &master_l,
        &master_r,
        sample_rate,
        options.normalize,
    );
    let stem_opts = AudioExportMasteringOptions {
        format: AudioExportFormat::Wav,
        sample_rate,
        bit_depth,
        dither: options.dither,
        normalize: options.normalize,
    };
    let encode_one = |l: &[f32], r: &[f32], seed_offset: u64| -> Result<Vec<u8>, String> {
        if bit_depth == 16
            && options.dither == AudioDitherMode::Off
            && options.normalize == AudioNormalizationMode::Off
        {
            Ok(encode_stereo_pcm_to_wav16(l, r, sample_rate))
        } else {
            encode_stem_with_shared_gain(l, r, shared_linear_gain, stem_opts, seed_offset)
                .map(|(b, _)| b)
        }
    };

    let master_wav = encode_one(&master_l, &master_r, 0)?;
    let writes_to_wav_file = target_path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"));

    if writes_to_wav_file {
        write_bytes_atomically(target_path, &master_wav)?;
        let parent = target_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stem_prefix = target_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("stem");
        for (idx, (track_id, (left, right))) in stems.iter().enumerate() {
            let wav = encode_one(left, right, (idx + 1) as u64)?;
            let track_path = parent.join(format!("{stem_prefix}_{track_id}.wav"));
            write_bytes_atomically(&track_path, &wav)?;
        }
    } else {
        fs::create_dir_all(target_path).map_err(|err| {
            format!(
                "Failed to create stems output directory '{}': {err}",
                target_path.display()
            )
        })?;
        write_bytes_atomically(&target_path.join("master.wav"), &master_wav)?;
        for (idx, (track_id, (left, right))) in stems.iter().enumerate() {
            let wav = encode_one(left, right, (idx + 1) as u64)?;
            write_bytes_atomically(&target_path.join(format!("{track_id}.wav")), &wav)?;
        }
    }
    Ok(())
}

fn resolve_video_export_spec(graph: &tonalang::types::CompiledGraph) -> ((u32, u32), f32) {
    let mut width = DEFAULT_VIDEO_EXPORT_WIDTH;
    let mut height = DEFAULT_VIDEO_EXPORT_HEIGHT;
    let mut fps = DEFAULT_VIDEO_EXPORT_FPS;

    if let Some(video_node) = graph
        .nodes
        .values()
        .find(|n| n.module_type.eq_ignore_ascii_case("VideoOut"))
    {
        if let Some(serde_json::Value::String(res_str)) = video_node.params.get("resolution")
            && let Some((w_str, h_str)) = res_str.trim().split_once(['x', 'X'])
        {
            match (w_str.trim().parse::<u32>(), h_str.trim().parse::<u32>()) {
                (Ok(w), Ok(h)) => {
                    width = w;
                    height = h;
                }
                (Err(err), _) | (_, Err(err)) => {
                    tracing::debug!("Ignoring malformed VideoOut resolution '{res_str}': {err}");
                }
            }
        }
        if let Some(serde_json::Value::Number(num)) = video_node.params.get("width")
            && let Some(w) = num.as_f64().filter(|v| v.is_finite() && *v >= 2.0)
        {
            width = w.round() as u32;
        }
        if let Some(serde_json::Value::Number(num)) = video_node.params.get("height")
            && let Some(h) = num.as_f64().filter(|v| v.is_finite() && *v >= 2.0)
        {
            height = h.round() as u32;
        }
        if let Some(serde_json::Value::Number(num)) = video_node.params.get("fps")
            && let Some(f) = num.as_f64().filter(|v| v.is_finite() && *v >= 1.0)
        {
            fps = f as f32;
        }
    }

    let even_width = (width.clamp(16, 7680) & !1).max(2);
    let even_height = (height.clamp(16, 4320) & !1).max(2);
    let clamped_fps = fps.clamp(1.0, 240.0);
    ((even_width, even_height), clamped_fps)
}

fn mux_y4m_and_pcm_to_webm(
    y4m_path: &Path,
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    webm_path: &Path,
) -> Result<(), String> {
    let n = left.len().min(right.len());
    let pcm_path = webm_path.with_extension("vibe_pcm.f32le");
    let mut pcm_bytes = Vec::with_capacity(n * 8);
    for i in 0..n {
        let l = left[i].clamp(-1.0, 1.0);
        let r = right[i].clamp(-1.0, 1.0);
        pcm_bytes.extend_from_slice(&l.to_le_bytes());
        pcm_bytes.extend_from_slice(&r.to_le_bytes());
    }
    fs::write(&pcm_path, &pcm_bytes).map_err(|e| {
        format!(
            "Failed writing WebM staging PCM '{}': {e}",
            pcm_path.display()
        )
    })?;
    let sr_str = sample_rate.max(8_000).to_string();
    let y4m_s = y4m_path.to_string_lossy();
    let pcm_s = pcm_path.to_string_lossy();
    let webm_s = webm_path.to_string_lossy();
    let output_res = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-i",
            &y4m_s,
            "-f",
            "f32le",
            "-ar",
            &sr_str,
            "-ac",
            "2",
            "-i",
            &pcm_s,
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-row-mt",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "libopus",
            "-b:a",
            "192k",
            "-shortest",
            &webm_s,
        ])
        .stdin(std::process::Stdio::null())
        .output();
    cleanup_staging_file(&pcm_path);
    match output_res {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            Err(format!(
                "ffmpeg WebM mux exited with {}: {stderr}",
                out.status
            ))
        }
        Err(err) => Err(format!("Failed spawning ffmpeg for WebM mux: {err}")),
    }
}

fn render_offline_video_checked(
    runtime: &mut AudioRuntime,
    duration_secs: f64,
    staging_path: &Path,
    video_resolution: (u32, u32),
    video_fps: f32,
) -> Result<(Vec<f32>, Vec<f32>, u32), String> {
    #[cfg(feature = "video")]
    {
        runtime.render_offline_with_video(
            duration_secs as f32,
            staging_path,
            video_resolution,
            video_fps,
            None,
            false,
        )
    }
    #[cfg(not(feature = "video"))]
    {
        tracing::warn!(
            duration_secs,
            sample_rate = runtime.sample_rate,
            width = video_resolution.0,
            height = video_resolution.1,
            fps = video_fps,
            path = %staging_path.display(),
            "Offline GPU video export requested without `video` feature enabled"
        );
        Err(String::from(
            "Offline GPU video export requires compiling tona-studio-native with the `video` feature",
        ))
    }
}

pub(super) fn export_offline_video(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    target_path: &Path,
    ext: &str,
    options: &NativeExportOptions,
) -> Result<(), String> {
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| {
        format!(
            "Failed to create video export parent directory '{}': {err}",
            parent.display()
        )
    })?;

    let code = resolve_native_export_source(studio_core);
    let ws_files = &studio_core.state().workspace_files;
    let lens = tonalang::lens::extract_document_lens_arc_with_virtual_files(&code, ws_files);
    let ws_subdir = project_root
        .map(|root| root.join("workspace"))
        .filter(|p| p.is_dir());
    let compile_res = crate::worker::missing_policy::compile_native_driver_source(
        &code,
        ws_subdir.as_deref().or(project_root),
        ws_files,
    );
    let mut graph = compile_res
        .graph
        .ok_or_else(|| String::from("Failed to compile audio graph for video export"))?;

    let decoded_samples = collect_decoded_project_samples(project_root, Some(&code));
    let sample_rate = options.sample_rate.max(8_000);
    let mut runtime = AudioRuntime::new(sample_rate as f32);
    for (alias, sample_buf) in decoded_samples {
        if let Some(stem) = Path::new(&alias).file_stem().and_then(|s| s.to_str())
            && stem != alias
            && !runtime.sample_bank.contains_key(stem)
        {
            runtime
                .sample_bank
                .insert(String::from(stem), sample_buf.clone());
        }
        runtime.sample_bank.insert(alias, sample_buf);
    }

    let (start_beat_opt, end_beat_opt, section_name_opt) =
        resolve_scope_bounds(studio_core, &options.scope);
    let (resolved_start, resolved_end, raw_dur) = resolve_tempo_map_window_duration_seconds(
        &lens,
        Some(&graph),
        TempoMapWindowQuery {
            default_bpm: studio_core.state().transport.bpm.max(20.0),
            explicit_duration_secs: None,
            start_beat: start_beat_opt,
            end_beat: end_beat_opt,
            section_name: section_name_opt.as_deref(),
        },
    );
    let duration_secs = raw_dur.max(MIN_EXPORT_DURATION_SECONDS);
    let (mut video_resolution, mut video_fps) = resolve_video_export_spec(&graph);
    if let Some(w) = options.width {
        video_resolution.0 = (w.clamp(16, 7680) & !1).max(2);
    }
    if let Some(h) = options.height {
        video_resolution.1 = (h.clamp(16, 4320) & !1).max(2);
    }
    if let Some(f) = options.fps {
        video_fps = f.clamp(1.0, 240.0);
    }
    if let Some(preset_name) = options
        .preset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
    {
        for node in graph.nodes.values_mut() {
            if node.module_type.eq_ignore_ascii_case("VideoOut") {
                node.params.insert(
                    String::from("preset"),
                    serde_json::Value::String(String::from(preset_name)),
                );
            }
        }
    }

    tonalang::runtime::mixer_ext::load_graph_with_source_mix_extensions(
        &mut runtime,
        graph,
        &code,
        false,
    );
    if resolved_start > 1.0e-6 {
        let render_beats = (resolved_end - resolved_start).max(1.0);
        prepare_offline_runtime_window(&mut runtime, resolved_start, render_beats);
    }

    let pid = std::process::id();
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    if ext == "webm" {
        let y4m_staging = parent.join(format!(".tona_video_tmp_{pid}_{seq}.y4m"));
        let webm_staging = parent.join(format!(".tona_video_tmp_{pid}_{seq}.webm"));
        let render_res = render_offline_video_checked(
            &mut runtime,
            duration_secs,
            &y4m_staging,
            video_resolution,
            video_fps,
        );

        let (mut left, mut right, _frames) = match render_res {
            Ok(res) => res,
            Err(err) => {
                cleanup_staging_file(&y4m_staging);
                return Err(format!("WebM Y4M frame render failed: {err}"));
            }
        };
        if options.normalize != AudioNormalizationMode::Off {
            let _gain = apply_audio_export_normalization(
                &mut left,
                &mut right,
                sample_rate,
                options.normalize,
            );
        }
        let mux_res =
            mux_y4m_and_pcm_to_webm(&y4m_staging, &left, &right, sample_rate, &webm_staging);
        cleanup_staging_file(&y4m_staging);
        if let Err(err) = mux_res {
            cleanup_staging_file(&webm_staging);
            return Err(err);
        }
        if let Err(err) = fs::rename(&webm_staging, target_path) {
            cleanup_staging_file(&webm_staging);
            return Err(format!(
                "Failed to atomically rename WebM '{}' -> '{}': {err}",
                webm_staging.display(),
                target_path.display()
            ));
        }
        return Ok(());
    }

    let staging_path = parent.join(format!(".tona_video_tmp_{pid}_{seq}.{ext}"));
    let render_res = render_offline_video_checked(
        &mut runtime,
        duration_secs,
        &staging_path,
        video_resolution,
        video_fps,
    );

    if let Err(err) = render_res {
        cleanup_staging_file(&staging_path);
        return Err(format!("Video export render failed: {err}"));
    }

    if let Err(err) = fs::rename(&staging_path, target_path) {
        cleanup_staging_file(&staging_path);
        return Err(format!(
            "Failed to atomically rename video '{}' -> '{}': {err}",
            staging_path.display(),
            target_path.display()
        ));
    }
    Ok(())
}

/// Builds a [`TonaWorkspace`] synced with `studio_core.state().code_text` and multi-file entries.
#[must_use]
pub fn build_synced_export_workspace(studio_core: &StudioCore) -> TonaWorkspace {
    let recomposed = resolve_native_export_source(studio_core);
    let code = recomposed.as_str();
    let mut ws = match explode_into_lane_files(code) {
        Ok(lane_ws) => lane_ws.to_tona_workspace(),
        Err(err) => {
            tracing::debug!("Falling back to bare-source export workspace ({err})");
            let lens = extract_document_lens(code);
            let mut track_files = BTreeMap::new();
            for inst in &lens.instruments {
                let path = lane_file_path(&inst.instrument_id);
                let lane_src = extract_lane_source_from_main(&path, code);
                track_files.insert(path, lane_src);
            }
            TonaWorkspace::from_bare_sources(String::from(code), track_files)
        }
    };
    ws.manifest.metadata.bpm = studio_core.state().transport.bpm.max(20.0);
    for track in &studio_core.state().tracks {
        if let Some(entry) = ws.manifest.find_track_mut(&track.name) {
            entry.is_muted = track.muted;
            entry.is_soloed = track.soloed;
            entry.is_armed = track.armed;
        }
    }
    ws
}

fn estimate_export_duration_seconds(studio_core: &StudioCore, project_root: Option<&Path>) -> f64 {
    let code = resolve_native_export_source(studio_core);
    let bpm = studio_core.state().transport.bpm.max(20.0);
    let ws_subdir = project_root
        .map(|root| root.join("workspace"))
        .filter(|p| p.is_dir());
    let compiled = crate::worker::missing_policy::compile_native_driver_source(
        &code,
        ws_subdir.as_deref().or(project_root),
        &studio_core.state().workspace_files,
    );
    if let Some(ref graph) = compiled.graph {
        return compute_tempo_map_song_duration_seconds(&code, graph, bpm)
            .max(MIN_EXPORT_DURATION_SECONDS);
    }
    ((4.0 / bpm) * 60.0).max(MIN_EXPORT_DURATION_SECONDS)
}

fn is_supported_project_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            SUPPORTED_PROJECT_AUDIO_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

fn format_project_relative_key(path: &Path, project_root: &Path) -> String {
    path.strip_prefix(project_root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn source_references_audio_asset(source_lower: &str, rel_key: &str, path: &Path) -> bool {
    if source_lower.contains(&rel_key.to_ascii_lowercase()) {
        return true;
    }
    if let Some(file_name) = path.file_name().and_then(|s| s.to_str())
        && source_lower.contains(&file_name.to_ascii_lowercase())
    {
        return true;
    }
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        && !stem.is_empty()
        && source_lower.contains(&stem.to_ascii_lowercase())
    {
        return true;
    }
    false
}

fn decode_audio_file_to_sample_buffer(path: &Path) -> Result<SampleBuffer, String> {
    let path_str = path.to_str().ok_or_else(|| {
        format!(
            "Audio asset path contains non-UTF-8 bytes: {}",
            path.display()
        )
    })?;
    let reader = audio_engine::io::AudioFileReader::open(path_str)
        .map_err(|err| format!("Failed to decode audio asset '{}': {err}", path.display()))?;
    let sample_rate = (reader.sample_rate as f32).max(MIN_DECODED_SAMPLE_RATE_HZ);
    let channels = usize::from(reader.channels).max(1);
    let slices: Vec<(f32, f32)> = reader
        .slices
        .iter()
        .map(|s| {
            (
                s.start_sample as f32,
                s.start_sample.saturating_add(s.length) as f32,
            )
        })
        .collect();
    let data = reader.into_samples();
    Ok(SampleBuffer {
        data,
        sample_rate,
        channels,
        slices,
    })
}

fn visit_project_audio_files_recursive(dir: &Path, visit: &mut impl FnMut(&Path)) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::debug!(
                "Skipping unreadable sample directory '{}': {err}",
                dir.display()
            );
            return;
        }
    };
    for entry_res in entries {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(err) => {
                warn!(
                    "Skipping unreadable directory entry in '{}': {err}",
                    dir.display()
                );
                continue;
            }
        };
        let path = entry.path();
        if path.is_dir() {
            visit_project_audio_files_recursive(&path, visit);
        } else if is_supported_project_audio_path(&path) {
            visit(&path);
        }
    }
}

/// Reads raw audio asset bytes under [`PROJECT_SAMPLE_SUBDIRS`] without decoding PCM (for `.tona`
/// V3 bundles and project-tree exports).
pub(super) fn collect_raw_project_samples(
    project_root: Option<&Path>,
) -> BTreeMap<String, Vec<u8>> {
    let mut raw_map = BTreeMap::new();
    let Some(root) = project_root else {
        return raw_map;
    };
    for rel_dir in PROJECT_SAMPLE_SUBDIRS {
        visit_project_audio_files_recursive(&root.join(rel_dir), &mut |path| {
            let rel_key = format_project_relative_key(path, root);
            match fs::read(path) {
                Ok(bytes) => {
                    raw_map.insert(rel_key, bytes);
                }
                Err(err) => {
                    warn!("Failed to read audio asset {}: {err}", path.display());
                }
            }
        });
    }
    raw_map
}

/// Decodes project audio assets (`.wav`, `.flac`, `.ogg`, `.mp3`, `.opus`, `.aiff`, `.aif`,
/// `.m4a`, `.aac`) directly via [`audio_engine::io::AudioFileReader::open`], skipping raw-byte
/// retention and skipping assets unreferenced by `source_filter` (unless external `use` imports
/// are present).
pub(super) fn collect_decoded_project_samples(
    project_root: Option<&Path>,
    source_filter: Option<&str>,
) -> BTreeMap<String, SampleBuffer> {
    let mut decoded_map = BTreeMap::new();
    let Some(root) = project_root else {
        return decoded_map;
    };
    let active_filter = source_filter
        .map(str::to_ascii_lowercase)
        .filter(|src| !src.contains("use "));
    for rel_dir in PROJECT_SAMPLE_SUBDIRS {
        visit_project_audio_files_recursive(&root.join(rel_dir), &mut |path| {
            let rel_key = format_project_relative_key(path, root);
            if let Some(ref src_lower) = active_filter
                && !source_references_audio_asset(src_lower, &rel_key, path)
            {
                return;
            }
            match decode_audio_file_to_sample_buffer(path) {
                Ok(buf) => {
                    decoded_map.insert(rel_key, buf);
                }
                Err(err) => {
                    warn!("Skipping undecodable audio asset {}: {err}", path.display());
                }
            }
        });
    }
    decoded_map
}
