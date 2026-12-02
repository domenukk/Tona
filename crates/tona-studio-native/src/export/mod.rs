//! Native offline file export, shortcut persistence, and staged diff application (`M25.3`, `M41.10`).
//!
//! Supports WAV (`16`/`24`/`32f`), FLAC (`16`/`24`), mix-preserving stems ZIP & parallel stems,
//! MIDI, Ableton `.als`, `.vibe` V3 bundle, `.vs`, and `MP4`/`WebM`/`GIF` video export,
//! atomic sibling-file persistence, shortcut keymap updates, and Co-Producer diff application.

mod audio_and_video;

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub use audio_and_video::build_synced_export_workspace;
use audio_and_video::{
    collect_raw_project_samples, export_offline_mastered_audio, export_offline_video,
    export_parallel_stems, export_stems_zip_archive,
};
use audio_engine::realtime::STANDARD_SAMPLE_RATES;
use tona_studio_core::StudioCore;
pub use tona_studio_core::{
    apply_shortcut_binding_json, apply_unified_diff_to_source, resolve_accepted_diff_source,
};
use tona_studio_protocol::server::{DiagnosticItem, DiagnosticSeverity};
use tonalang::{
    ffi_offline_render::recompose_workspace_source_for_export,
    workspace::{
        export_and_bundle::{AudioDitherMode, AudioExportFormat, AudioNormalizationMode},
        export_workspace_to_ableton_als_bytes, export_workspace_to_midi_smf,
        tona_bundle_v3::SeekableTonaBundle,
    },
};
use tracing::{debug, warn};

/// Maximum valid header tempo in BPM for export diagnostic checks.
const MAX_VALID_BPM: f64 = 999.0;

/// Monotonic counter ensuring concurrent atomic writes in the same directory never collide.
pub(super) static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Canonical export formats supported natively by `tona_studio_native`.
pub const SUPPORTED_EXPORT_FORMATS: [&str; 25] = [
    "wav",
    "wav16",
    "wav24",
    "wav32",
    "wav32f",
    "flac",
    "flac16",
    "flac24",
    "stems",
    "stem",
    "stems_zip",
    "zip",
    "tona",
    "vs",
    "mid",
    "midi",
    "als",
    "tona_v3",
    "tonav3",
    "vibe",
    "vibe_v3",
    "vibev3",
    "mp4",
    "webm",
    "gif",
];

/// Timeline scope exported by Native Desktop (`M41.10`).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum NativeExportScope {
    #[default]
    FullSong,
    ActiveLoop,
    BeatRange {
        start_beat: f64,
        end_beat: f64,
    },
    Section(String),
}

/// Complete Native Desktop export configuration honoring `ExportStudioModal` settings (`M41.10`).
#[derive(Debug, Clone, PartialEq)]
pub struct NativeExportOptions {
    pub format: String,
    pub sample_rate: u32,
    pub bit_depth: Option<u16>,
    pub dither: AudioDitherMode,
    pub normalize: AudioNormalizationMode,
    pub scope: NativeExportScope,
    pub track_id: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f32>,
    pub preset: Option<String>,
}

impl Default for NativeExportOptions {
    fn default() -> Self {
        Self {
            format: String::from("wav"),
            sample_rate: 48_000,
            bit_depth: None,
            dither: AudioDitherMode::Off,
            normalize: AudioNormalizationMode::Off,
            scope: NativeExportScope::FullSong,
            track_id: None,
            width: None,
            height: None,
            fps: None,
            preset: None,
        }
    }
}

pub(super) const PROJECT_SAMPLE_SUBDIRS: [&str; 5] = [
    "samples",
    "workspace/samples",
    ".tona/samples",
    "audio",
    "workspace/audio",
];
pub(super) const DEFAULT_VIDEO_EXPORT_WIDTH: u32 = 640;
pub(super) const DEFAULT_VIDEO_EXPORT_HEIGHT: u32 = 360;
pub(super) const DEFAULT_VIDEO_EXPORT_FPS: f32 = 30.0;
pub(super) const MIN_EXPORT_DURATION_SECONDS: f64 = 0.5;

