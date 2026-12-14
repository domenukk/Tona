//! Portable self-contained `.zip` patch bundles for browser `mem://` audio assets.
//!
//! Layout matches desktop `collect_project_assets` (`patch.json` + `assets/<filename>`),
//! so bundles exported from `TonaRack` Web unzip cleanly for desktop use and manually zipped
//! desktop `collect_and_save` project folders upload seamlessly on Web.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Write},
    path::PathBuf,
};

use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::{
    load::{MAX_PATCH_JSON_BYTES, parse_state_json_with_title},
    save::{PATCH_ASSET_PARAM_KEYS, SavedProjectEnvelope, sanitize_download_stem},
    user_library::DEFAULT_UNTITLED_PATCH_NAME,
};
use crate::core::{module::ModuleRegistry, state::TonaRackState};

/// Canonical manifest filename inside a `TonaRack` patch bundle archive.
pub const PATCH_BUNDLE_JSON_ENTRY: &str = "patch.json";
/// Subdirectory storing collected audio assets inside a patch bundle archive.
pub const PATCH_BUNDLE_ASSETS_DIR: &str = "assets";
/// File extension for portable `TonaRack` patch bundles.
pub const PATCH_BUNDLE_EXT: &str = "zip";
/// MIME type for portable `TonaRack` patch bundle downloads.
pub const PATCH_BUNDLE_MIME: &str = "application/zip";
/// Upper bound on compressed patch bundle size accepted on upload (`128 MiB`).
pub const MAX_PATCH_BUNDLE_BYTES: usize = 128 * 1024 * 1024;
/// Upper bound on ZIP archive entries to guard against archive bombs.
pub const MAX_PATCH_BUNDLE_ENTRIES: usize = 128;
/// Upper bound on any single extracted asset entry (`64 MiB`).
pub const MAX_PATCH_BUNDLE_ENTRY_BYTES: usize = 64 * 1024 * 1024;
/// Upper bound on total uncompressed bytes extracted from a bundle (`192 MiB`).
pub const MAX_PATCH_BUNDLE_TOTAL_UNCOMPRESSED_BYTES: usize = 192 * 1024 * 1024;

const MEM_URI_PREFIX: &str = "mem://";
const ZIP_LOCAL_FILE_MAGIC: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
const UNIX_FILE_TYPE_MASK: u32 = 0o170_000;
const UNIX_SYMLINK_MODE: u32 = 0o120_000;
const ALREADY_COMPRESSED_EXTS: [&str; 6] = ["flac", "ogg", "mp3", "aac", "m4a", "opus"];
const DEFAULT_ASSET_STEM: &str = "sample";
const FALLBACK_ASSET_EXT: &str = "bin";
const MAX_EXT_CHARS: usize = 12;

/// Returns `true` when `data` begins with the PKZIP local-file magic header (`PK\x03\x04`).
#[must_use]
pub fn is_patch_bundle_zip(data: &[u8]) -> bool {
    data.starts_with(&ZIP_LOCAL_FILE_MAGIC)
}

/// Derives a sanitized `.zip` bundle filename from a patch title.
#[must_use]
pub fn derived_patch_bundle_filename(title: &str) -> String {
    format!("{}.{PATCH_BUNDLE_EXT}", sanitize_download_stem(title))
}

/// Result of packing a `TonaRack` patch and its in-memory `mem://` audio assets into a `.zip`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedPatchBundle {
    pub zip_bytes: Vec<u8>,
    pub bundled_count: usize,
    pub missing_count: usize,
}

/// Single audio asset extracted from an uploaded `.zip` patch bundle and assigned a fresh `mem://` UUID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredMemFile {
    pub uuid: String,
    pub display_name: String,
    pub bytes: Vec<u8>,
}

/// Result of unpacking a portable `.zip` patch bundle for loading into the browser session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnpackedPatchBundle {
    pub patch_json: String,
    pub restored_files: Vec<RestoredMemFile>,
}

