//! Canonical multi-file `Tona` project tree packager, unpacker, directory I/O, and universal
//! input loader (`main.tona` + `tracks/<track>.tona` + `project.json` + `samples/*`).
//!
//! Single Source of Truth shared across `tona-render`, Native FFI, `tona-studio-native`, and
//! `tona-studio-wasm`.

#[cfg(not(feature = "std"))]
extern crate std;

#[cfg(feature = "std")]
use alloc::string::ToString;
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
#[cfg(feature = "pack-archive")]
use std::io::{Read as _, Write as _};
#[cfg(feature = "std")]
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};
#[cfg(feature = "pack-archive")]
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

#[cfg(feature = "pack-archive")]
use super::tona_bundle_v3::MAX_BUNDLE_TEXT_BYTES;
use super::{
    DEFAULT_MASTER_SOURCE, LaneWorkspace, ProjectManifest, TONA_BUNDLE_MAGIC_V3,
    TonaBundleCompression, TonaBundleReader, TonaWorkspace, discover_tracks_from_main_imports,
    explode_into_lane_files, join_lane_files,
};

/// Filename of the JSON project manifest stored beside `main.tona`.
pub const PROJECT_MANIFEST_FILENAME: &str = "project.json";
/// Legacy single-file script entrypoint accepted when importing older trees.
pub const LEGACY_MASTER_SOURCE: &str = "main.vs";
/// Directory prefix for modular track lane files inside a project tree.
pub const TRACKS_SUBDIR_PREFIX: &str = "tracks/";
/// Directory prefix for bundled audio sample files inside a project tree.
pub const SAMPLES_SUBDIR_PREFIX: &str = "samples/";
/// Alternate audio sample directory prefix recognized by `SPEC.md` §14.
pub const AUDIO_SUBDIR_PREFIX: &str = "audio/";
/// Default sanitized project directory slug when no title is provided.
pub const DEFAULT_PROJECT_TREE_SLUG: &str = "tona_project";
/// Maximum number of archive entries accepted when unpacking a project tree ZIP.
pub const MAX_PROJECT_TREE_ZIP_ENTRIES: usize = 512;
/// Maximum total uncompressed byte size accepted across a project tree ZIP (`256 MiB`).
pub const MAX_PROJECT_TREE_ZIP_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum single binary sample entry byte size accepted from a project tree ZIP (`128 MiB`).
pub const MAX_PROJECT_TREE_SAMPLE_BYTES: u64 = 128 * 1024 * 1024;

const ZIP_LOCAL_FILE_MAGIC: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
const ZIP_EMPTY_ARCHIVE_MAGIC: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
#[cfg(feature = "pack-archive")]
const UNIX_FILE_TYPE_MASK: u32 = 0o170_000;
#[cfg(feature = "pack-archive")]
const UNIX_SYMLINK_MODE: u32 = 0o120_000;
#[cfg(feature = "pack-archive")]
const PRECOMPRESSED_AUDIO_EXTENSIONS: [&str; 3] = ["flac", "ogg", "mp3"];
const TEXT_SOURCE_EXTENSIONS: [&str; 2] = ["tona", "vs"];
const MAX_SLUG_LEN: usize = 64;

#[cfg(feature = "std")]
static TEMP_PROJECT_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Detected container/source kind for a user-supplied input path passed to `tona-render`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TonaInputKind {
    /// Plain-text `.tona` script (either standalone or `main.tona` inside a folder with `tracks/`).
    ScriptFile,
    /// Directory containing `main.tona`, optional `tracks/*.tona`, `project.json`, and `samples/*`.
    ProjectDirectory,
    /// Plain-text project tree packaged as a standard `.zip` archive (rooted or flat).
    ProjectTreeZip,
    /// Indexed binary seekable `.tona` v3 bundle (`b"TONA\0\x03"`).
    SeekableBundleV3,
}

impl TonaInputKind {
    /// Human-readable short description used in CLI status logs.
    #[must_use]
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::ScriptFile => "script",
            Self::ProjectDirectory => "project directory",
            Self::ProjectTreeZip => "project tree ZIP",
            Self::SeekableBundleV3 => ".tona v3 bundle",
        }
    }
}

/// Complete, self-contained modular `Tona` project file tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTreeSnapshot {
    /// Sanitized top-level directory slug used as the root folder inside exported `.zip` archives.
    pub root_dir_name: String,
    /// Canonical `main.tona` source (`use "tracks/<id>.tona"` + global settings, buses, routing, `mix`, `song`).
    pub main_source: String,
    /// Ordered relative path -> formatted source map (`tracks/<id>.tona`, etc.).
    pub track_files: BTreeMap<String, String>,
    /// Ordered relative path -> pretty-printed JSON map for sidecar `TonaRack` patches (`patches/*.tonarack.json`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub patch_files: BTreeMap<String, String>,
    /// Pretty-printed `project.json` ([`ProjectManifest`]) text.
    pub manifest_json: String,
    /// Ordered relative path -> raw bytes map for bundled audio samples (`samples/<file>.wav`, etc.).
    pub samples: BTreeMap<String, Vec<u8>>,
}

impl ProjectTreeSnapshot {
    /// Returns the sorted list of relative file paths inside the tree (without `root_dir_name/`).
    #[must_use]
    pub fn relative_paths(&self) -> Vec<String> {
        let mut paths = Vec::with_capacity(
            2 + self.track_files.len() + self.patch_files.len() + self.samples.len(),
        );
        paths.push(String::from(DEFAULT_MASTER_SOURCE));
        paths.push(String::from(PROJECT_MANIFEST_FILENAME));
        paths.extend(self.track_files.keys().cloned());
        paths.extend(self.patch_files.keys().cloned());
        paths.extend(self.samples.keys().cloned());
        paths
    }

