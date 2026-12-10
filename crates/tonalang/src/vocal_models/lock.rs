//! Local neural vocal model lock capture and locked-digest verification.
//!
//! Reads `flm-get`'s `.flm_verified.json` manifest when present and hashes any remaining
//! non-LFS files (such as `tokenizer.json`) with `sha2::Sha256` so `AudioLockManifest` captures
//! complete SHA-256 coverage for every required model file.

use alloc::{collections::BTreeMap, string::String, vec::Vec};
use std::path::Path;

use audio_engine::dsp::vocal_synth::{
    resolve_local_pocket_tts_model, resolve_local_techsinger_svs_model,
};
use serde::Deserialize;

use super::{
    SHA256_HEX_LEN, VocalModelError, VocalModelKind, sha256_hex, should_download_repo_entry,
    verify_sha256_hex, vocal_model_spec,
};
use crate::workspace::LockedVocalModel;

const FLM_VERIFIED_MANIFEST_FILENAME: &str = ".flm_verified.json";

#[derive(Debug, Deserialize)]
struct FlmVerifiedDigest {
    algo: String,
    hex: String,
}

#[derive(Debug, Deserialize)]
struct FlmVerifiedFileEntry {
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    digest: Option<FlmVerifiedDigest>,
}

#[derive(Debug, Deserialize)]
struct FlmVerifiedManifestFile {
    #[serde(default)]
    files: BTreeMap<String, FlmVerifiedFileEntry>,
}

fn resolve_local_model_dir(kind: VocalModelKind) -> Option<std::path::PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let ckpt_path = match kind {
        VocalModelKind::PocketTts => resolve_local_pocket_tts_model()?,
        VocalModelKind::TechSingerSvs => resolve_local_techsinger_svs_model()?,
    };
    ckpt_path.parent().map(Path::to_path_buf)
}

fn load_flm_verified_sha256s(kind: VocalModelKind, model_dir: &Path) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let manifest_path = model_dir.join(FLM_VERIFIED_MANIFEST_FILENAME);
    if !manifest_path.is_file() {
        return files;
    }
    let raw = match std::fs::read_to_string(&manifest_path) {
        Ok(raw) => raw,
        Err(err) => {
            tracing::debug!(
                path = %manifest_path.display(),
                error = %err,
                "Could not read .flm_verified.json; hashing local files directly"
            );
            return files;
        }
    };
    let parsed = match serde_json::from_str::<FlmVerifiedManifestFile>(&raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::debug!(
                path = %manifest_path.display(),
                error = %err,
                "Could not parse .flm_verified.json; hashing local files directly"
            );
            return files;
        }
    };
    for (rel_path, entry) in parsed.files {
        if !should_download_repo_entry(kind, &rel_path) {
            continue;
        }
        let sha = entry
            .digest
            .filter(|d| d.algo.eq_ignore_ascii_case("sha256"))
            .map(|d| d.hex)
            .or(entry.sha256);
        if let Some(hex) = sha {
            let clean = hex.trim().to_ascii_lowercase();
            if clean.len() == SHA256_HEX_LEN {
                files.insert(rel_path, clean);
            }
        }
    }
    files
}

/// Captures a [`LockedVocalModel`] from a locally installed vocal model cache.
///
/// Reuses `flm-get`'s `.flm_verified.json` SHA-256 digests when present and hashes any remaining
/// local model files with `sha2::Sha256`. Returns `None` when `kind` is not cached locally.
#[must_use]
pub fn capture_local_vocal_model_lock(kind: VocalModelKind) -> Option<LockedVocalModel> {
    let model_dir = resolve_local_model_dir(kind)?;
    let spec = vocal_model_spec(kind);
    let mut files = load_flm_verified_sha256s(kind, &model_dir);

    for file_spec in &spec.files {
        if files.contains_key(&file_spec.rel_path) {
            continue;
        }
        let disk_path = model_dir.join(&file_spec.rel_path);
        if !disk_path.is_file() {
            continue;
        }
        match std::fs::read(&disk_path) {
            Ok(bytes) => {
                files.insert(file_spec.rel_path.clone(), sha256_hex(&bytes));
            }
            Err(err) => {
                tracing::warn!(
                    path = %disk_path.display(),
                    error = %err,
                    "Failed hashing vocal model file for audio_lock"
                );
            }
        }
    }

    Some(LockedVocalModel {
        kind_id: spec.id,
        repo_id: spec.repo_id.unwrap_or_else(|| String::from("<local>")),
        revision: spec.revision,
        files,
    })
}

/// Returns [`LockedVocalModel`] records for every known vocal model currently installed locally.
#[must_use]
pub fn collect_installed_vocal_model_locks() -> Vec<LockedVocalModel> {
    VocalModelKind::ALL
        .into_iter()
        .filter_map(capture_local_vocal_model_lock)
        .collect()
}

/// Verifies every pinned `(rel_path, sha256_hex)` entry in `locked` against files inside
/// `model_dir`, failing loudly on missing or mismatched files.
///
/// # Errors
/// Returns [`VocalModelError::MissingRequiredRepoFiles`], [`VocalModelError::DigestMismatch`],
/// or [`VocalModelError::DownloadFailed`] if a locked file is missing, unreadable, or altered.
pub fn verify_locked_model_dir(
    kind: VocalModelKind,
    model_dir: &Path,
    locked: &LockedVocalModel,
) -> Result<(), VocalModelError> {
    if locked.files.is_empty() {
        return Ok(());
    }
    let mut missing = Vec::new();
    for (rel_path, expected_sha) in &locked.files {
        if !should_download_repo_entry(kind, rel_path) {
            return Err(VocalModelError::DownloadFailed {
                kind,
                detail: format!(
                    "Unexpected or unsafe file entry '{rel_path}' in audio_lock for model '{}'",
                    kind.as_str()
                ),
            });
        }
        let disk_path = model_dir.join(rel_path);
        if !disk_path.is_file() {
            missing.push(rel_path.clone());
            continue;
        }
        let bytes = std::fs::read(&disk_path).map_err(|err| VocalModelError::DownloadFailed {
            kind,
            detail: format!("Failed reading locked model file '{rel_path}': {err}"),
        })?;
        verify_sha256_hex(rel_path, &bytes, expected_sha)?;
    }
    if !missing.is_empty() {
        return Err(VocalModelError::MissingRequiredRepoFiles {
            kind,
            repo: locked.repo_id.clone(),
            missing,
        });
    }
    Ok(())
}