/// Formats a concise user-facing status toast after downloading a portable `.zip` patch bundle.
#[must_use]
pub fn build_bundle_download_toast_message(
    filename: &str,
    bundled_count: usize,
    missing_count: usize,
) -> String {
    let noun = if bundled_count == 1 {
        "audio file"
    } else {
        "audio files"
    };
    if missing_count > 0 {
        format!(
            "Downloaded: {filename} ({bundled_count} {noun} bundled, {missing_count} unavailable)"
        )
    } else {
        format!("Downloaded: {filename} ({bundled_count} {noun} bundled)")
    }
}

fn sniff_audio_extension(bytes: &[u8]) -> &'static str {
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE" {
        return "wav";
    }
    if bytes.starts_with(b"fLaC") {
        return "flac";
    }
    if bytes.starts_with(b"OggS") {
        return "ogg";
    }
    if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
    {
        return "mp3";
    }
    if bytes.len() >= 12 && bytes.starts_with(b"FORM") && &bytes[8..12] == b"AIFF" {
        return "aiff";
    }
    FALLBACK_ASSET_EXT
}

fn build_unique_asset_entry_name(
    raw_name: Option<&str>,
    bytes: &[u8],
    used_names: &mut BTreeSet<String>,
) -> String {
    let base_leaf = raw_name
        .and_then(|n| n.rsplit(['/', '\\']).next())
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let (raw_stem, raw_ext) = match base_leaf {
        Some(leaf) => match leaf.rsplit_once('.') {
            Some((s, e))
                if !s.is_empty()
                    && !e.is_empty()
                    && e.len() <= MAX_EXT_CHARS
                    && e.chars().all(|c| c.is_ascii_alphanumeric()) =>
            {
                (s, e.to_ascii_lowercase())
            }
            _ => (leaf, sniff_audio_extension(bytes).to_string()),
        },
        None => (DEFAULT_ASSET_STEM, sniff_audio_extension(bytes).to_string()),
    };
    let clean_stem = sanitize_download_stem(raw_stem);
    let mut candidate = format!("{PATCH_BUNDLE_ASSETS_DIR}/{clean_stem}.{raw_ext}");
    let mut suffix = 2usize;
    while used_names.contains(&candidate) {
        candidate = format!("{PATCH_BUNDLE_ASSETS_DIR}/{clean_stem}_{suffix}.{raw_ext}");
        suffix += 1;
    }
    used_names.insert(candidate.clone());
    candidate
}