    /// Returns the sorted list of rooted archive paths (`<root_dir_name>/<rel_path>`).
    #[must_use]
    pub fn rooted_zip_paths(&self) -> Vec<String> {
        self.relative_paths()
            .into_iter()
            .map(|rel| format!("{}/{rel}", self.root_dir_name))
            .collect()
    }

    /// Converts this tree snapshot into a [`TonaWorkspace`].
    #[must_use]
    pub fn to_tona_workspace(&self) -> TonaWorkspace {
        let track_pairs: Vec<(&str, &str)> = self
            .track_files
            .iter()
            .map(|(path, src)| (path.as_str(), src.as_str()))
            .collect();
        let manifest_opt =
            (!self.manifest_json.trim().is_empty()).then_some(self.manifest_json.as_str());
        match TonaWorkspace::from_directory_sources(&self.main_source, &track_pairs, manifest_opt) {
            Ok(ws) => ws,
            Err(err) => {
                std::eprintln!(
                    "[tonalang] project_tree::to_tona_workspace failed to parse manifest_json: {err}"
                );
                TonaWorkspace::from_bare_sources(self.main_source.clone(), self.track_files.clone())
            }
        }
    }

    /// Joins `main.tona` and all `tracks/*.tona` lane files into a single canonical `.tona` script.
    #[must_use]
    pub fn to_joined_single_file_source(&self) -> String {
        if self.track_files.is_empty()
            || discover_tracks_from_main_imports(&self.main_source).is_empty()
        {
            return self.main_source.clone();
        }
        let ws = self.to_tona_workspace();
        let lane_ws = LaneWorkspace::from_tona_workspace(&ws);
        join_lane_files(&lane_ws)
    }
}

/// Converts a human project title into a safe lowercase ASCII directory/archive slug.
#[must_use]
pub fn sanitize_project_tree_slug(raw_title: Option<&str>) -> String {
    let Some(raw) = raw_title.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::from(DEFAULT_PROJECT_TREE_SLUG);
    };
    let mut slug = String::with_capacity(raw.len().min(MAX_SLUG_LEN));
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if slug.len() >= MAX_SLUG_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !slug.is_empty() {
            slug.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        String::from(DEFAULT_PROJECT_TREE_SLUG)
    } else {
        String::from(trimmed)
    }
}

/// Validates and normalizes a workspace-relative POSIX path, rejecting traversal (`..`),
/// leading slashes, drive letters, backslashes, control characters, and NUL bytes.
///
/// # Errors
/// Returns an error string if the path attempts directory escape or contains invalid segments.
pub fn validate_relative_tree_path(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err(String::from("Project tree entry path must not be empty"));
    }
    if raw.bytes().any(|b| b == 0 || b < 0x20) {
        return Err(format!(
            "Project tree entry path contains control or NUL byte: '{raw}'"
        ));
    }
    if raw.contains('\\') {
        return Err(format!(
            "Project tree entry path must use forward slashes: '{raw}'"
        ));
    }
    if raw.starts_with('/') {
        return Err(format!(
            "Project tree entry path must be relative, not absolute: '{raw}'"
        ));
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(format!(
                "Project tree entry path must not contain '..': '{raw}'"
            ));
        }
        if segment.contains(':') {
            return Err(format!(
                "Project tree entry path must not contain ':' drive/stream marker: '{raw}'"
            ));
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        return Err(format!("Project tree entry path has no filename: '{raw}'"));
    }
    Ok(parts.join("/"))
}

/// Normalizes a sample's logical path so bare filenames (`vox.wav`) live under `samples/vox.wav`
/// while existing `samples/...`, `audio/...`, or `frozen/...` prefixes are preserved cleanly.
///
/// # Errors
/// Returns an error string if the path fails [`validate_relative_tree_path`].
pub fn normalize_sample_tree_path(raw: &str) -> Result<String, String> {
    let clean = validate_relative_tree_path(raw.trim())?;
    if clean.starts_with(SAMPLES_SUBDIR_PREFIX)
        || clean.starts_with(AUDIO_SUBDIR_PREFIX)
        || clean.starts_with(super::FROZEN_STEMS_SUBDIR_PREFIX)
    {
        Ok(clean)
    } else {
        Ok(format!("{SAMPLES_SUBDIR_PREFIX}{clean}"))
    }
}

/// Returns `true` if `bytes` begins with the binary `.tona` V3 container header (`b"TONA\0\x03"`).
#[must_use]
pub fn is_tona_bundle_v3_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(TONA_BUNDLE_MAGIC_V3)
}

/// Returns `true` if `bytes` begins with a ZIP local-file or empty-archive header.
#[must_use]
pub fn is_zip_archive_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(&ZIP_LOCAL_FILE_MAGIC) || bytes.starts_with(&ZIP_EMPTY_ARCHIVE_MAGIC)
}

fn has_tona_source_extension(rel_path: &str) -> bool {
    rel_path.rsplit_once('.').is_some_and(|(_, ext)| {
        TEXT_SOURCE_EXTENSIONS
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
    })
}

#[cfg(feature = "pack-archive")]
fn is_precompressed_audio(rel_path: &str) -> bool {
    rel_path.rsplit_once('.').is_some_and(|(_, ext)| {
        PRECOMPRESSED_AUDIO_EXTENSIONS
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
    })
}

fn serialize_manifest_pretty(manifest: &ProjectManifest) -> Result<String, String> {
    serde_json::to_string_pretty(manifest)
        .map_err(|err| format!("Failed to serialize {PROJECT_MANIFEST_FILENAME}: {err}"))
}