/// Normalizes an export format specifier (supporting `"stem:<track_id>"` prefixes and `;k=v` options).
#[must_use]
pub fn normalize_export_format(format: &str) -> (String, Option<String>) {
    let head = format
        .split([';', '?'])
        .next()
        .unwrap_or(format)
        .trim()
        .trim_start_matches('.');
    if let Some((prefix, track_raw)) = head.split_once(':') {
        let norm_prefix = prefix.trim().to_ascii_lowercase();
        let track = track_raw.trim();
        let track_opt = (!track.is_empty()).then(|| String::from(track));
        if norm_prefix == "video" {
            return (String::from("mp4"), track_opt);
        }
        return (norm_prefix, track_opt);
    }
    let lowered = head.to_ascii_lowercase();
    if lowered == "video" {
        (String::from("mp4"), None)
    } else {
        (lowered, None)
    }
}

fn parse_opt_f64_logged(raw: &str, key: &str) -> Option<f64> {
    match raw.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        Ok(v) => {
            debug!("Ignoring non-finite export option '{key}={v}'");
            None
        }
        Err(err) => {
            debug!("Ignoring invalid numeric export option '{key}={raw}': {err}");
            None
        }
    }
}

fn parse_opt_u32_logged(raw: &str, key: &str) -> Option<u32> {
    match raw.parse::<u32>() {
        Ok(v) => Some(v),
        Err(err) => {
            debug!("Ignoring invalid integer export option '{key}={raw}': {err}");
            None
        }
    }
}

fn resolve_active_track_name(
    studio_core: &StudioCore,
    raw_track: Option<String>,
) -> Option<String> {
    if raw_track
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("active") || t.eq_ignore_ascii_case("selected"))
    {
        studio_core.state().active_track.and_then(|active_id| {
            studio_core
                .state()
                .tracks
                .iter()
                .find(|t| t.id == active_id && !t.name.eq_ignore_ascii_case("master"))
                .map(|t| t.name.clone())
        })
    } else {
        raw_track
    }
}

