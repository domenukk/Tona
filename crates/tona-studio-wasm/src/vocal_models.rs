//! WebAssembly (`wasm_bindgen`) neural vocal model catalog, staging, SHA-256 verification, and
//! in-memory registration bridge.
//!
//! Browsers download repository files via CORS `fetch` + OPFS caching (see
//! `src/worker/vocal_models.ts`), stream each verified file into
//! [`tona_studio_wasm_stage_vocal_model_file`], and call
//! [`tona_studio_wasm_finalize_vocal_model`]. Finalization registers the weights directly into
//! `tonband::dsp::vocal_synth` and immediately frees the temporary staging buffers so large
//! `.safetensors` files are never retained twice in WASM linear memory.

use alloc::{collections::BTreeMap, string::String, vec::Vec};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use tonalang::vocal_models::{
    VocalModelKind, all_vocal_model_specs, register_vocal_model_from_files,
    should_download_repo_entry, verify_sha256_hex, vocal_model_status, vocal_model_statuses,
};
use wasm_bindgen::prelude::*;

type StagingMap = HashMap<VocalModelKind, BTreeMap<String, Vec<u8>>>;

static STAGED_VOCAL_FILES: OnceLock<Mutex<StagingMap>> = OnceLock::new();

fn staging_slot() -> &'static Mutex<StagingMap> {
    STAGED_VOCAL_FILES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn js_err(msg: impl AsRef<str>) -> JsValue {
    JsValue::from_str(msg.as_ref())
}

fn validate_staged_rel_path(kind: VocalModelKind, rel_path: &str) -> Result<(), String> {
    if rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.contains('\\')
        || rel_path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(alloc::format!(
            "Unsafe relative vocal model path '{rel_path}'"
        ));
    }
    if !should_download_repo_entry(kind, rel_path) {
        return Err(alloc::format!(
            "File '{rel_path}' is not part of the '{}' model specification",
            kind.as_str()
        ));
    }
    Ok(())
}

fn stage_file_inner(
    kind_id: &str,
    rel_path: &str,
    bytes: &[u8],
    expected_sha256: Option<&str>,
) -> Result<(), String> {
    let kind = VocalModelKind::parse_id(kind_id).map_err(|err| err.to_string())?;
    validate_staged_rel_path(kind, rel_path)?;
    if let Some(expected) = expected_sha256 {
        let trimmed = expected.trim();
        if !trimmed.is_empty() {
            verify_sha256_hex(rel_path, bytes, trimmed).map_err(|err| err.to_string())?;
        }
    }
    {
        let mut guard = staging_slot()
            .lock()
            .map_err(|err| alloc::format!("Vocal model staging lock poisoned: {err}"))?;
        guard
            .entry(kind)
            .or_default()
            .insert(rel_path.to_owned(), bytes.to_vec());
    }
    Ok(())
}

fn clear_staging_inner(kind_id: &str) {
    match VocalModelKind::parse_id(kind_id) {
        Ok(kind) => match staging_slot().lock() {
            Ok(mut guard) => {
                let _removed = guard.remove(&kind);
            }
            Err(err) => {
                tracing::warn!(error = %err, "Vocal model staging lock poisoned on clear");
            }
        },
        Err(err) => {
            tracing::warn!(kind = kind_id, error = %err, "Ignoring clear for unknown vocal model");
        }
    }
}

fn finalize_model_inner(kind_id: &str) -> Result<String, String> {
    let kind = VocalModelKind::parse_id(kind_id).map_err(|err| err.to_string())?;
    let staged_opt = {
        let mut guard = staging_slot()
            .lock()
            .map_err(|err| alloc::format!("Vocal model staging lock poisoned: {err}"))?;
        guard.remove(&kind)
    };
    let refs: Vec<(&str, &[u8])> = staged_opt.as_ref().map_or_else(Vec::new, |staged| {
        staged
            .iter()
            .map(|(path, data)| (path.as_str(), data.as_slice()))
            .collect()
    });
    register_vocal_model_from_files(kind, &refs).map_err(|err| err.to_string())?;
    drop(staged_opt);
    crate::precompiled_worklet::invalidate_worklet_compile_cache();
    let status = vocal_model_status(kind);
    serde_json::to_string(&status)
        .map_err(|err| alloc::format!("Failed serializing vocal model status: {err}"))
}

/// Returns JSON-encoded `Vec<VocalModelSpec>` describing all downloadable neural vocal models.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_vocal_model_specs_json() -> String {
    match serde_json::to_string(&all_vocal_model_specs()) {
        Ok(json) => json,
        Err(err) => {
            tracing::error!(error = %err, "Failed serializing vocal model specs");
            String::from("[]")
        }
    }
}

/// Returns JSON-encoded `Vec<VocalModelStatus>` describing live installation status for all models.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_vocal_model_status_json() -> String {
    match serde_json::to_string(&vocal_model_statuses()) {
        Ok(json) => json,
        Err(err) => {
            tracing::error!(error = %err, "Failed serializing vocal model statuses");
            String::from("[]")
        }
    }
}

/// Stages a single file belonging to `kind` (e.g. `"pocket_tts"` or `"techsinger_svs"`),
/// optionally verifying its 64-character hex SHA-256 digest before accepting the payload.
///
/// # Errors
/// Returns a JS error string if `kind` is unknown, `rel_path` fails validation, or SHA-256
/// verification fails.
#[wasm_bindgen]
pub fn tona_studio_wasm_stage_vocal_model_file(
    kind: &str,
    rel_path: &str,
    bytes: &[u8],
    expected_sha256: Option<String>,
) -> Result<(), JsValue> {
    stage_file_inner(kind, rel_path, bytes, expected_sha256.as_deref()).map_err(js_err)
}

