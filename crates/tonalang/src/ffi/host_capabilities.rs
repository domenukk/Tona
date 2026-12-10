//! Shared host capability resolution, `MissingPolicy` switching, capability reporting, and
//! on-demand vocal model downloading for `TonaNativeStudioInstance`.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use super::{StudioBridgeResponse, StudioInnerState, apply_new_source};
use crate::{
    CompileResult,
    capabilities::{MissingPolicy, RequiredCapabilities},
    workspace::{
        AUDIO_SUBDIR_PREFIX, FROZEN_STEMS_SUBDIR_PREFIX, PROJECT_MANIFEST_FILENAME,
        ProjectManifest, ProjectTreeSnapshot, SAMPLES_SUBDIR_PREFIX, collect_asset_subdir_bytes,
        resolve_host_requirements, validate_relative_tree_path,
    },
};

fn build_studio_tree_snapshot(state: &StudioInnerState, source: &str) -> ProjectTreeSnapshot {
    let mut track_files = BTreeMap::new();
    let mut patch_files = BTreeMap::new();
    for (rel_path, content) in &state.workspace_files {
        if crate::lens::is_workspace_sidecar_asset_key(rel_path) {
            patch_files.insert(rel_path.clone(), content.clone());
        } else if crate::evaluator::modules::virtual_files::is_virtual_import_file_key(rel_path) {
            track_files.insert(rel_path.clone(), content.clone());
        }
    }
    let manifest_json = serde_json::to_string(&state.workspace.manifest).unwrap_or_else(|err| {
        tracing::warn!(
            error = %err,
            "Failed serializing studio ProjectManifest for host resolution"
        );
        String::from("{}")
    });
    let mut samples = BTreeMap::new();
    collect_asset_subdir_bytes(&state.storage_dir, SAMPLES_SUBDIR_PREFIX, &mut samples);
    collect_asset_subdir_bytes(&state.storage_dir, AUDIO_SUBDIR_PREFIX, &mut samples);
    collect_asset_subdir_bytes(&state.storage_dir, FROZEN_STEMS_SUBDIR_PREFIX, &mut samples);
    let cas_dir = state.storage_dir.join("assets").join("cas");
    for (logical_path, sha) in &state.metadata.sample_cas_refs {
        let clean = logical_path.trim().trim_start_matches("./");
        if clean.is_empty() || samples.contains_key(clean) {
            continue;
        }
        let cas_path = cas_dir.join(sha);
        match std::fs::read(&cas_path) {
            Ok(bytes) if !bytes.is_empty() => {
                samples.insert(String::from(clean), bytes);
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::debug!(path = %cas_path.display(), error = %err, "Skipping unreadable CAS sample");
            }
        }
    }
    for (rel_path, bytes) in &state.frozen_stem_blobs {
        samples.insert(rel_path.clone(), bytes.clone());
    }
    ProjectTreeSnapshot {
        root_dir_name: state.active_project_id.clone(),
        main_source: String::from(source),
        track_files,
        patch_files,
        manifest_json,
        samples,
    }
}

/// Compiles `source` against `state`'s sample bank, virtual files, frozen stems, and active
/// [`MissingPolicy`].
#[must_use]
pub fn compile_studio_source(state: &StudioInnerState, source: &str) -> CompileResult {
    let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    let compile_once = || {
        crate::evaluator::bounce::compile_source_with_sample_keys_and_virtual_files(
            source,
            Some(&state.storage_dir),
            &state.workspace_files,
            &sample_keys,
        )
    };
    let mut compile_res = compile_once();
    if let Some(graph) = compile_res.graph.as_mut() {
        crate::lens::resolve_compiled_graph_patches(
            graph,
            &state.workspace_files,
            Some(&state.storage_dir),
        );
    }
    let has_frozen = !state.frozen_stem_blobs.is_empty()
        || !state.workspace.manifest.audio_lock.frozen_stems.is_empty();
    if has_frozen || state.missing_policy != MissingPolicy::Error {
        let tree = build_studio_tree_snapshot(state, source);
        if let Err(err) =
            resolve_host_requirements(&mut compile_res, &tree, state.missing_policy, compile_once)
        {
            tracing::warn!(
                file = PROJECT_MANIFEST_FILENAME,
                error = %err,
                "Failed resolving studio frozen stems"
            );
        }
    }
    compile_res
}

