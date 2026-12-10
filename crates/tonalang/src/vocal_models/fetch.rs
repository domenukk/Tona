//! Native `flm-get` Hugging Face downloader for neural vocal models.
//!
//! Uses `flm_get::HubClient` for HTTP `Range` resume, single-flight file locking (`fs4`),
//! retry/backoff, and cryptographic SHA-256 / Git blob SHA-1 verification.

use std::path::PathBuf;

use flm_get::{
    DownloadCancel, HubClient, HubClientConfig, HubDownloadProgress, HubError, HubSource,
    RepoTreeEntry, Revision, TreeEntryType,
};

use super::{
    VocalModelDownloadProgress, VocalModelDownloadStage, VocalModelError, VocalModelKind,
    VocalModelPullOptions, is_offline_mode, missing_required_paths, resolve_models_root_dir,
    resolve_repo_id, resolve_revision, should_download_repo_entry,
};

const EXPECTED_POCKET_TTS_FILES: &str =
    "tts_b6369a24.safetensors, tokenizer.json, embeddings/*.safetensors";
const EXPECTED_TECHSINGER_FILES: &str = "techsinger_svs.safetensors (and optional phone_set.json)";

fn map_hub_error(kind: VocalModelKind, err: HubError) -> VocalModelError {
    match err {
        HubError::Offline { .. } => VocalModelError::Offline { kind },
        HubError::Cancelled { .. } => VocalModelError::Cancelled { kind },
        other => VocalModelError::DownloadFailed {
            kind,
            detail: other.to_string(),
        },
    }
}

fn map_progress(kind: VocalModelKind, evt: &HubDownloadProgress) -> VocalModelDownloadProgress {
    let message = evt.format_status_line();
    let unthrottled_milestone = evt.is_unthrottled_milestone();
    match evt {
        HubDownloadProgress::FetchingManifest { .. } => VocalModelDownloadProgress {
            kind,
            stage: VocalModelDownloadStage::FetchingManifest,
            current_file: None,
            file_index: 0,
            total_files: 0,
            done_bytes: 0,
            total_bytes: 0,
            bytes_per_s: 0.0,
            eta_secs: None,
            message,
            unthrottled_milestone,
        },
        HubDownloadProgress::Resuming {
            current_file,
            file_index,
            total_files,
            done_bytes,
            total_bytes,
            ..
        } => VocalModelDownloadProgress {
            kind,
            stage: VocalModelDownloadStage::Resuming,
            current_file: Some(current_file.clone()),
            file_index: *file_index,
            total_files: *total_files,
            done_bytes: *done_bytes,
            total_bytes: *total_bytes,
            bytes_per_s: 0.0,
            eta_secs: None,
            message,
            unthrottled_milestone,
        },
        HubDownloadProgress::Downloading {
            current_file,
            file_index,
            total_files,
            done_bytes,
            total_bytes,
            bytes_per_s,
            eta_secs,
        } => VocalModelDownloadProgress {
            kind,
            stage: VocalModelDownloadStage::Downloading,
            current_file: Some(current_file.clone()),
            file_index: *file_index,
            total_files: *total_files,
            done_bytes: *done_bytes,
            total_bytes: *total_bytes,
            bytes_per_s: *bytes_per_s,
            eta_secs: *eta_secs,
            message,
            unthrottled_milestone,
        },
        HubDownloadProgress::Retrying {
            current_file,
            done_bytes,
            total_bytes,
            ..
        } => VocalModelDownloadProgress {
            kind,
            stage: VocalModelDownloadStage::Retrying,
            current_file: Some(current_file.clone()),
            file_index: 0,
            total_files: 0,
            done_bytes: *done_bytes,
            total_bytes: *total_bytes,
            bytes_per_s: 0.0,
            eta_secs: None,
            message,
            unthrottled_milestone,
        },
        HubDownloadProgress::Verifying {
            current_file,
            bytes_done,
            bytes_total,
        } => VocalModelDownloadProgress {
            kind,
            stage: VocalModelDownloadStage::Verifying,
            current_file: Some(current_file.clone()),
            file_index: 0,
            total_files: 0,
            done_bytes: *bytes_done,
            total_bytes: *bytes_total,
            bytes_per_s: 0.0,
            eta_secs: None,
            message,
            unthrottled_milestone,
        },
        HubDownloadProgress::Ready {
            bytes_on_disk,
            files_count,
            ..
        } => VocalModelDownloadProgress {
            kind,
            stage: VocalModelDownloadStage::Ready,
            current_file: None,
            file_index: *files_count,
            total_files: *files_count,
            done_bytes: *bytes_on_disk,
            total_bytes: *bytes_on_disk,
            bytes_per_s: 0.0,
            eta_secs: Some(0),
            message,
            unthrottled_milestone,
        },
        HubDownloadProgress::Failed { .. } => VocalModelDownloadProgress {
            kind,
            stage: VocalModelDownloadStage::Failed,
            current_file: None,
            file_index: 0,
            total_files: 0,
            done_bytes: 0,
            total_bytes: 0,
            bytes_per_s: 0.0,
            eta_secs: None,
            message,
            unthrottled_milestone,
        },
    }
}