fn parse_options_from_format_spec(
    raw_format: &str,
    sample_rate: u32,
    studio_core: &StudioCore,
) -> NativeExportOptions {
    let (norm_fmt, prefix_track) = normalize_export_format(raw_format);
    let mut opts = NativeExportOptions {
        format: norm_fmt,
        sample_rate,
        track_id: prefix_track,
        ..NativeExportOptions::default()
    };
    let tail = raw_format
        .split_once([';', '?'])
        .map_or("", |(_, rest)| rest);
    let mut range_start: Option<f64> = None;
    let mut range_end: Option<f64> = None;
    for pair in tail
        .split([';', '&'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some((raw_k, raw_v)) = pair.split_once('=') else {
            continue;
        };
        let key = raw_k.trim().to_ascii_lowercase();
        let val = raw_v.trim();
        match key.as_str() {
            "bit_depth" | "bits" => match val.trim_end_matches('f').parse::<u16>() {
                Ok(b) => opts.bit_depth = Some(b),
                Err(err) => debug!("Ignoring invalid bit_depth '{val}': {err}"),
            },
            "dither" | "dither_mode" => opts.dither = AudioDitherMode::from_slug(Some(val)),
            "normalize" | "normalize_mode" | "mode" => {
                opts.normalize = AudioNormalizationMode::from_slug(Some(val));
            }
            "track" | "track_id" | "stem"
                if !val.is_empty() && !val.eq_ignore_ascii_case("master") =>
            {
                opts.track_id = Some(String::from(val));
            }
            "scope" => {
                let low = val.to_ascii_lowercase();
                if low == "loop" || low == "active_loop" {
                    opts.scope = NativeExportScope::ActiveLoop;
                } else if let Some(sec) = val
                    .strip_prefix("section:")
                    .or_else(|| val.strip_prefix('#'))
                {
                    if !sec.trim().is_empty() {
                        opts.scope = NativeExportScope::Section(String::from(sec.trim()));
                    }
                } else if let Some((s_str, e_str)) = val.split_once("..") {
                    if let (Some(sb), Some(eb)) = (
                        parse_opt_f64_logged(s_str.trim(), "scope.start"),
                        parse_opt_f64_logged(e_str.trim(), "scope.end"),
                    ) && eb > sb
                    {
                        opts.scope = NativeExportScope::BeatRange {
                            start_beat: sb.max(0.0),
                            end_beat: eb,
                        };
                    }
                } else if matches!(low.as_str(), "selected" | "active" | "track" | "stem") {
                    if opts.track_id.is_none() {
                        opts.track_id = Some(String::from("active"));
                    }
                } else if let Some(tid) = val
                    .strip_prefix("track:")
                    .or_else(|| val.strip_prefix("stem:"))
                    && !tid.trim().is_empty()
                {
                    opts.track_id = Some(String::from(tid.trim()));
                }
            }
            "start_beat" => range_start = parse_opt_f64_logged(val, "start_beat"),
            "end_beat" => range_end = parse_opt_f64_logged(val, "end_beat"),
            "section" | "section_name" if !val.is_empty() => {
                opts.scope = NativeExportScope::Section(String::from(val));
            }
            "width" => opts.width = parse_opt_u32_logged(val, "width"),
            "height" => opts.height = parse_opt_u32_logged(val, "height"),
            "fps" => opts.fps = parse_opt_f64_logged(val, "fps").map(|v| v as f32),
            "preset" if !val.is_empty() => {
                opts.preset = Some(String::from(val));
            }
            _ => {}
        }
    }
    if let (Some(sb), Some(eb)) = (range_start, range_end)
        && eb > sb
    {
        opts.scope = NativeExportScope::BeatRange {
            start_beat: sb.max(0.0),
            end_beat: eb,
        };
    }
    opts.track_id = resolve_active_track_name(studio_core, opts.track_id);
    opts
}

pub(super) fn resolve_scope_bounds(
    studio_core: &StudioCore,
    scope: &NativeExportScope,
) -> (Option<f64>, Option<f64>, Option<String>) {
    match scope {
        NativeExportScope::FullSong => (None, None, None),
        NativeExportScope::ActiveLoop => {
            let (ls, le) = studio_core.state().transport.loop_region;
            let start = ls.0.max(0.0);
            let end = if le.0 > start { le.0 } else { start + 16.0 };
            (Some(start), Some(end), None)
        }
        NativeExportScope::BeatRange {
            start_beat,
            end_beat,
        } => (Some(start_beat.max(0.0)), Some(*end_beat), None),
        NativeExportScope::Section(sec) => (None, None, Some(sec.clone())),
    }
}

pub(super) fn resolve_native_export_source(studio_core: &StudioCore) -> String {
    recompose_workspace_source_for_export(
        &studio_core.state().code_text,
        &studio_core.state().workspace_files,
    )
}

fn collect_recomposed_export_diagnostics(studio_core: &StudioCore) -> Vec<DiagnosticItem> {
    let recomposed = resolve_native_export_source(studio_core);
    let code = recomposed.as_str();
    let mut diagnostics = Vec::new();
    if code.trim().is_empty() {
        return diagnostics;
    }

    let mut line_starts = vec![0usize];
    for (idx, ch) in code.char_indices() {
        if ch == '\n' {
            line_starts.push(idx + 1);
        }
    }
    let to_byte = |line: usize, col: usize| -> u32 {
        let Some(&ls) = line_starts.get(line.saturating_sub(1)) else {
            return code.len() as u32;
        };
        let slice = &code[ls..];
        let rel = slice
            .char_indices()
            .nth(col.saturating_sub(1))
            .map_or_else(|| slice.find('\n').unwrap_or(slice.len()), |(b, _)| b);
        (ls + rel).min(code.len()) as u32
    };

    let compile_res = tonalang::compile(code);
    for diag in compile_res.diagnostics {
        let severity = match diag.severity.as_str() {
            "error" => DiagnosticSeverity::Error,
            "warning" => DiagnosticSeverity::Warning,
            _ => DiagnosticSeverity::Info,
        };
        let line = diag.line.max(1).min(u32::MAX as usize) as u32;
        let col = diag.column.max(1).min(u32::MAX as usize) as u32;
        let start_byte = to_byte(diag.line, diag.column);
        let end_byte = match (diag.end_line, diag.end_column) {
            (Some(el), Some(ec)) => to_byte(el, ec).max(start_byte + 1),
            _ => (start_byte + 1).min(code.len() as u32),
        };
        diagnostics.push(DiagnosticItem::new(
            severity,
            diag.message.as_str().to_string(),
            start_byte,
            end_byte,
            line,
            col,
        ));
    }

    // Validate top-level `bpm:` header declarations (brace_depth == 0, excluding `song { bpm 1: 120 ... }` keyframes).
    let mut brace_depth: usize = 0;
    for (idx, raw_line) in code.split('\n').enumerate() {
        let line_num = (idx + 1) as u32;
        let code_part = raw_line.split("//").next().unwrap_or(raw_line);
        let trimmed = code_part.trim();
        if brace_depth == 0
            && let Some(rest) = trimmed
                .strip_prefix("bpm:")
                .or_else(|| trimmed.strip_prefix("bpm ").filter(|r| !r.contains(':')))
        {
            let val_str = rest.trim();
            let line_start = line_starts.get(idx).map_or(0_u32, |&o| o as u32);
            let line_end = line_start + (raw_line.len() as u32);
            match val_str.parse::<f64>() {
                Ok(bpm) if bpm <= 0.0 || bpm > MAX_VALID_BPM => {
                    diagnostics.push(DiagnosticItem::new(
                        DiagnosticSeverity::Error,
                        format!("BPM value {bpm} out of valid range (0.0..={MAX_VALID_BPM})"),
                        line_start,
                        line_end,
                        line_num,
                        1,
                    ));
                }
                Err(parse_err) if !diagnostics.iter().any(|d| d.line == line_num) => {
                    diagnostics.push(DiagnosticItem::new(
                        DiagnosticSeverity::Error,
                        format!("Invalid numeric BPM value '{val_str}': {parse_err}"),
                        line_start,
                        line_end,
                        line_num,
                        1,
                    ));
                }
                _ => {}
            }
        }
        for ch in code_part.chars() {
            if ch == '{' {
                brace_depth = brace_depth.saturating_add(1);
            } else if ch == '}' {
                brace_depth = brace_depth.saturating_sub(1);
            }
        }
    }

    diagnostics
}

/// Validates export parameters along with real `tonalang` workspace diagnostics.
#[must_use]
pub fn validate_export_request(
    studio_core: &StudioCore,
    format: &str,
    output_path: &str,
    sample_rate: u32,
) -> Vec<DiagnosticItem> {
    let mut diagnostics = collect_recomposed_export_diagnostics(studio_core);
    let (norm_fmt, _) = normalize_export_format(format);

    if !SUPPORTED_EXPORT_FORMATS.contains(&norm_fmt.as_str()) {
        diagnostics.push(DiagnosticItem::new(
            DiagnosticSeverity::Error,
            format!("Unsupported export format '{format}'"),
            0,
            0,
            1,
            1,
        ));
    }

    if output_path.trim().is_empty() {
        diagnostics.push(DiagnosticItem::new(
            DiagnosticSeverity::Error,
            String::from("Export output path must not be empty"),
            0,
            0,
            1,
            1,
        ));
    }

    if sample_rate == 0 {
        diagnostics.push(DiagnosticItem::new(
            DiagnosticSeverity::Error,
            String::from("Export sample rate must be greater than 0 Hz"),
            0,
            0,
            1,
            1,
        ));
    } else if !STANDARD_SAMPLE_RATES.contains(&sample_rate) {
        diagnostics.push(DiagnosticItem::new(
            DiagnosticSeverity::Warning,
            format!("Non-standard export sample rate {sample_rate} Hz"),
            0,
            0,
            1,
            1,
        ));
    }

    diagnostics
}

/// Atomically writes `bytes` to `output_path` via a sibling temporary file in the same parent
/// directory (`create_dir_all` -> write -> `flush` -> `sync_all` -> `rename`, zero `/tmp` writes).
///
/// # Errors
///
/// Returns a descriptive error string if directory creation, file write, fsync, or rename fails.
pub fn write_bytes_atomically(output_path: &Path, bytes: &[u8]) -> Result<(), String> {
    if output_path.as_os_str().is_empty() {
        return Err(String::from("Output path must not be empty"));
    }
    let parent = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| {
        format!(
            "Failed to create export parent directory '{}': {err}",
            parent.display()
        )
    })?;

    let tmp_path = build_sibling_staging_path(output_path);
    let write_res = (|| -> Result<(), String> {
        let mut file = File::create(&tmp_path).map_err(|err| {
            format!(
                "Failed to create atomic staging file '{}': {err}",
                tmp_path.display()
            )
        })?;
        file.write_all(bytes).map_err(|err| {
            format!(
                "Failed to write {} byte(s) to '{}': {err}",
                bytes.len(),
                tmp_path.display()
            )
        })?;
        file.flush()
            .map_err(|err| format!("Failed to flush '{}': {err}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|err| format!("Failed to fsync '{}': {err}", tmp_path.display()))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        cleanup_staging_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, output_path) {
        cleanup_staging_file(&tmp_path);
        return Err(format!(
            "Failed to atomically rename '{}' -> '{}': {err}",
            tmp_path.display(),
            output_path.display()
        ));
    }
    Ok(())
}

fn build_sibling_staging_path(output_path: &Path) -> PathBuf {
    let parent = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let base_name = output_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export.bin");
    let pid = std::process::id();
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".{base_name}.vibe_tmp_{pid}_{seq}"))
}

pub(super) fn cleanup_staging_file(tmp_path: &Path) {
    if let Err(err) = fs::remove_file(tmp_path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        warn!(
            "Failed to remove failed export staging file '{}': {err}",
            tmp_path.display()
        );
    }
}

/// Executes a real file export from `studio_core` (`WAV`, `FLAC`, `stems`, `stems_zip`, `.mid`,
/// `.als`, `.vibe` V3, `.vs`, or `mp4`/`webm`/`gif` video) and writes the output atomically to `output_path`.
#[must_use]
pub fn export_project_file(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    format: &str,
    output_path: &str,
    sample_rate: u32,
) -> Vec<DiagnosticItem> {
    execute_export_file(studio_core, project_root, format, output_path, sample_rate)
}

/// Executes a Native Desktop file export with explicit [`NativeExportOptions`] (`M41.10`).
#[must_use]
pub fn export_project_file_with_options(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    output_path: &str,
    options: &NativeExportOptions,
) -> Vec<DiagnosticItem> {
    let mut diagnostics = validate_export_request(
        studio_core,
        &options.format,
        output_path,
        options.sample_rate,
    );
    if diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        return diagnostics;
    }
    if let Err(err) = run_export_with_options(
        studio_core,
        project_root,
        Path::new(output_path.trim()),
        options,
    ) {
        diagnostics.push(DiagnosticItem::new(
            DiagnosticSeverity::Error,
            err,
            0,
            0,
            1,
            1,
        ));
    }
    diagnostics
}