/// Clears in-memory `frozen_stem_blobs` and removes any previously mirrored
/// `state.storage_dir/frozen/` directory so importing a new archive never inherits stale stems.
pub fn clear_imported_frozen_stems(state: &mut StudioInnerState) {
    state.frozen_stem_blobs.clear();
    let frozen_dir = state
        .storage_dir
        .join(FROZEN_STEMS_SUBDIR_PREFIX.trim_end_matches('/'));
    match std::fs::remove_dir_all(&frozen_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(
                path = %frozen_dir.display(),
                error = %err,
                "Failed clearing previous mirrored frozen stems dir"
            );
        }
    }
}

/// Restores mirrored `frozen/*.flac` blobs and `project.json`'s `audio_lock` from `storage_dir`
/// when reopening an existing native studio session on disk.
pub fn hydrate_persisted_frozen_stems(
    storage_dir: &std::path::Path,
    manifest: &mut ProjectManifest,
    frozen_stem_blobs: &mut BTreeMap<String, Vec<u8>>,
) {
    collect_asset_subdir_bytes(storage_dir, FROZEN_STEMS_SUBDIR_PREFIX, frozen_stem_blobs);
    if !manifest.audio_lock.is_empty() {
        return;
    }
    let manifest_path = storage_dir.join(PROJECT_MANIFEST_FILENAME);
    match std::fs::read_to_string(&manifest_path) {
        Ok(raw) if !raw.trim().is_empty() => match serde_json::from_str::<ProjectManifest>(&raw) {
            Ok(parsed) if !parsed.audio_lock.is_empty() => {
                manifest.audio_lock = parsed.audio_lock;
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(
                    path = %manifest_path.display(),
                    error = %err,
                    "Ignoring malformed mirrored project.json during studio startup"
                );
            }
        },
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::debug!(
                path = %manifest_path.display(),
                error = %err,
                "Skipping unreadable mirrored project.json during studio startup"
            );
        }
    }
}

/// Records `frozen/*.flac` raw bytes into `state.frozen_stem_blobs` and mirrors them under
/// `state.storage_dir/frozen/` so sibling native push-port workers share the verified assets.
pub fn record_imported_frozen_stem_if_applicable(
    state: &mut StudioInnerState,
    rel_path: &str,
    raw_bytes: &[u8],
) {
    let normalized = rel_path.trim().trim_start_matches("./");
    if !normalized.starts_with(FROZEN_STEMS_SUBDIR_PREFIX) {
        return;
    }
    let clean = match validate_relative_tree_path(normalized) {
        Ok(valid) => valid,
        Err(err) => {
            tracing::warn!(path = normalized, error = %err, "Ignoring unsafe frozen stem path");
            return;
        }
    };
    let disk_path = state.storage_dir.join(&clean);
    if let Some(parent) = disk_path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        tracing::warn!(path = %parent.display(), error = %err, "Failed creating frozen stems dir");
    }
    if let Err(err) = std::fs::write(&disk_path, raw_bytes) {
        tracing::warn!(path = %disk_path.display(), error = %err, "Failed mirroring frozen stem to storage_dir");
    }
    state.frozen_stem_blobs.insert(clean, raw_bytes.to_vec());
}