/// Registers all staged files for `kind` into `tonband::dsp::vocal_synth`, immediately releases
/// the staging buffers, and returns the updated `VocalModelStatus` JSON.
///
/// # Errors
/// Returns a JS error string if required files are missing or checkpoint loading fails.
#[wasm_bindgen]
pub fn tona_studio_wasm_finalize_vocal_model(kind: &str) -> Result<String, JsValue> {
    finalize_model_inner(kind).map_err(js_err)
}

/// Clears any staged (not yet finalized) files for `kind`.
#[wasm_bindgen]
pub fn tona_studio_wasm_clear_vocal_model_staging(kind: &str) {
    clear_staging_inner(kind);
}

/// Clears any registered in-memory `TechSinger` SVS engine to reclaim WASM heap memory.
#[wasm_bindgen]
pub fn tona_studio_wasm_clear_techsinger_svs() {
    audio_engine::dsp::vocal_synth::clear_registered_techsinger_svs();
    crate::precompiled_worklet::invalidate_worklet_compile_cache();
}

/// Compiles `source` and returns JSON-encoded [`tonalang::capabilities::RequiredCapabilities`].
///
/// Reports needed neural vocal models, native plugins, external hardware I/O, video, and strict
/// status so browser UIs can show a single preflight banner before rendering.
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_required_capabilities_json(source: &str) -> String {
    let caps = tonalang::compile(source).required_capabilities();
    match serde_json::to_string(&caps) {
        Ok(json) => json,
        Err(err) => {
            tracing::error!(error = %err, "Failed serializing required capabilities");
            String::from("{}")
        }
    }
}

fn audit_bundle_lock_inner(bundle_bytes: &[u8]) -> Result<String, String> {
    let tree = tonalang::workspace::unpack_tona_bundle_v3_to_tree(bundle_bytes)?;
    let audit = tonalang::workspace::audit_tree_audio_lock(&tree)?;
    serde_json::to_string(&audit)
        .map_err(|err| alloc::format!("Failed serializing audio lock audit: {err}"))
}

/// Audits the embedded `project.json` `audio_lock` (engine/DSP/model drift + frozen stem SHA-256
/// and freshness) of a raw `.tona` v3 bundle and returns JSON-encoded `AudioLockAudit`.
///
/// # Errors
/// Returns a JS error string if the bundle header, TOC, or `project.json` manifest is invalid.
#[wasm_bindgen]
pub fn tona_studio_wasm_audit_bundle_lock_json(bundle_bytes: &[u8]) -> Result<String, JsValue> {
    audit_bundle_lock_inner(bundle_bytes).map_err(js_err)
}

#[cfg(test)]
mod tests {
    use tonalang::vocal_models::{VocalModelSpec, VocalModelStatus};

    use super::*;

    #[test]
    fn specs_and_status_json_decode_cleanly() {
        let specs: Vec<VocalModelSpec> =
            serde_json::from_str(&tona_studio_wasm_vocal_model_specs_json())
                .expect("decode specs JSON");
        assert_eq!(specs.len(), 2);
        let statuses: Vec<VocalModelStatus> =
            serde_json::from_str(&tona_studio_wasm_vocal_model_status_json())
                .expect("decode statuses JSON");
        assert_eq!(statuses.len(), 2);

        let caps: tonalang::capabilities::RequiredCapabilities = serde_json::from_str(
            &tona_studio_wasm_required_capabilities_json("bpm: 120\nlead = Saw()\n"),
        )
        .expect("decode required capabilities JSON");
        assert!(caps.is_fully_portable_offline());

        let tree = tonalang::workspace::build_canonical_project_tree(
            "bpm: 120\nlead = Saw()\n",
            &alloc::collections::BTreeMap::new(),
            &alloc::collections::BTreeMap::new(),
            Some("wasm_audit"),
        )
        .expect("build tree");
        let mut stamped = tree;
        let lock =
            tonalang::workspace::stamp_tree_audio_lock(&mut stamped, &caps).expect("stamp lock");
        assert!(lock.engine_version.is_some());
        let bundle =
            tonalang::workspace::package_project_tree_bundle_v3(&stamped).expect("package v3");
        let audit: tonalang::workspace::AudioLockAudit =
            serde_json::from_str(&audit_bundle_lock_inner(&bundle).expect("audit v3 bundle"))
                .expect("decode audit JSON");
        assert!(!audit.has_issues());
        assert!(audit_bundle_lock_inner(b"not-a-bundle").is_err());
    }

    #[test]
    fn staging_rejects_traversal_unexpected_files_and_bad_sha256() {
        clear_staging_inner("pocket_tts");
        assert!(stage_file_inner("pocket_tts", "../secret", b"x", None).is_err());
        assert!(stage_file_inner("pocket_tts", "/etc/passwd", b"x", None).is_err());
        assert!(stage_file_inner("pocket_tts", "README.md", b"x", None).is_err());
        assert!(
            stage_file_inner(
                "pocket_tts",
                "tokenizer.json",
                b"hello",
                Some("0000000000000000000000000000000000000000000000000000000000000000"),
            )
            .is_err()
        );

        let empty_sha = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        stage_file_inner("pocket_tts", "tokenizer.json", &[], Some(empty_sha))
            .expect("valid sha256 should stage");
        let fin_err = finalize_model_inner("pocket_tts")
            .expect_err("incomplete staging must fail and flush buffer");
        assert!(fin_err.contains("missing required files"), "got: {fin_err}");
    }
}