/// Asynchronously downloads and verifies the required files for `kind` using `flm-get`.
///
/// Only downloads the exact required subset of repository files (for example ~240 MB for
/// `kyutai/pocket-tts-without-voice-cloning` instead of multi-gigabyte auxiliary language packs).
///
/// # Errors
/// Returns [`VocalModelError`] if offline mode is active, no repository is configured, the
/// repository lacks required files, cancellation fires, network transfer fails, or digest
/// verification fails.
pub async fn pull_vocal_model_async(
    kind: VocalModelKind,
    options: &VocalModelPullOptions,
    cancel: DownloadCancel,
    mut on_progress: impl FnMut(VocalModelDownloadProgress),
) -> Result<PathBuf, VocalModelError> {
    if options.offline || is_offline_mode() {
        return Err(VocalModelError::Offline { kind });
    }

    let Some(repo_id) = resolve_repo_id(kind, options.repo_override.as_deref()) else {
        let expected_files = match kind {
            VocalModelKind::PocketTts => EXPECTED_POCKET_TTS_FILES,
            VocalModelKind::TechSingerSvs => EXPECTED_TECHSINGER_FILES,
        };
        return Err(VocalModelError::RepoNotConfigured {
            kind,
            env_var: kind.repo_env_var(),
            expected_files,
        });
    };

    let parsed_source =
        HubSource::parse(&repo_id).map_err(|err| VocalModelError::InvalidRepoSource {
            repo: repo_id.clone(),
            detail: err.to_string(),
        })?;
    let pinned_rev_str = resolve_revision(
        kind,
        options.repo_override.as_deref(),
        options.revision_override.as_deref(),
    );
    let source = if parsed_source.revision.as_str() == super::DEFAULT_REVISION
        && pinned_rev_str != super::DEFAULT_REVISION
    {
        let pinned_rev =
            Revision::new(&pinned_rev_str).map_err(|err| VocalModelError::InvalidRepoSource {
                repo: format!("{repo_id}@{pinned_rev_str}"),
                detail: err.to_string(),
            })?;
        HubSource::new(parsed_source.provider, parsed_source.repo_id, pinned_rev)
    } else {
        parsed_source
    };

    let mut cfg = HubClientConfig::default();
    if options.offline {
        cfg.offline = true;
    }
    let client = HubClient::with_config(cfg);

    on_progress(VocalModelDownloadProgress {
        kind,
        stage: VocalModelDownloadStage::FetchingManifest,
        current_file: None,
        file_index: 0,
        total_files: 0,
        done_bytes: 0,
        total_bytes: 0,
        bytes_per_s: 0.0,
        eta_secs: None,
        message: format!("Fetching repository manifest for {repo_id}..."),
        unthrottled_milestone: true,
    });

    let all_entries = client
        .list_repo_files(&source)
        .await
        .map_err(|err| map_hub_error(kind, err))?;

    let selected: Vec<RepoTreeEntry> = all_entries
        .into_iter()
        .filter(|entry| {
            entry.entry_type == TreeEntryType::File && should_download_repo_entry(kind, &entry.path)
        })
        .collect();

    let missing = missing_required_paths(kind, selected.iter().map(|e| e.path.as_str()));
    if !missing.is_empty() {
        return Err(VocalModelError::MissingRequiredRepoFiles {
            kind,
            repo: repo_id,
            missing,
        });
    }

    let models_root = options
        .models_root_override
        .clone()
        .unwrap_or_else(resolve_models_root_dir);

    client
        .download_selected_entries_with_cancel(
            &source,
            &selected,
            &models_root,
            Some(kind.cache_subdir()),
            cancel,
            |evt| on_progress(map_progress(kind, &evt)),
        )
        .await
        .map_err(|err| map_hub_error(kind, err))
}

/// Synchronously downloads and verifies `kind` on a dedicated single-thread Tokio runtime.
///
/// Suitable for CLI tools (`tona-render`) and synchronous FFI worker threads.
///
/// # Errors
/// Returns [`VocalModelError`] if runtime startup, manifest query, download, or verification fails.
pub fn pull_vocal_model_blocking(
    kind: VocalModelKind,
    options: &VocalModelPullOptions,
    on_progress: impl FnMut(VocalModelDownloadProgress),
) -> Result<PathBuf, VocalModelError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| VocalModelError::RuntimeInit {
            detail: err.to_string(),
        })?;
    rt.block_on(pull_vocal_model_async(
        kind,
        options,
        DownloadCancel::never(),
        on_progress,
    ))
}