/// Persists `manifest` (`audio_lock`) to `storage_dir/project.json` so native push-port drivers
/// inspecting `project_root` on disk stay in sync with imported `.tona` bundles and project ZIPs.
pub fn mirror_imported_manifest_to_storage_dir(
    storage_dir: &std::path::Path,
    manifest: &ProjectManifest,
) {
    let manifest_path = storage_dir.join(PROJECT_MANIFEST_FILENAME);
    match serde_json::to_string_pretty(manifest) {
        Ok(json) => {
            if let Err(err) = std::fs::write(&manifest_path, json) {
                tracing::warn!(
                    path = %manifest_path.display(),
                    error = %err,
                    "Failed mirroring imported project.json to storage_dir"
                );
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed serializing imported ProjectManifest");
        }
    }
}

/// Updates `state.missing_policy` and immediately reloads the active composition.
pub fn handle_set_missing_policy(
    state: &mut StudioInnerState,
    raw_policy: &str,
) -> StudioBridgeResponse {
    let policy = match MissingPolicy::parse(raw_policy) {
        Ok(p) => p,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    state.missing_policy = policy;
    let current = state.source.clone();
    apply_new_source(state, current, true, "Set missing capability policy")
}

/// Inspects `code_override` (or `state.source`) and returns the structured capabilities report.
#[must_use]
pub fn handle_get_missing_capabilities(
    state: &StudioInnerState,
    code_override: Option<&str>,
) -> StudioBridgeResponse {
    let src = code_override.unwrap_or(&state.source);
    let raw_compile = crate::compile_with_base_dir_and_virtual_files(
        src,
        Some(&state.storage_dir),
        &state.workspace_files,
    );
    let capabilities: RequiredCapabilities = raw_compile.required_capabilities();
    StudioBridgeResponse::CapabilitiesReport {
        missing_policy: String::from(state.missing_policy.as_str()),
        capabilities: Box::new(capabilities),
        can_download_models: cfg!(feature = "flm-fetch"),
    }
}

/// Downloads and verifies a pinned vocal model on native hosts, then reloads `state.source`.
#[cfg(feature = "flm-fetch")]
pub fn handle_pull_vocal_model(
    state: &mut StudioInnerState,
    kind_id: &str,
) -> StudioBridgeResponse {
    use crate::vocal_models::{
        VocalModelKind, VocalModelPullOptions, is_offline_mode, pull_vocal_model_blocking,
        verify_locked_model_dir,
    };

    let kind = match VocalModelKind::parse_id(kind_id) {
        Ok(k) => k,
        Err(err) => {
            return StudioBridgeResponse::Error {
                message: err.to_string(),
            };
        }
    };
    let locked = state
        .workspace
        .manifest
        .audio_lock
        .models
        .iter()
        .find(|m| m.kind_id == kind.as_str())
        .cloned();
    let pull_opts = VocalModelPullOptions {
        repo_override: locked
            .as_ref()
            .map(|m| m.repo_id.clone())
            .filter(|r| !r.trim().is_empty() && r != "<local>"),
        revision_override: locked
            .as_ref()
            .map(|m| m.revision.clone())
            .filter(|r| !r.trim().is_empty()),
        models_root_override: None,
        offline: is_offline_mode(),
    };
    let dir = match pull_vocal_model_blocking(kind, &pull_opts, |_| {}) {
        Ok(dir) => dir,
        Err(err) => {
            return StudioBridgeResponse::Error {
                message: format!("Failed downloading '{}': {err}", kind.as_str()),
            };
        }
    };
    if let Some(ref pin) = locked
        && let Err(err) = verify_locked_model_dir(kind, &dir, pin)
    {
        return StudioBridgeResponse::Error {
            message: format!("Locked digest verification failed: {err}"),
        };
    }
    let current = state.source.clone();
    apply_new_source(state, current, true, "Download neural vocal model")
}

/// Fallback when `flm-fetch` is disabled at build time.
#[cfg(not(feature = "flm-fetch"))]
pub fn handle_pull_vocal_model(
    _state: &mut StudioInnerState,
    kind_id: &str,
) -> StudioBridgeResponse {
    match crate::vocal_models::VocalModelKind::parse_id(kind_id) {
        Ok(kind) => StudioBridgeResponse::Error {
            message: format!(
                "Cannot download '{}': native build does not enable feature `flm-fetch`",
                kind.as_str()
            ),
        },
        Err(err) => StudioBridgeResponse::Error {
            message: err.to_string(),
        },
    }
}