fn normalize_samples_map(
    raw_samples: &BTreeMap<String, Vec<u8>>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut normalized = BTreeMap::new();
    for (raw_name, bytes) in raw_samples {
        if bytes.is_empty() {
            continue;
        }
        let rel_path = normalize_sample_tree_path(raw_name)?;
        normalized.insert(rel_path, bytes.clone());
    }
    Ok(normalized)
}

/// Builds a canonical multi-file [`ProjectTreeSnapshot`] from either a single-file `.tona`
/// script or an already-modular `(main.tona, tracks/*.tona)` pair plus optional audio samples.
///
/// Every instrument track is placed in its own `tracks/<id>.tona` file referenced via
/// `use "tracks/<id>.tona"` from `main.tona` with zero duplicated track declarations.
///
/// # Errors
/// Returns an error string if the input fails to explode into valid lane files when instruments
/// are present, if a sample path is unsafe, or if `project.json` serialization fails.
pub fn build_canonical_project_tree(
    source: &str,
    existing_track_files: &BTreeMap<String, String>,
    samples: &BTreeMap<String, Vec<u8>>,
    project_title: Option<&str>,
) -> Result<ProjectTreeSnapshot, String> {
    let clean_existing: BTreeMap<String, String> = existing_track_files
        .iter()
        .filter(|(k, v)| {
            k.as_str() != DEFAULT_MASTER_SOURCE
                && k.as_str() != LEGACY_MASTER_SOURCE
                && k.as_str() != PROJECT_MANIFEST_FILENAME
                && has_tona_source_extension(k)
                && !v.trim().is_empty()
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let combined_source =
        if !discover_tracks_from_main_imports(source).is_empty() && !clean_existing.is_empty() {
            let ws = TonaWorkspace::from_bare_sources(String::from(source), clean_existing.clone());
            let lane_ws = LaneWorkspace::from_tona_workspace(&ws);
            join_lane_files(&lane_ws)
        } else {
            String::from(source)
        };

    let mut ws = match explode_into_lane_files(&combined_source) {
        Ok(lane_ws) => lane_ws.to_tona_workspace(),
        Err(err) => {
            if !discover_tracks_from_main_imports(source).is_empty() && !clean_existing.is_empty() {
                tracing::warn!(
                    error = %err,
                    "Preserving existing modular track files because re-explosion returned an error"
                );
                TonaWorkspace::from_bare_sources(String::from(source), clean_existing)
            } else {
                let lens = crate::lens::extract_document_lens(&combined_source);
                if lens.instruments.is_empty() {
                    tracing::debug!(
                        error = %err,
                        "No instruments to split into tracks/*.tona; keeping single main.tona"
                    );
                    TonaWorkspace::from_bare_sources(combined_source, BTreeMap::new())
                } else {
                    return Err(format!(
                        "Failed to split composition into modular track files: {err}"
                    ));
                }
            }
        }
    };

    if let Some(title) = project_title.map(str::trim).filter(|t| !t.is_empty()) {
        ws.manifest.metadata.title = String::from(title);
    }
    let root_dir_name = sanitize_project_tree_slug(
        project_title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .or(Some(ws.manifest.metadata.title.as_str())),
    );

    let mut track_files = BTreeMap::new();
    for entry in &ws.manifest.tracks {
        if let Some(track_src) = ws.track_sources.get(&entry.id) {
            let clean_path = validate_relative_tree_path(&entry.source_file)?;
            track_files.insert(clean_path, track_src.clone());
        }
    }
    for (track_id, track_src) in &ws.track_sources {
        let fallback = format!("{TRACKS_SUBDIR_PREFIX}{track_id}.tona");
        let already_present = ws
            .manifest
            .tracks
            .iter()
            .any(|t| &t.id == track_id && track_files.contains_key(&t.source_file));
        if !already_present {
            let clean_path = validate_relative_tree_path(&fallback)?;
            track_files.insert(clean_path, track_src.clone());
        }
    }

    let manifest_json = serialize_manifest_pretty(&ws.manifest)?;
    let normalized_samples = normalize_samples_map(samples)?;

    Ok(ProjectTreeSnapshot {
        root_dir_name,
        main_source: ws.master_source,
        track_files,
        patch_files: BTreeMap::new(),
        manifest_json,
        samples: normalized_samples,
    })
}

/// Converts a [`TonaWorkspace`] and sample map into a canonical exploded [`ProjectTreeSnapshot`].
///
/// # Errors
/// Returns an error string if canonical lane splitting or manifest serialization fails.
pub fn project_tree_from_workspace(
    workspace: &TonaWorkspace,
    samples: &BTreeMap<String, Vec<u8>>,
    title_override: Option<&str>,
) -> Result<ProjectTreeSnapshot, String> {
    let mut track_map = BTreeMap::new();
    for entry in &workspace.manifest.tracks {
        if let Some(src) = workspace.track_sources.get(&entry.id) {
            track_map.insert(entry.source_file.clone(), src.clone());
        }
    }
    for (track_id, src) in &workspace.track_sources {
        let fallback = format!("{TRACKS_SUBDIR_PREFIX}{track_id}.tona");
        let covered = workspace
            .manifest
            .tracks
            .iter()
            .any(|e| &e.id == track_id && track_map.contains_key(&e.source_file));
        if !covered {
            track_map.insert(fallback, src.clone());
        }
    }
    let effective_title = title_override
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let t = workspace.manifest.metadata.title.trim();
            (!t.is_empty()).then_some(t)
        });
    let mut snapshot = build_canonical_project_tree(
        &workspace.master_source,
        &track_map,
        samples,
        effective_title,
    )?;
    if !workspace.manifest.audio_lock.is_empty() {
        let mut manifest: ProjectManifest = serde_json::from_str(&snapshot.manifest_json)
            .map_err(|err| format!("Invalid {PROJECT_MANIFEST_FILENAME}: {err}"))?;
        manifest.audio_lock = workspace.manifest.audio_lock.clone();
        snapshot.manifest_json = serialize_manifest_pretty(&manifest)?;
    }
    Ok(snapshot)
}