/// Executes a real file export from `studio_core` (`WAV`, `FLAC`, `stems`, `stems_zip`, `.mid`,
/// `.als`, `.vibe` V3, `.vs`, or `mp4`/`webm`/`gif` video) and writes the output atomically to `output_path`.
#[must_use]
pub fn execute_export_file(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    format: &str,
    output_path: &str,
    sample_rate: u32,
) -> Vec<DiagnosticItem> {
    let parsed_opts = parse_options_from_format_spec(format, sample_rate, studio_core);
    export_project_file_with_options(studio_core, project_root, output_path, &parsed_opts)
}

fn run_export_with_options(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    target_path: &Path,
    options: &NativeExportOptions,
) -> Result<(), String> {
    let (norm_fmt, prefix_track) = normalize_export_format(&options.format);
    let mut resolved = options.clone();
    resolved.track_id = resolve_active_track_name(studio_core, resolved.track_id.or(prefix_track));

    match norm_fmt.as_str() {
        "vs" => write_bytes_atomically(target_path, studio_core.state().code_text.as_bytes()),
        "wav" | "wav16" | "wav24" | "wav32" | "wav32f" => {
            let default_bits = match norm_fmt.as_str() {
                "wav24" => 24,
                "wav32" | "wav32f" => 32,
                _ => 16,
            };
            let bit_depth = resolved.bit_depth.unwrap_or(default_bits);
            export_offline_mastered_audio(
                studio_core,
                project_root,
                target_path,
                &resolved,
                AudioExportFormat::Wav,
                bit_depth,
            )
        }
        "flac" | "flac16" | "flac24" => {
            let default_bits = if norm_fmt == "flac24" { 24 } else { 16 };
            let raw_bits = resolved.bit_depth.unwrap_or(default_bits);
            let bit_depth = if raw_bits == 32 { 24 } else { raw_bits };
            export_offline_mastered_audio(
                studio_core,
                project_root,
                target_path,
                &resolved,
                AudioExportFormat::Flac,
                bit_depth,
            )
        }
        "stems_zip" | "zip" => export_stems_zip_archive(
            studio_core,
            project_root,
            target_path,
            &resolved,
            resolved.track_id.as_deref(),
        ),
        "stem" | "stems" => {
            if resolved.track_id.is_some() {
                let bit_depth = resolved.bit_depth.unwrap_or(16);
                export_offline_mastered_audio(
                    studio_core,
                    project_root,
                    target_path,
                    &resolved,
                    AudioExportFormat::Wav,
                    bit_depth,
                )
            } else if target_path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                export_stems_zip_archive(studio_core, project_root, target_path, &resolved, None)
            } else {
                export_parallel_stems(studio_core, project_root, target_path, &resolved)
            }
        }
        "mid" | "midi" => {
            let ws = build_synced_export_workspace(studio_core);
            let smf_bytes = export_workspace_to_midi_smf(&ws);
            write_bytes_atomically(target_path, &smf_bytes)
        }
        "als" => {
            let ws = build_synced_export_workspace(studio_core);
            let als_bytes = export_workspace_to_ableton_als_bytes(&ws);
            write_bytes_atomically(target_path, &als_bytes)
        }
        "tona_v3" | "tonav3" | "vibe" | "vibe_v3" | "vibev3" => {
            let ws = build_synced_export_workspace(studio_core);
            let raw_samples = collect_raw_project_samples(project_root);
            SeekableTonaBundle::package_v3(&ws, &raw_samples)
                .and_then(|bundle_bytes| write_bytes_atomically(target_path, &bundle_bytes))
        }
        "project_tree" | "project_tree_zip" | "tree_zip" => {
            let ws = build_synced_export_workspace(studio_core);
            let raw_samples = collect_raw_project_samples(project_root);
            let stem_title = target_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned());
            let tree = tonalang::workspace::project_tree_from_workspace(
                &ws,
                &raw_samples,
                stem_title.as_deref(),
            )?;
            if target_path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                let zip_bytes = tonalang::workspace::package_project_tree_zip(&tree)?;
                write_bytes_atomically(target_path, &zip_bytes)
            } else {
                tonalang::workspace::write_project_tree_to_dir(&tree, target_path).map(|_| ())
            }
        }
        "mp4" | "webm" | "gif" => {
            export_offline_video(studio_core, project_root, target_path, &norm_fmt, &resolved)
        }
        other => Err(format!("Unsupported export format '{other}'")),
    }
}