fn compression_method_for_entry(entry_path: &str) -> CompressionMethod {
    let ext = entry_path.rsplit_once('.').map(|(_, e)| e);
    if ext.is_some_and(|e| {
        ALREADY_COMPRESSED_EXTS
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    }) {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

fn normalize_safe_zip_path(raw: &str) -> Result<String, String> {
    if raw.contains('\\') || raw.starts_with('/') {
        return Err(format!("Unsafe archive entry path: '{raw}'"));
    }
    let mut parts = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains('\0') {
            return Err(format!("Path traversal blocked in archive entry: '{raw}'"));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(String::from("Empty archive entry path"));
    }
    Ok(parts.join("/"))
}

fn normalize_patch_asset_lookup_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.starts_with(MEM_URI_PREFIX) || trimmed.starts_with('/') {
        return None;
    }
    let stripped = trimmed.strip_prefix("./").unwrap_or(&trimmed);
    let mut parts = Vec::new();
    for seg in stripped.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Packs `state` and all resolvable `mem://<uuid>` assets into a self-contained `.zip` archive.
///
/// Archive layout is `patch.json` + `assets/<sanitized_name>`. Live `mem://` references in `state`
/// are restored verbatim before returning so the running session stays unaffected.
///
/// # Errors
/// Returns an error string if JSON serialization or ZIP writing fails.
pub fn pack_patch_bundle_zip<'a, F>(
    title: &str,
    state: &mut TonaRackState,
    mut lookup_mem: F,
) -> Result<PackedPatchBundle, String>
where
    F: FnMut(&str) -> Option<(&'a [u8], Option<&'a str>)>,
{
    let mut uuid_to_entry: BTreeMap<String, String> = BTreeMap::new();
    let mut entry_payloads: Vec<(String, &'a [u8])> = Vec::new();
    let mut missing_uuids: BTreeSet<String> = BTreeSet::new();
    let mut used_names: BTreeSet<String> = BTreeSet::new();
    let mut saved_file_paths: Vec<(uuid::Uuid, PathBuf)> = Vec::new();
    let mut saved_param_paths: Vec<(uuid::Uuid, &'static str, String)> = Vec::new();

    let mut resolve_mem_uri = |uri: &str| -> Option<String> {
        let uuid = uri.strip_prefix(MEM_URI_PREFIX)?;
        if let Some(existing) = uuid_to_entry.get(uuid) {
            return Some(existing.clone());
        }
        if missing_uuids.contains(uuid) {
            return None;
        }
        match lookup_mem(uuid) {
            Some((bytes, display_name)) if !bytes.is_empty() => {
                let entry_name =
                    build_unique_asset_entry_name(display_name, bytes, &mut used_names);
                uuid_to_entry.insert(uuid.to_string(), entry_name.clone());
                entry_payloads.push((entry_name.clone(), bytes));
                Some(entry_name)
            }
            _ => {
                missing_uuids.insert(uuid.to_string());
                None
            }
        }
    };

    for (&node_id, node_data) in &mut state.nodes {
        let current_meta = node_data
            .metadata
            .get::<crate::core::metadata::FilePath>()
            .map(|p| p.0.clone());
        if let Some(orig_path) = current_meta {
            let as_str = orig_path.to_string_lossy();
            if let Some(rel_entry) = resolve_mem_uri(&as_str) {
                saved_file_paths.push((node_id, orig_path));
                node_data
                    .metadata
                    .insert(crate::core::metadata::FilePath(PathBuf::from(rel_entry)));
            }
        }
        for key in PATCH_ASSET_PARAM_KEYS {
            if let Some(orig_val) = node_data.state.get_string_parameter(key)
                && let Some(rel_entry) = resolve_mem_uri(&orig_val)
            {
                saved_param_paths.push((node_id, key, orig_val));
                node_data.state.set_string_parameter(key, &rel_entry);
            }
        }
    }

    let envelope = SavedProjectEnvelope {
        name: title,
        version: env!("CARGO_PKG_VERSION"),
        data: state,
    };
    let json_result = serde_json::to_string_pretty(&envelope)
        .map_err(|err| format!("Failed serializing patch bundle manifest: {err}"));

    for (node_id, orig_path) in saved_file_paths {
        if let Some(node_data) = state.nodes.get_mut(&node_id) {
            node_data
                .metadata
                .insert(crate::core::metadata::FilePath(orig_path));
        }
    }
    for (node_id, key, orig_val) in saved_param_paths {
        if let Some(node_data) = state.nodes.get_mut(&node_id) {
            node_data.state.set_string_parameter(key, &orig_val);
        }
    }

    let patch_json = json_result?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let json_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .start_file(PATCH_BUNDLE_JSON_ENTRY, json_opts)
        .map_err(|err| format!("ZIP start '{PATCH_BUNDLE_JSON_ENTRY}': {err}"))?;
    writer
        .write_all(patch_json.as_bytes())
        .map_err(|err| format!("ZIP write '{PATCH_BUNDLE_JSON_ENTRY}': {err}"))?;

    for (entry_name, bytes) in &entry_payloads {
        let opts = SimpleFileOptions::default()
            .compression_method(compression_method_for_entry(entry_name));
        writer
            .start_file(entry_name, opts)
            .map_err(|err| format!("ZIP start '{entry_name}': {err}"))?;
        writer
            .write_all(bytes)
            .map_err(|err| format!("ZIP write '{entry_name}': {err}"))?;
    }

    let cursor = writer
        .finish()
        .map_err(|err| format!("ZIP finish error: {err}"))?;
    Ok(PackedPatchBundle {
        zip_bytes: cursor.into_inner(),
        bundled_count: entry_payloads.len(),
        missing_count: missing_uuids.len(),
    })
}

/// If a saved preset JSON string references `mem://` URIs that are present in `lookup_mem`,
/// returns a self-contained `.zip` bundle; otherwise returns `Ok(None)` so plain `.json` is used.
///
/// # Errors
/// Returns an error string if the preset JSON or ZIP serialization fails.
pub fn pack_saved_json_with_mem_assets<'a, F>(
    json: &str,
    registry: &ModuleRegistry,
    fallback_title: &str,
    lookup_mem: F,
) -> Result<Option<PackedPatchBundle>, String>
where
    F: FnMut(&str) -> Option<(&'a [u8], Option<&'a str>)>,
{
    if !json.contains(MEM_URI_PREFIX) {
        return Ok(None);
    }
    let (mut state, title_opt) = parse_state_json_with_title(json, registry)?;
    let title = match title_opt.as_deref() {
        Some(t) if !t.trim().is_empty() => t,
        _ => fallback_title,
    };
    let packed = pack_patch_bundle_zip(title, &mut state, lookup_mem)?;
    if packed.bundled_count > 0 {
        Ok(Some(packed))
    } else {
        Ok(None)
    }
}

/// Unpacks a portable `.zip` patch bundle with strict size, entry-count, symlink, and
/// path-traversal checks, assigning fresh `mem://<uuid>` URIs for every extracted asset.
///
/// Supports both root-level (`patch.json`) and single-folder (`<dir>/patch.json`) archives.
///
/// # Errors
/// Returns a user-facing error if the archive is malformed, unsafe, oversized, or missing `patch.json`.
pub fn unpack_patch_bundle_zip(
    raw_bytes: &[u8],
    registry: &ModuleRegistry,
) -> Result<UnpackedPatchBundle, String> {
    if raw_bytes.len() > MAX_PATCH_BUNDLE_BYTES {
        let max_mib = MAX_PATCH_BUNDLE_BYTES / (1024 * 1024);
        return Err(format!("Patch bundle too large (max {max_mib} MiB)"));
    }
    let mut archive = ZipArchive::new(Cursor::new(raw_bytes))
        .map_err(|err| format!("Invalid patch .zip archive: {err}"))?;
    if archive.len() > MAX_PATCH_BUNDLE_ENTRIES {
        return Err(format!(
            "Patch bundle has too many files ({}, max {MAX_PATCH_BUNDLE_ENTRIES})",
            archive.len()
        ));
    }

    let mut raw_entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total_uncompressed: usize = 0;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|err| format!("Failed reading ZIP entry #{idx}: {err}"))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|err| format!("Invalid ZIP entry name #{idx}: {err}"))?
            .into_owned();
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & UNIX_FILE_TYPE_MASK) == UNIX_SYMLINK_MODE)
        {
            return Err(format!(
                "Symlinks are not allowed in patch bundle: '{raw_name}'"
            ));
        }
        let norm_path = normalize_safe_zip_path(&raw_name)?;
        let is_manifest = norm_path == PATCH_BUNDLE_JSON_ENTRY
            || norm_path.ends_with(&format!("/{PATCH_BUNDLE_JSON_ENTRY}"));
        let entry_cap = if is_manifest {
            MAX_PATCH_JSON_BYTES
        } else {
            MAX_PATCH_BUNDLE_ENTRY_BYTES
        };
        let mut buf = Vec::new();
        entry
            .take((entry_cap as u64).saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|err| format!("Failed reading archive entry '{norm_path}': {err}"))?;
        if buf.len() > entry_cap {
            return Err(format!(
                "Archive entry '{norm_path}' exceeds maximum allowed size"
            ));
        }
        total_uncompressed = total_uncompressed.saturating_add(buf.len());
        if total_uncompressed > MAX_PATCH_BUNDLE_TOTAL_UNCOMPRESSED_BYTES {
            return Err(String::from(
                "Patch bundle uncompressed size exceeds safety limit",
            ));
        }
        raw_entries.insert(norm_path, buf);
    }

    let manifest_key = if raw_entries.contains_key(PATCH_BUNDLE_JSON_ENTRY) {
        PATCH_BUNDLE_JSON_ENTRY.to_string()
    } else {
        let mut candidates: Vec<String> = raw_entries
            .keys()
            .filter(|k| {
                k.split('/').count() == 2 && k.ends_with(&format!("/{PATCH_BUNDLE_JSON_ENTRY}"))
            })
            .cloned()
            .collect();
        if candidates.len() != 1 {
            return Err(format!(
                "Patch bundle must contain '{PATCH_BUNDLE_JSON_ENTRY}'"
            ));
        }
        candidates.remove(0)
    };

    let root_prefix = manifest_key
        .strip_suffix(PATCH_BUNDLE_JSON_ENTRY)
        .map(str::to_string);
    let manifest_bytes = raw_entries
        .remove(&manifest_key)
        .ok_or_else(|| format!("Missing '{PATCH_BUNDLE_JSON_ENTRY}' in archive"))?;
    let manifest_str = String::from_utf8(manifest_bytes)
        .map_err(|err| format!("'{PATCH_BUNDLE_JSON_ENTRY}' is not valid UTF-8: {err}"))?;

    let mut rel_entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (full_path, bytes) in raw_entries {
        let stripped = match root_prefix.as_deref() {
            Some(prefix) if !prefix.is_empty() => match full_path.strip_prefix(prefix) {
                Some(rest) => rest.to_string(),
                None => full_path,
            },
            _ => full_path,
        };
        rel_entries.insert(stripped, bytes);
    }

    let (mut state, title_opt) = parse_state_json_with_title(&manifest_str, registry)?;
    let mut restored_by_path: BTreeMap<String, String> = BTreeMap::new();
    let mut restored_files: Vec<RestoredMemFile> = Vec::new();

    let mut assign_mem_uri = |raw_ref: &str| -> Option<String> {
        let rel_key = normalize_patch_asset_lookup_key(raw_ref)?;
        if let Some(existing_uri) = restored_by_path.get(&rel_key) {
            return Some(existing_uri.clone());
        }
        let bytes = rel_entries.remove(&rel_key)?;
        let uuid = uuid::Uuid::new_v4().to_string();
        let display_name = rel_key
            .rsplit('/')
            .next()
            .map_or_else(|| rel_key.clone(), str::to_string);
        let mem_uri = format!("{MEM_URI_PREFIX}{uuid}");
        restored_by_path.insert(rel_key, mem_uri.clone());
        restored_files.push(RestoredMemFile {
            uuid,
            display_name,
            bytes,
        });
        Some(mem_uri)
    };

    for node_data in state.nodes.values_mut() {
        let meta_str = node_data
            .metadata
            .get::<crate::core::metadata::FilePath>()
            .map(|p| p.0.to_string_lossy().into_owned());
        if let Some(orig) = meta_str
            && let Some(mem_uri) = assign_mem_uri(&orig)
        {
            node_data
                .metadata
                .insert(crate::core::metadata::FilePath(PathBuf::from(mem_uri)));
        }
        for key in PATCH_ASSET_PARAM_KEYS {
            if let Some(orig) = node_data.state.get_string_parameter(key)
                && let Some(mem_uri) = assign_mem_uri(&orig)
            {
                node_data.state.set_string_parameter(key, &mem_uri);
            }
        }
    }

    let title = match title_opt.as_deref() {
        Some(t) if !t.trim().is_empty() => t,
        _ => DEFAULT_UNTITLED_PATCH_NAME,
    };
    let rewritten = SavedProjectEnvelope {
        name: title,
        version: env!("CARGO_PKG_VERSION"),
        data: &state,
    };
    let patch_json = serde_json::to_string(&rewritten)
        .map_err(|err| format!("Failed re-serializing unpacked patch: {err}"))?;
    Ok(UnpackedPatchBundle {
        patch_json,
        restored_files,
    })
}