/// Packages a [`ProjectTreeSnapshot`] into a deterministic, clean-unzip `.zip` archive rooted
/// under `<root_dir_name>/` (`<slug>/main.tona`, `<slug>/tracks/*.tona`, `<slug>/project.json`,
/// `<slug>/samples/*`).
///
/// # Errors
/// Returns an error string if the `pack-archive` feature is disabled, any path fails validation,
/// or ZIP encoding fails.
pub fn package_project_tree_zip(tree: &ProjectTreeSnapshot) -> Result<Vec<u8>, String> {
    #[cfg(feature = "pack-archive")]
    {
        let root = sanitize_project_tree_slug(Some(&tree.root_dir_name));
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut write_entry = |rel_path: &str, bytes: &[u8]| -> Result<(), String> {
            let clean_rel = validate_relative_tree_path(rel_path)?;
            let archive_path = format!("{root}/{clean_rel}");
            let method = if is_precompressed_audio(&clean_rel) {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            writer
                .start_file(
                    &archive_path,
                    SimpleFileOptions::default().compression_method(method),
                )
                .map_err(|err| format!("ZIP start '{archive_path}': {err}"))?;
            writer
                .write_all(bytes)
                .map_err(|err| format!("ZIP write '{archive_path}': {err}"))?;
            Ok(())
        };

        write_entry(DEFAULT_MASTER_SOURCE, tree.main_source.as_bytes())?;
        write_entry(PROJECT_MANIFEST_FILENAME, tree.manifest_json.as_bytes())?;
        for (rel_path, src) in &tree.track_files {
            write_entry(rel_path, src.as_bytes())?;
        }
        for (rel_path, json) in &tree.patch_files {
            write_entry(rel_path, json.as_bytes())?;
        }
        for (rel_path, sample_bytes) in &tree.samples {
            write_entry(rel_path, sample_bytes)?;
        }

        Ok(writer
            .finish()
            .map_err(|err| format!("ZIP finish: {err}"))?
            .into_inner())
    }
    #[cfg(not(feature = "pack-archive"))]
    {
        _ = tree;
        Err(String::from(
            "Project tree ZIP packaging requires the `pack-archive` Cargo feature",
        ))
    }
}

#[cfg(feature = "pack-archive")]
fn detect_single_shared_root_prefix(raw_paths: &[String]) -> Option<String> {
    let first_root = raw_paths.first()?.split_once('/')?.0;
    if first_root.is_empty() {
        return None;
    }
    let all_share = raw_paths.iter().all(|p| {
        p.split_once('/')
            .is_some_and(|(head, tail)| head == first_root && !tail.is_empty())
    });
    all_share.then(|| String::from(first_root))
}

#[cfg(feature = "pack-archive")]
fn should_ignore_archive_metadata_entry(rel_path: &str) -> bool {
    rel_path.starts_with("__MACOSX/") || rel_path == ".DS_Store" || rel_path.ends_with("/.DS_Store")
}

/// Unpacks a rooted (`<slug>/main.tona`) or flat (`main.tona`) project tree `.zip` archive with
/// strict path-traversal, symlink, entry-count, and decompressed-byte caps.
///
/// # Errors
/// Returns an error string if the archive is malformed, violates safety limits, or lacks `main.tona`.
pub fn unpack_project_tree_zip(zip_bytes: &[u8]) -> Result<ProjectTreeSnapshot, String> {
    #[cfg(feature = "pack-archive")]
    {
        let mut archive = ZipArchive::new(std::io::Cursor::new(zip_bytes))
            .map_err(|err| format!("Invalid project tree ZIP archive: {err}"))?;
        if archive.len() > MAX_PROJECT_TREE_ZIP_ENTRIES {
            return Err(format!(
                "Project tree ZIP contains {} entries (maximum allowed: {MAX_PROJECT_TREE_ZIP_ENTRIES})",
                archive.len()
            ));
        }

        let mut raw_entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(archive.len());
        let mut total_uncompressed: u64 = 0;

        for idx in 0..archive.len() {
            let mut entry = archive
                .by_index(idx)
                .map_err(|err| format!("Failed reading ZIP entry #{idx}: {err}"))?;
            let raw_name = entry
                .name()
                .map_err(|err| format!("Invalid UTF-8 path in ZIP entry #{idx}: {err}"))?
                .into_owned();
            if entry.is_dir() || raw_name.ends_with('/') {
                continue;
            }
            if entry.is_symlink()
                || entry
                    .unix_mode()
                    .is_some_and(|mode| (mode & UNIX_FILE_TYPE_MASK) == UNIX_SYMLINK_MODE)
            {
                return Err(format!(
                    "Project tree ZIP must not contain symbolic links: '{raw_name}'"
                ));
            }
            let normalized_name = validate_relative_tree_path(&raw_name)?;
            if should_ignore_archive_metadata_entry(&normalized_name) {
                continue;
            }
            let is_text = normalized_name == DEFAULT_MASTER_SOURCE
                || normalized_name.ends_with(&format!("/{DEFAULT_MASTER_SOURCE}"))
                || normalized_name == LEGACY_MASTER_SOURCE
                || normalized_name.ends_with(&format!("/{LEGACY_MASTER_SOURCE}"))
                || normalized_name == PROJECT_MANIFEST_FILENAME
                || normalized_name.ends_with(&format!("/{PROJECT_MANIFEST_FILENAME}"))
                || has_tona_source_extension(&normalized_name)
                || Path::new(&normalized_name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
            let entry_cap = if is_text {
                MAX_BUNDLE_TEXT_BYTES as u64
            } else {
                MAX_PROJECT_TREE_SAMPLE_BYTES
            };
            let mut data = Vec::new();
            entry
                .by_ref()
                .take(entry_cap.saturating_add(1))
                .read_to_end(&mut data)
                .map_err(|err| {
                    format!("Failed decompressing ZIP entry '{normalized_name}': {err}")
                })?;
            if (data.len() as u64) > entry_cap {
                return Err(format!(
                    "ZIP entry '{normalized_name}' exceeds maximum allowed size of {entry_cap} bytes"
                ));
            }
            total_uncompressed = total_uncompressed.saturating_add(data.len() as u64);
            if total_uncompressed > MAX_PROJECT_TREE_ZIP_BYTES {
                return Err(format!(
                    "Project tree ZIP exceeds maximum total decompressed size of {MAX_PROJECT_TREE_ZIP_BYTES} bytes"
                ));
            }
            raw_entries.push((normalized_name, data));
        }

        let all_paths: Vec<String> = raw_entries.iter().map(|(p, _)| p.clone()).collect();
        let shared_root = detect_single_shared_root_prefix(&all_paths);

        let mut main_source: Option<String> = None;
        let mut manifest_json: Option<String> = None;
        let mut track_files = BTreeMap::new();
        let mut patch_files = BTreeMap::new();
        let mut samples = BTreeMap::new();

        for (full_path, bytes) in raw_entries {
            let rel_path = match shared_root.as_deref() {
                Some(prefix) => full_path
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_prefix('/'))
                    .unwrap_or(full_path.as_str()),
                None => full_path.as_str(),
            };
            let clean_rel = validate_relative_tree_path(rel_path)?;
            if clean_rel == DEFAULT_MASTER_SOURCE || clean_rel == LEGACY_MASTER_SOURCE {
                let text = String::from_utf8(bytes)
                    .map_err(|err| format!("Invalid UTF-8 in '{clean_rel}': {err}"))?;
                if clean_rel == DEFAULT_MASTER_SOURCE || main_source.is_none() {
                    main_source = Some(text);
                }
            } else if clean_rel == PROJECT_MANIFEST_FILENAME {
                let text = String::from_utf8(bytes)
                    .map_err(|err| format!("Invalid UTF-8 in '{clean_rel}': {err}"))?;
                let parsed: ProjectManifest = serde_json::from_str(&text)
                    .map_err(|err| format!("Invalid {PROJECT_MANIFEST_FILENAME} in ZIP: {err}"))?;
                manifest_json = Some(serialize_manifest_pretty(&parsed)?);
            } else if has_tona_source_extension(&clean_rel) {
                let text = String::from_utf8(bytes)
                    .map_err(|err| format!("Invalid UTF-8 in '{clean_rel}': {err}"))?;
                track_files.insert(clean_rel, text);
            } else if crate::lens::is_workspace_patch_sidecar_key(&clean_rel) {
                let text = String::from_utf8(bytes)
                    .map_err(|err| format!("Invalid UTF-8 in '{clean_rel}': {err}"))?;
                let parsed: tona_studio_protocol::tonarack_patch::TonaRackPatchSpec =
                    serde_json::from_str(&text)
                        .map_err(|err| format!("Invalid patch JSON in '{clean_rel}': {err}"))?;
                let mut pretty = serde_json::to_string_pretty(&parsed)
                    .map_err(|err| format!("Failed formatting patch JSON '{clean_rel}': {err}"))?;
                pretty.push('\n');
                patch_files.insert(clean_rel, pretty);
            } else if crate::lens::is_workspace_nam_model_key(&clean_rel) {
                let text = String::from_utf8(bytes)
                    .map_err(|err| format!("Invalid UTF-8 in '{clean_rel}': {err}"))?;
                let _validated_nam =
                    audio_engine::modules::neural_amp::NamDocumentJson::parse_str(&text)
                        .map_err(|err| format!("Invalid .nam capture in '{clean_rel}': {err}"))?;
                patch_files.insert(clean_rel, text);
            } else {
                let sample_path = normalize_sample_tree_path(&clean_rel)?;
                samples.insert(sample_path, bytes);
            }
        }

        let main_src = main_source.ok_or_else(|| {
            format!("Project tree ZIP is missing required entrypoint '{DEFAULT_MASTER_SOURCE}'")
        })?;
        let final_manifest_json = if let Some(json) = manifest_json {
            json
        } else {
            let ws = TonaWorkspace::from_bare_sources(main_src.clone(), track_files.clone());
            serialize_manifest_pretty(&ws.manifest)?
        };
        let title_from_manifest = match serde_json::from_str::<ProjectManifest>(
            &final_manifest_json,
        ) {
            Ok(m) => Some(m.metadata.title),
            Err(err) => {
                tracing::debug!(error = %err, "Could not parse manifest title when choosing root slug");
                None
            }
        };
        let root_dir_name =
            sanitize_project_tree_slug(shared_root.as_deref().or(title_from_manifest.as_deref()));

        Ok(ProjectTreeSnapshot {
            root_dir_name,
            main_source: main_src,
            track_files,
            patch_files,
            manifest_json: final_manifest_json,
            samples,
        })
    }
    #[cfg(not(feature = "pack-archive"))]
    {
        _ = zip_bytes;
        Err(String::from(
            "Project tree ZIP unpacking requires the `pack-archive` Cargo feature",
        ))
    }
}

/// Unpacks a binary `.tona` V3 seekable bundle (`b"TONA\0\x03"`) into a [`ProjectTreeSnapshot`].
///
/// Legacy V3 bundles whose `main.tona` remained monolithic alongside duplicated `tracks/*.tona`
/// entries are automatically normalized into clean non-duplicated modular lane files.
///
/// # Errors
/// Returns an error string if the V3 header/TOC is invalid, entries fail decompression, or any
/// entry path fails traversal validation.
pub fn unpack_tona_bundle_v3_to_tree(bundle_bytes: &[u8]) -> Result<ProjectTreeSnapshot, String> {
    let reader = TonaBundleReader::open(bundle_bytes)?;
    let raw_main = reader.read_text_entry(DEFAULT_MASTER_SOURCE)?;
    let raw_manifest = match reader.read_text_entry(PROJECT_MANIFEST_FILENAME) {
        Ok(json) => Some(json),
        Err(err) => {
            tracing::debug!(error = %err, "Optional project.json absent in .tona v3 bundle");
            None
        }
    };
    let parsed_manifest: Option<ProjectManifest> = match raw_manifest.as_deref() {
        Some(json) => Some(serde_json::from_str(json).map_err(|err| {
            format!("Invalid {PROJECT_MANIFEST_FILENAME} in .tona v3 bundle: {err}")
        })?),
        None => None,
    };

    let mut track_files = BTreeMap::new();
    let mut patch_files = BTreeMap::new();
    let mut samples = BTreeMap::new();
    for entry in &reader.index.entries {
        if entry.name == DEFAULT_MASTER_SOURCE || entry.name == PROJECT_MANIFEST_FILENAME {
            continue;
        }
        let clean_name = validate_relative_tree_path(&entry.name)?;
        match entry.compression {
            TonaBundleCompression::ZstdText => {
                let text = reader.read_text_entry(&entry.name)?;
                if crate::lens::is_workspace_patch_sidecar_key(&clean_name)
                    || crate::lens::is_workspace_nam_model_key(&clean_name)
                {
                    patch_files.insert(clean_name, text);
                } else {
                    track_files.insert(clean_name, text);
                }
            }
            TonaBundleCompression::UncompressedPcm | TonaBundleCompression::LosslessFlac24 => {
                let byte_len = usize::try_from(entry.byte_len).map_err(|err| {
                    format!(
                        "Sample entry '{}' length overflows usize: {err}",
                        entry.name
                    )
                })?;
                let slice = reader.read_sample_slice(&entry.name, 0, byte_len)?;
                let sample_path = normalize_sample_tree_path(&clean_name)?;
                samples.insert(sample_path, slice.to_vec());
            }
        }
    }

    let title_opt = parsed_manifest
        .as_ref()
        .map(|m| m.metadata.title.as_str())
        .filter(|t| !t.trim().is_empty());

    if discover_tracks_from_main_imports(&raw_main).is_empty() && !track_files.is_empty() {
        // Legacy V3 bundle carried monolithic main.tona alongside duplicated tracks/*.tona.
        return build_canonical_project_tree(&raw_main, &BTreeMap::new(), &samples, title_opt);
    }

    let manifest_json = if let Some(m) = parsed_manifest.as_ref() {
        serialize_manifest_pretty(m)?
    } else {
        let ws = TonaWorkspace::from_bare_sources(raw_main.clone(), track_files.clone());
        serialize_manifest_pretty(&ws.manifest)?
    };
    let root_dir_name = sanitize_project_tree_slug(title_opt);

    Ok(ProjectTreeSnapshot {
        root_dir_name,
        main_source: raw_main,
        track_files,
        patch_files,
        manifest_json,
        samples,
    })
}

/// Writes a [`ProjectTreeSnapshot`] to `target_dir` (`main.tona`, `project.json`, `tracks/*.tona`,
/// and `samples/*`), creating parent subdirectories as needed.
///
/// # Errors
/// Returns an error string if any relative path fails validation or filesystem I/O fails.
#[cfg(feature = "std")]
pub fn write_project_tree_to_dir(
    tree: &ProjectTreeSnapshot,
    target_dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(target_dir).map_err(|err| {
        format!(
            "Failed creating project tree directory '{}': {err}",
            target_dir.display()
        )
    })?;
    let mut written = Vec::with_capacity(2 + tree.track_files.len() + tree.samples.len());
    let mut write_file = |rel_path: &str, bytes: &[u8]| -> Result<(), String> {
        let clean_rel = validate_relative_tree_path(rel_path)?;
        let dst = target_dir.join(&clean_rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "Failed creating parent directory '{}': {err}",
                    parent.display()
                )
            })?;
        }
        std::fs::write(&dst, bytes)
            .map_err(|err| format!("Failed writing '{}': {err}", dst.display()))?;
        written.push(dst);
        Ok(())
    };

    write_file(DEFAULT_MASTER_SOURCE, tree.main_source.as_bytes())?;
    write_file(PROJECT_MANIFEST_FILENAME, tree.manifest_json.as_bytes())?;
    for (rel_path, src) in &tree.track_files {
        write_file(rel_path, src.as_bytes())?;
    }
    for (rel_path, json) in &tree.patch_files {
        write_file(rel_path, json.as_bytes())?;
    }
    for (rel_path, sample_bytes) in &tree.samples {
        write_file(rel_path, sample_bytes)?;
    }
    Ok(written)
}