/// Encodes stereo `f32` PCM (`-1.0..=1.0`) into a canonical 44-byte RIFF WAVE 16-bit PCM byte vector.
#[must_use]
pub fn encode_stereo_pcm_to_wav16(left: &[f32], right: &[f32], sample_rate: u32) -> Vec<u8> {
    let frames = left.len().max(right.len());
    let mut interleaved = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        interleaved.push(left.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0));
        interleaved.push(right.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0));
    }
    audio_engine::engine::input_capture::encode_wav_bytes(
        &interleaved,
        2,
        sample_rate,
        audio_engine::engine::input_capture::WavEncodingFormat::Pcm16,
    )
    .0
}

#[cfg(test)]
mod tests {
    use super::resolve_accepted_diff_source;

    #[test]
    fn resolve_accepted_diff_source_rejects_malformed_json_instead_of_overwriting_source() {
        let current_code = r#"bpm: 120
lead = Saw()
"#;

        let truncated_obj = r#"{"path":"main.tona","proposed_code":"bpm: 140"#;
        let obj_err = resolve_accepted_diff_source(current_code, Some(truncated_obj), "req-1")
            .expect_err("truncated JSON object must return Err instead of overwriting main.tona");
        assert!(
            obj_err.contains("Invalid staged agent patch JSON object:"),
            "unexpected object error: {obj_err}"
        );

        let truncated_arr = r#"[{"path":"main.tona","proposed_code":"bpm: 140""#;
        let arr_err = resolve_accepted_diff_source(current_code, Some(truncated_arr), "req-2")
            .expect_err("truncated JSON array must return Err instead of overwriting main.tona");
        assert!(
            arr_err.contains("Invalid staged agent patch JSON array:"),
            "unexpected array error: {arr_err}"
        );

        let empty_arr_err = resolve_accepted_diff_source(current_code, Some("[]"), "req-3")
            .expect_err("empty JSON array must return Err instead of overwriting main.tona");
        assert!(
            empty_arr_err.contains("empty"),
            "unexpected empty array error: {empty_arr_err}"
        );

        let valid_patch = r#"{"path":"main.tona","proposed_code":"bpm: 132\nlead = Saw()\n"}"#;
        let applied = resolve_accepted_diff_source(current_code, Some(valid_patch), "req-4")
            .expect("valid JSON patch must succeed");
        assert_eq!(
            applied.as_deref(),
            Some(
                r#"bpm: 132
lead = Saw()
"#
            )
        );
    }
}