#[cfg(test)]
mod tests {
    use bevy::prelude::Vec2;
    use uuid::Uuid;

    use super::*;
    use crate::core::{
        module::ModuleRegistry,
        state::{NodeData, NodeMetadata, NodeState},
    };

    fn test_registry() -> ModuleRegistry {
        let mut reg = ModuleRegistry::default();
        crate::register_default_modules(&mut reg);
        reg
    }

    fn insert_sampler(state: &mut TonaRackState, id: u128, sample_path: &str) -> Uuid {
        let uuid = Uuid::from_u128(id);
        let mut sampler_state = crate::modules::sampler::SamplerModuleState::default();
        sampler_state.set_string_parameter("sample_path", sample_path);
        state.nodes.insert(
            uuid,
            NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::new(sampler_state),
                metadata: NodeMetadata::default(),
            },
        );
        uuid
    }

    fn insert_convolution(state: &mut TonaRackState, id: u128, ir_path: &str) -> Uuid {
        let uuid = Uuid::from_u128(id);
        state.nodes.insert(
            uuid,
            NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::new(audio_engine::modules::convolution::ConvolutionState {
                    mix: 0.65,
                    ir_path: Some(ir_path.to_string()),
                }),
                metadata: NodeMetadata::default(),
            },
        );
        uuid
    }

    #[test]
    fn pack_and_unpack_roundtrips_shared_mem_wav_and_convolution_ir() {
        let registry = test_registry();
        let mut state = TonaRackState::default();
        let wav_uuid = "11111111-1111-4111-8111-111111111111";
        let ir_uuid = "22222222-2222-4222-8222-222222222222";
        let missing_uuid = "33333333-3333-4333-8333-333333333333";
        let wav_bytes = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00testwav".to_vec();
        let flac_bytes = b"fLaC\x00\x00\x00\x22testflacir".to_vec();

        let wav_uri = format!("{MEM_URI_PREFIX}{wav_uuid}");
        let ir_uri = format!("{MEM_URI_PREFIX}{ir_uuid}");
        let missing_uri = format!("{MEM_URI_PREFIX}{missing_uuid}");
        let sampler_a = insert_sampler(&mut state, 1, &wav_uri);
        let sampler_b = insert_sampler(&mut state, 2, &wav_uri);
        let conv = insert_convolution(&mut state, 3, &ir_uri);
        let sampler_missing = insert_sampler(&mut state, 4, &missing_uri);

        let packed = pack_patch_bundle_zip("Velvet Tape", &mut state, |uuid| {
            if uuid == wav_uuid {
                Some((wav_bytes.as_slice(), Some("warm kick.wav")))
            } else if uuid == ir_uuid {
                Some((flac_bytes.as_slice(), Some("spring_hall.flac")))
            } else {
                None
            }
        })
        .expect("pack bundle");

        assert!(is_patch_bundle_zip(&packed.zip_bytes));
        assert_eq!(packed.bundled_count, 2, "shared WAV must be deduplicated");
        assert_eq!(packed.missing_count, 1);

        // Live state must keep its original mem:// URIs untouched.
        assert_eq!(
            state
                .nodes
                .get(&sampler_a)
                .expect("sampler_a")
                .state
                .get_string_parameter("sample_path")
                .as_deref(),
            Some(wav_uri.as_str())
        );

        let archive = ZipArchive::new(Cursor::new(&packed.zip_bytes)).expect("open zip");
        assert_eq!(archive.len(), 3);

        let unpacked = unpack_patch_bundle_zip(&packed.zip_bytes, &registry).expect("unpack");
        assert_eq!(unpacked.restored_files.len(), 2);
        let (reloaded, title) =
            parse_state_json_with_title(&unpacked.patch_json, &registry).expect("parse reloaded");
        assert_eq!(title.as_deref(), Some("Velvet Tape"));

        let path_a = reloaded
            .nodes
            .get(&sampler_a)
            .expect("sampler_a")
            .state
            .get_string_parameter("sample_path")
            .expect("path_a");
        let path_b = reloaded
            .nodes
            .get(&sampler_b)
            .expect("sampler_b")
            .state
            .get_string_parameter("sample_path")
            .expect("path_b");
        assert_eq!(
            path_a, path_b,
            "shared asset must share restored mem:// UUID"
        );
        assert!(path_a.starts_with(MEM_URI_PREFIX));
        assert_ne!(path_a, wav_uri, "restored UUID must be freshly allocated");

        let restored_ir = reloaded
            .nodes
            .get(&conv)
            .expect("conv")
            .state
            .get_string_parameter("ir_path")
            .expect("ir_path");
        let ir_file = unpacked
            .restored_files
            .iter()
            .find(|f| format!("{MEM_URI_PREFIX}{}", f.uuid) == restored_ir)
            .expect("restored ir bytes");
        assert_eq!(ir_file.bytes, flac_bytes);
        assert_eq!(ir_file.display_name, "spring_hall.flac");

        assert_eq!(
            reloaded
                .nodes
                .get(&sampler_missing)
                .expect("sampler_missing")
                .state
                .get_string_parameter("sample_path")
                .as_deref(),
            Some(missing_uri.as_str()),
            "missing mem:// asset URI must stay unchanged when absent from store"
        );
    }

    #[test]
    fn unpack_accepts_single_root_folder_desktop_zip() {
        let registry = test_registry();
        let mut state = TonaRackState::default();
        let sampler = insert_sampler(&mut state, 10, "assets/snare.wav");
        let json = serde_json::to_string(&SavedProjectEnvelope {
            name: "Desktop Collected",
            version: "0.1.0",
            data: &state,
        })
        .expect("serialize");
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer
            .start_file("my_proj/patch.json", opts)
            .expect("start json");
        writer.write_all(json.as_bytes()).expect("write json");
        writer
            .start_file("my_proj/assets/snare.wav", opts)
            .expect("start wav");
        writer.write_all(b"RIFFsnare").expect("write wav");
        let zip_bytes = writer.finish().expect("finish").into_inner();

        let unpacked = unpack_patch_bundle_zip(&zip_bytes, &registry).expect("unpack rooted zip");
        assert_eq!(unpacked.restored_files.len(), 1);
        assert_eq!(unpacked.restored_files[0].bytes, b"RIFFsnare");
        let (reloaded, _) =
            parse_state_json_with_title(&unpacked.patch_json, &registry).expect("parse reloaded");
        let expected_uri = format!("{MEM_URI_PREFIX}{}", unpacked.restored_files[0].uuid);
        assert_eq!(
            reloaded
                .nodes
                .get(&sampler)
                .expect("sampler")
                .state
                .get_string_parameter("sample_path")
                .as_deref(),
            Some(expected_uri.as_str())
        );
    }

    #[test]
    fn unpack_rejects_path_traversal_and_missing_manifest() {
        let registry = test_registry();
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer
            .start_file("../escape.wav", opts)
            .expect("start traversal");
        writer.write_all(b"bad").expect("write");
        let bad_zip = writer.finish().expect("finish").into_inner();
        let err = unpack_patch_bundle_zip(&bad_zip, &registry).expect_err("must reject traversal");
        assert!(err.contains("traversal") || err.contains("Unsafe"), "{err}");

        let mut empty_writer = ZipWriter::new(Cursor::new(Vec::new()));
        empty_writer
            .start_file("assets/orphan.wav", opts)
            .expect("start orphan");
        empty_writer.write_all(b"wav").expect("write");
        let no_manifest = empty_writer.finish().expect("finish").into_inner();
        let err2 =
            unpack_patch_bundle_zip(&no_manifest, &registry).expect_err("must reject no manifest");
        assert!(err2.contains(PATCH_BUNDLE_JSON_ENTRY), "{err2}");
    }
}