#[cfg(feature = "std")]
fn collect_dir_files_recursive(
    root_dir: &Path,
    subdir_name: &str,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let start = root_dir.join(subdir_name);
    if !start.is_dir() {
        return Ok(());
    }
    let mut stack = alloc::vec![(String::from(subdir_name), start)];
    while let Some((rel_prefix, current_dir)) = stack.pop() {
        let entries = std::fs::read_dir(&current_dir).map_err(|err| {
            format!(
                "Failed reading directory '{}': {err}",
                current_dir.display()
            )
        })?;
        for entry_res in entries {
            let entry = entry_res.map_err(|err| {
                format!(
                    "Failed inspecting entry in '{}': {err}",
                    current_dir.display()
                )
            })?;
            let meta = entry.metadata().map_err(|err| {
                format!(
                    "Failed reading metadata for '{}': {err}",
                    entry.path().display()
                )
            })?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = format!("{rel_prefix}/{name}");
            if meta.is_dir() {
                stack.push((rel, entry.path()));
            } else if meta.is_file() {
                out.push((rel, entry.path()));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(())
}

/// Recursively collects non-empty binary files under `root/<prefix>` into `out` keyed by
/// workspace-relative POSIX path (e.g. `"samples/vox_ref.wav"`, `"frozen/vox.flac"`).
///
/// Missing directories are skipped quietly; unreadable directories or files are logged at
/// `debug` level and skipped so partial asset directories never block host resolution.
#[cfg(feature = "std")]
pub fn collect_asset_subdir_bytes(root: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    let subdir = prefix.trim_end_matches('/');
    let mut entries = Vec::new();
    if let Err(err) = collect_dir_files_recursive(root, subdir, &mut entries) {
        tracing::debug!(root = %root.display(), subdir, error = %err, "Skipping unreadable asset subdir");
        return;
    }
    for (rel, disk_path) in entries {
        match std::fs::read(&disk_path) {
            Ok(bytes) if !bytes.is_empty() => {
                out.insert(rel, bytes);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::debug!(path = %disk_path.display(), error = %err, "Skipping unreadable asset file");
            }
        }
    }
}

/// Reads a `Tona` project directory (`main.tona`, `tracks/*.tona`, optional `project.json`,
/// `samples/*`, and `audio/*`) from disk into a [`ProjectTreeSnapshot`].
///
/// # Errors
/// Returns an error string if `dir` lacks `main.tona` or any file fails to read/validate.
#[cfg(feature = "std")]
pub fn read_project_tree_from_dir(dir: &Path) -> Result<ProjectTreeSnapshot, String> {
    let main_path = if dir.join(DEFAULT_MASTER_SOURCE).is_file() {
        dir.join(DEFAULT_MASTER_SOURCE)
    } else if dir.join(LEGACY_MASTER_SOURCE).is_file() {
        dir.join(LEGACY_MASTER_SOURCE)
    } else {
        return Err(format!(
            "Directory '{}' does not contain '{DEFAULT_MASTER_SOURCE}'",
            dir.display()
        ));
    };
    let main_source = std::fs::read_to_string(&main_path)
        .map_err(|err| format!("Failed reading '{}': {err}", main_path.display()))?;

    let mut track_files = BTreeMap::new();
    let mut track_paths = Vec::new();
    collect_dir_files_recursive(dir, "tracks", &mut track_paths)?;
    for (rel, disk_path) in track_paths {
        if has_tona_source_extension(&rel) {
            let src = std::fs::read_to_string(&disk_path)
                .map_err(|err| format!("Failed reading '{}': {err}", disk_path.display()))?;
            track_files.insert(rel, src);
        }
    }

    let mut patch_files = BTreeMap::new();
    let mut patch_paths = Vec::new();
    collect_dir_files_recursive(dir, "patches", &mut patch_paths)?;
    collect_dir_files_recursive(dir, "models", &mut patch_paths)?;
    collect_dir_files_recursive(dir, "amps", &mut patch_paths)?;
    for (rel, disk_path) in patch_paths {
        if crate::lens::is_workspace_patch_sidecar_key(&rel)
            || crate::lens::is_workspace_nam_model_key(&rel)
        {
            let text = std::fs::read_to_string(&disk_path)
                .map_err(|err| format!("Failed reading '{}': {err}", disk_path.display()))?;
            patch_files.insert(rel, text);
        }
    }

    let mut samples = BTreeMap::new();
    let mut sample_paths = Vec::new();
    collect_dir_files_recursive(dir, "samples", &mut sample_paths)?;
    collect_dir_files_recursive(dir, "audio", &mut sample_paths)?;
    collect_dir_files_recursive(dir, "frozen", &mut sample_paths)?;
    for (rel, disk_path) in sample_paths {
        let bytes = std::fs::read(&disk_path)
            .map_err(|err| format!("Failed reading sample '{}': {err}", disk_path.display()))?;
        samples.insert(rel, bytes);
    }

    let manifest_path = dir.join(PROJECT_MANIFEST_FILENAME);
    let manifest_json = if manifest_path.is_file() {
        let raw = std::fs::read_to_string(&manifest_path)
            .map_err(|err| format!("Failed reading '{}': {err}", manifest_path.display()))?;
        let parsed: ProjectManifest = serde_json::from_str(&raw)
            .map_err(|err| format!("Invalid '{}': {err}", manifest_path.display()))?;
        serialize_manifest_pretty(&parsed)?
    } else {
        let ws = TonaWorkspace::from_bare_sources(main_source.clone(), track_files.clone());
        serialize_manifest_pretty(&ws.manifest)?
    };

    let dir_name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    let root_dir_name = sanitize_project_tree_slug(dir_name.as_deref());

    Ok(ProjectTreeSnapshot {
        root_dir_name,
        main_source,
        track_files,
        patch_files,
        manifest_json,
        samples,
    })
}

/// RAII temporary directory cleaned up automatically when dropped.
#[cfg(feature = "std")]
#[derive(Debug)]
pub struct TempProjectDirGuard {
    path: PathBuf,
}

#[cfg(feature = "std")]
impl TempProjectDirGuard {
    fn create(prefix: &str) -> Result<Self, String> {
        let pid = std::process::id();
        let seq = TEMP_PROJECT_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}_{pid}_{seq}"));
        std::fs::create_dir_all(&dir).map_err(|err| {
            format!(
                "Failed creating temporary staging directory '{}': {err}",
                dir.display()
            )
        })?;
        Ok(Self { path: dir })
    }

    /// Filesystem path of the temporary directory.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(feature = "std")]
impl Drop for TempProjectDirGuard {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.path) {
            tracing::debug!(
                path = %self.path.display(),
                error = %err,
                "Failed cleaning up temporary project tree directory"
            );
        }
    }
}

/// Compiled output and normalized project tree loaded from any supported CLI input path.
#[cfg(feature = "std")]
#[derive(Debug)]
pub struct LoadedTonaInput {
    /// Human-readable input label (filename or directory name).
    pub display_name: String,
    /// Detected input format (`ScriptFile`, `ProjectDirectory`, `ProjectTreeZip`, `SeekableBundleV3`).
    pub kind: TonaInputKind,
    /// Compilation diagnostics and optional [`crate::types::CompiledGraph`].
    pub compile_result: crate::types::CompileResult,
    /// Canonical multi-file tree ready for `--export-tree`, `--export-tree-zip`, or `--join-script`.
    pub tree: ProjectTreeSnapshot,
    staged_temp_dir: Option<TempProjectDirGuard>,
}

#[cfg(feature = "std")]
impl LoadedTonaInput {
    /// Returns the staged temporary directory root if unpacked from a `.zip` or `.tona` bundle.
    #[must_use]
    pub fn root_dir(&self) -> Option<&Path> {
        self.staged_temp_dir.as_ref().map(TempProjectDirGuard::path)
    }
}

/// Loads and compiles a `.tona` script, a project directory (`<dir>/main.tona`), a project tree
/// `.zip` archive, or a binary `.tona` V3 seekable bundle (`b"TONA\0\x03"`).
///
/// # Errors
/// Returns an error string if the input path cannot be read or unpacked.
#[cfg(feature = "std")]
pub fn load_and_compile_input_path(path: &Path) -> Result<LoadedTonaInput, String> {
    let display_name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );

    if path.is_dir() {
        let tree = read_project_tree_from_dir(path)?;
        let compile_result = crate::compile_with_base_dir(&tree.main_source, path);
        return Ok(LoadedTonaInput {
            display_name,
            kind: TonaInputKind::ProjectDirectory,
            compile_result,
            tree,
            staged_temp_dir: None,
        });
    }

    let raw_bytes = std::fs::read(path)
        .map_err(|err| format!("Error reading file '{}': {err}", path.display()))?;

    if is_tona_bundle_v3_bytes(&raw_bytes) {
        let tree = unpack_tona_bundle_v3_to_tree(&raw_bytes)?;
        let temp_guard = TempProjectDirGuard::create("tona_v3_render")?;
        write_project_tree_to_dir(&tree, temp_guard.path())?;
        let compile_result = crate::compile_with_base_dir(&tree.main_source, temp_guard.path());
        return Ok(LoadedTonaInput {
            display_name,
            kind: TonaInputKind::SeekableBundleV3,
            compile_result,
            tree,
            staged_temp_dir: Some(temp_guard),
        });
    }

    if is_zip_archive_bytes(&raw_bytes) {
        let tree = unpack_project_tree_zip(&raw_bytes)?;
        let temp_guard = TempProjectDirGuard::create("tona_zip_render")?;
        write_project_tree_to_dir(&tree, temp_guard.path())?;
        let compile_result = crate::compile_with_base_dir(&tree.main_source, temp_guard.path());
        return Ok(LoadedTonaInput {
            display_name,
            kind: TonaInputKind::ProjectTreeZip,
            compile_result,
            tree,
            staged_temp_dir: Some(temp_guard),
        });
    }

    let script_code = String::from_utf8(raw_bytes)
        .map_err(|err| format!("Error decoding '{}' as UTF-8: {err}", path.display()))?;
    let base_dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let compile_result = crate::compile_with_base_dir(&script_code, base_dir);

    let file_stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let is_main_entry = path
        .file_name()
        .is_some_and(|n| n == DEFAULT_MASTER_SOURCE || n == LEGACY_MASTER_SOURCE);
    let tree = if is_main_entry && !discover_tracks_from_main_imports(&script_code).is_empty() {
        read_project_tree_from_dir(base_dir)?
    } else {
        let mut sibling_samples = BTreeMap::new();
        let mut sample_paths = Vec::new();
        if let Err(err) = collect_dir_files_recursive(base_dir, "samples", &mut sample_paths) {
            tracing::debug!(error = %err, "Skipping optional sibling samples/ scan");
        }
        for (rel, disk_path) in sample_paths {
            match std::fs::read(&disk_path) {
                Ok(bytes) => {
                    sibling_samples.insert(rel, bytes);
                }
                Err(err) => {
                    tracing::debug!(path = %disk_path.display(), error = %err, "Skipping unreadable sibling sample");
                }
            }
        }
        match build_canonical_project_tree(
            &script_code,
            &BTreeMap::new(),
            &sibling_samples,
            file_stem.as_deref(),
        ) {
            Ok(built) => built,
            Err(err) => {
                tracing::debug!(error = %err, "Keeping single-file snapshot because lane split failed");
                let ws = TonaWorkspace::from_bare_sources(script_code, BTreeMap::new());
                ProjectTreeSnapshot {
                    root_dir_name: sanitize_project_tree_slug(file_stem.as_deref()),
                    main_source: ws.master_source,
                    track_files: BTreeMap::new(),
                    patch_files: BTreeMap::new(),
                    manifest_json: serialize_manifest_pretty(&ws.manifest)?,
                    samples: sibling_samples,
                }
            }
        }
    };

    Ok(LoadedTonaInput {
        display_name,
        kind: TonaInputKind::ScriptFile,
        compile_result,
        tree,
        staged_temp_dir: None,
    })
}
