//! Native FFI handlers for durable Multi-Project CRUD (`projects_catalog.json` + `<project_id>.tona`),
//! mastered FLAC & Stems ZIP audio exports (`M39.9`), and Rust SSOT IDE hover / Go-to-Definition /
//! client-side OT rebasing (`M39.10`).

mod exports_and_ide;

use std::path::{Path, PathBuf};

pub use self::exports_and_ide::{
    handle_export_flac_audio, handle_export_stems_zip, handle_get_definition_span,
    handle_get_hover_info, handle_rebase_client_pending_edits,
    handle_render_offline_audio_with_mastering,
};
use crate::{
    collab::{current_unix_ms, storage::atomic_write_durable},
    ffi::{StudioBridgeResponse, StudioInnerState, apply_new_source},
    ffi_studio_state::{
        CreateProjectInput, DeleteProjectInput, ImportTonaFileInput, ProjectManagerResponsePayload,
        RenameProjectInput, SaveProjectAsInput, SavedProjectSummary, StudioDomainEvent,
        SwitchProjectInput,
    },
};

const PROJECTS_CATALOG_FILE: &str = "projects_catalog.json";
const DEFAULT_PROJECT_ID: &str = "default_project";
const DEFAULT_OPEN_AS_NEW_PROJECT: bool = true;
pub(super) const MIN_PROJECT_BPM: f64 = 20.0;
const MAX_PROJECT_BPM: f64 = 300.0;

pub(super) fn ev_str<'a>(ev: Option<&'a serde_json::Value>, key: &str) -> Option<&'a str> {
    ev.and_then(|v| v.get(key))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn ev_bool(ev: Option<&serde_json::Value>, key: &str) -> Option<bool> {
    ev.and_then(|v| v.get(key))
        .and_then(serde_json::Value::as_bool)
}

pub(super) fn clean_opt_str(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty())
}

/// Sanitizes a project identifier into a safe path component (`[A-Za-z0-9_-]+`) with zero traversal.
#[must_use]
pub fn normalize_native_project_id(raw: &str) -> String {
    let mut clean = raw.trim();
    if let Some((_, after_hash)) = clean.split_once('#') {
        clean = after_hash;
    }
    if let Some(stripped) = clean.strip_prefix("s=") {
        clean = stripped;
    }
    if let Some((before_amp, _)) = clean.split_once('&') {
        clean = before_amp;
    }
    let filtered: String = clean
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if filtered.is_empty() {
        String::from(DEFAULT_PROJECT_ID)
    } else {
        filtered
    }
}

fn derive_project_title_from_vs_filename(file_name: &str) -> String {
    let base = file_name
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("Imported Project");
    let stem = base
        .strip_suffix(".tona")
        .or_else(|| base.strip_suffix(".TONA"))
        .or_else(|| base.strip_suffix(".vs"))
        .or_else(|| base.strip_suffix(".VS"))
        .or_else(|| base.strip_suffix(".txt"))
        .or_else(|| base.strip_suffix(".TXT"))
        .unwrap_or(base)
        .replace(['_', '-'], " ");
    let clean = stem.split_whitespace().collect::<Vec<&str>>().join(" ");
    if clean.is_empty() {
        String::from("Imported Project")
    } else {
        clean
    }
}

fn generate_unique_project_id(title: &str, existing: &[SavedProjectSummary]) -> String {
    let base_slug: String = title
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let trimmed = base_slug.trim_matches('_');
    let prefix: String = if trimmed.is_empty() {
        String::from("project")
    } else {
        trimmed.chars().take(24).collect()
    };
    let ts = current_unix_ms();
    let mut seq = 0_u64;
    loop {
        let candidate = if seq == 0 {
            normalize_native_project_id(&format!("{prefix}_{ts}"))
        } else {
            normalize_native_project_id(&format!("{prefix}_{ts}_{seq}"))
        };
        if !existing.iter().any(|p| p.project_id == candidate) {
            return candidate;
        }
        seq = seq.saturating_add(1);
    }
}

fn projects_catalog_path(storage_dir: &Path) -> PathBuf {
    storage_dir.join(PROJECTS_CATALOG_FILE)
}

fn project_source_path(storage_dir: &Path, project_id: &str) -> PathBuf {
    let safe_id = normalize_native_project_id(project_id);
    storage_dir.join(format!("{safe_id}.tona"))
}

/// Resolves the persisted active `project_id` from `projects_catalog.json` if present (`M39.9`).
#[must_use]
pub fn load_active_project_id_from_disk(storage_dir: &Path) -> String {
    let catalog = load_projects_catalog(storage_dir);
    catalog
        .into_iter()
        .find(|p| p.is_active)
        .map_or_else(|| String::from(DEFAULT_PROJECT_ID), |p| p.project_id)
}

fn load_projects_catalog(storage_dir: &Path) -> Vec<SavedProjectSummary> {
    let path = projects_catalog_path(storage_dir);
    let raw = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed reading projects_catalog.json");
            return Vec::new();
        }
    };
    match serde_json::from_slice::<Vec<SavedProjectSummary>>(&raw) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed parsing projects_catalog.json");
            Vec::new()
        }
    }
}

fn save_projects_catalog(
    storage_dir: &Path,
    entries: &[SavedProjectSummary],
) -> Result<(), String> {
    std::fs::create_dir_all(storage_dir)
        .map_err(|e| format!("Failed creating storage dir for projects catalog: {e}"))?;
    let bytes = serde_json::to_vec_pretty(entries)
        .map_err(|e| format!("Failed serializing projects_catalog.json: {e}"))?;
    atomic_write_durable(&projects_catalog_path(storage_dir), &bytes)
        .map_err(|e| format!("Failed writing projects_catalog.json atomically: {e}"))
}

fn save_project_source_atomic(
    storage_dir: &Path,
    project_id: &str,
    source: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(storage_dir)
        .map_err(|e| format!("Failed creating storage dir for project file: {e}"))?;
    let path = project_source_path(storage_dir, project_id);
    atomic_write_durable(&path, source.as_bytes())
        .map_err(|e| format!("Failed writing {} atomically: {e}", path.display()))
}

fn read_project_source(storage_dir: &Path, project_id: &str) -> Result<Option<String>, String> {
    let path = project_source_path(storage_dir, project_id);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("Failed reading {}: {err}", path.display())),
    }
}

fn project_sidecar_path(storage_dir: &Path, project_id: &str) -> PathBuf {
    let safe_id = normalize_native_project_id(project_id);
    storage_dir.join(format!("{safe_id}.meta.json"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PersistedProjectSidecar {
    jj_repo: crate::workspace::TonaJjRepo,
    metadata: crate::ffi_studio_state::StudioProjectMetadata,
    event_log: Vec<crate::ffi_studio_state::StudioEventLogEntry>,
    revision: u64,
    last_keyframe_revision: u64,
}

fn save_project_sidecar_atomic(storage_dir: &Path, project_id: &str, state: &StudioInnerState) {
    let sidecar = PersistedProjectSidecar {
        jj_repo: state.jj_repo.clone(),
        metadata: state.metadata.clone(),
        event_log: state.event_log.clone(),
        revision: state.revision,
        last_keyframe_revision: state.last_keyframe_revision,
    };
    let bytes = match serde_json::to_vec(&sidecar) {
        Ok(b) => b,
        Err(err) => {
            tracing::warn!(project_id, error = %err, "Failed serializing project sidecar");
            return;
        }
    };
    let path = project_sidecar_path(storage_dir, project_id);
    if let Err(err) = atomic_write_durable(&path, &bytes) {
        tracing::warn!(path = %path.display(), error = %err, "Failed writing project sidecar");
    }
}

fn load_project_sidecar(storage_dir: &Path, project_id: &str) -> Option<PersistedProjectSidecar> {
    let path = project_sidecar_path(storage_dir, project_id);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed reading project sidecar");
            return None;
        }
    };
    match serde_json::from_slice::<PersistedProjectSidecar>(&bytes) {
        Ok(parsed) => Some(parsed),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed parsing project sidecar");
            None
        }
    }
}

fn resolve_actual_song_bpm(state: &StudioInnerState) -> f64 {
    let raw = if state.lens.bpm.is_finite() && state.lens.bpm > 0.0 {
        state.lens.bpm
    } else if state.runtime.bpm.is_finite() && state.runtime.bpm > 0.0 {
        state.runtime.bpm
    } else {
        crate::types::constants::DEFAULT_BPM
    };
    raw.clamp(MIN_PROJECT_BPM, MAX_PROJECT_BPM)
}

fn hydrate_project_sample_aliases(state: &mut StudioInnerState) {
    let aliases: Vec<String> = state.metadata.sample_cas_refs.keys().cloned().collect();
    for alias in aliases {
        let full = state.storage_dir.join(&alias);
        let bytes = match std::fs::read(&full) {
            Ok(b) => b,
            Err(err) => {
                tracing::debug!(alias = %alias, error = %err, "Project sample alias unavailable on disk");
                continue;
            }
        };
        match crate::ffi_offline_render::decode_wav_bytes_to_sample_buffer(&bytes) {
            Ok(buf) => {
                crate::evaluator::bounce::insert_sample_with_aliases(
                    &mut |k, b| {
                        state.runtime.sample_bank.insert(k, b);
                    },
                    &alias,
                    &buf,
                );
            }
            Err(err) => {
                tracing::debug!(alias = %alias, error = %err, "Failed decoding project sample alias");
            }
        }
    }
}

fn reset_isolated_project_state(
    state: &mut StudioInnerState,
    new_source: String,
    retained_cas_refs: alloc::collections::BTreeMap<String, String>,
    description: &str,
) {
    let preserved_prefs = state.metadata.preferences_json.clone();
    crate::ffi::ffi_collab_dispatch::runtime_and_style::flush_pending_note_offs(state);
    state.pending_take = None;
    state.redo_stack.clear();
    state.event_log.clear();
    state.master_punch_in_fx.reset();
    state.runtime.sample_bank.clear();
    state.runtime.stop();

    let mut fresh_meta = crate::ffi_studio_state::default_project_metadata();
    fresh_meta.preferences_json = preserved_prefs;
    fresh_meta.comment_pins.clear();
    fresh_meta.master_tempo_map.clear();
    fresh_meta.arrangement_clips.clear();
    fresh_meta.track_mix_states.clear();
    fresh_meta.sample_cas_refs = retained_cas_refs;
    state.metadata = fresh_meta;
    hydrate_project_sample_aliases(state);

    let fresh_lens = crate::lens::extract_document_lens(&new_source);
    let mut fresh_ws = crate::workspace::TonaWorkspace::new_starter(
        "Studio Project",
        fresh_lens.bpm.clamp(MIN_PROJECT_BPM, MAX_PROJECT_BPM),
    );
    fresh_ws.master_source.clone_from(&new_source);
    crate::ffi_workspace_ext::sync_workspace_track_stems_from_source(
        &mut fresh_ws,
        &mut state.metadata,
        &new_source,
        &fresh_lens,
    );
    for strip in &mut state.metadata.track_mix_states {
        strip.soloed = false;
        strip.armed = false;
    }
    state.workspace = fresh_ws;
    state.workspace_files.clear();
    state.revision = 0;
    state.last_keyframe_revision = 1;
    state.jj_repo = crate::ffi_studio_state::build_initial_jj_repo(
        &new_source,
        &state.workspace,
        &state.metadata,
    );

    apply_project_source_logged(state, new_source, description);
    // Anchor the isolated project's initial jj_repo to a clean root commit so JjUndo can never
    // walk back into any previous project's source or metadata.
    state.jj_repo = crate::ffi_studio_state::build_initial_jj_repo(
        &state.source,
        &state.workspace,
        &state.metadata,
    );
    crate::ffi_studio_state::persist_studio_state_to_disk(state);
}

fn activate_switched_project_state(
    state: &mut StudioInnerState,
    target_id: &str,
    loaded_source: String,
) {
    let preserved_prefs = state.metadata.preferences_json.clone();
    if let Some(mut sidecar) = load_project_sidecar(&state.storage_dir, target_id) {
        crate::ffi::ffi_collab_dispatch::runtime_and_style::flush_pending_note_offs(state);
        state.pending_take = None;
        state.redo_stack.clear();
        state.master_punch_in_fx.reset();
        state.runtime.sample_bank.clear();
        state.runtime.stop();

        if sidecar.metadata.preferences_json.trim().is_empty() {
            sidecar.metadata.preferences_json = preserved_prefs;
        }
        let saved_jj = sidecar.jj_repo;
        let saved_log = sidecar.event_log;
        let saved_rev = sidecar.revision.max(1);
        let saved_kf = sidecar.last_keyframe_revision.max(1);
        state.metadata = sidecar.metadata;
        hydrate_project_sample_aliases(state);

        state.workspace_files.clear();
        apply_project_source_logged(state, loaded_source, "Switch project");
        state.jj_repo = saved_jj;
        state.event_log = saved_log;
        state.revision = saved_rev;
        state.last_keyframe_revision = saved_kf;
        crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(state);
        crate::ffi_studio_state::persist_studio_state_to_disk(state);
    } else {
        reset_isolated_project_state(
            state,
            loaded_source,
            alloc::collections::BTreeMap::new(),
            "Switch project",
        );
    }
}

fn upsert_active_project_on_disk(
    state: &StudioInnerState,
    title_override: Option<&str>,
) -> Result<SavedProjectSummary, String> {
    let active_id = normalize_native_project_id(&state.active_project_id);
    save_project_source_atomic(&state.storage_dir, &active_id, &state.source)?;
    save_project_sidecar_atomic(&state.storage_dir, &active_id, state);
    let mut entries = load_projects_catalog(&state.storage_dir);
    let title = clean_opt_str(title_override)
        .map(String::from)
        .or_else(|| {
            entries
                .iter()
                .find(|e| e.project_id == active_id)
                .map(|e| e.title.clone())
        })
        .unwrap_or_else(|| {
            if active_id == DEFAULT_PROJECT_ID {
                String::from("Live Studio Session")
            } else {
                active_id.replace('_', " ")
            }
        });
    for item in &mut entries {
        item.is_active = item.project_id == active_id;
    }
    let effective_bpm = resolve_actual_song_bpm(state);
    let entry = SavedProjectSummary {
        project_id: active_id.clone(),
        title,
        bpm: effective_bpm,
        updated_at_ms: current_unix_ms(),
        revision: state.revision,
        is_active: true,
    };
    if let Some(slot) = entries.iter_mut().find(|e| e.project_id == active_id) {
        *slot = entry.clone();
    } else {
        entries.push(entry.clone());
    }
    save_projects_catalog(&state.storage_dir, &entries)?;
    Ok(entry)
}

fn build_project_manager_payload(
    state: &StudioInnerState,
    project: Option<SavedProjectSummary>,
    deleted_project_id: Option<String>,
) -> ProjectManagerResponsePayload {
    let active_id = normalize_native_project_id(&state.active_project_id);
    let mut projects = load_projects_catalog(&state.storage_dir);
    for item in &mut projects {
        item.is_active = item.project_id == active_id;
    }
    projects.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.project_id.cmp(&b.project_id))
    });
    let bpm = resolve_actual_song_bpm(state);
    ProjectManagerResponsePayload {
        active_project_id: active_id,
        deleted_project_id,
        project,
        projects,
        code: state.source.clone(),
        source: state.source.clone(),
        bpm,
        revision: state.revision,
    }
}

fn apply_project_source_logged(state: &mut StudioInnerState, source: String, description: &str) {
    if let StudioBridgeResponse::Error { message } =
        apply_new_source(state, source, false, description)
    {
        tracing::warn!(description = %description, error = %message, "Project source apply warning");
    }
}

fn create_project_inner(
    state: &mut StudioInnerState,
    title: Option<&str>,
    initial_code: Option<&str>,
) -> Result<SavedProjectSummary, String> {
    let existing = load_projects_catalog(&state.storage_dir);
    let clean_title = clean_opt_str(title).unwrap_or("Untitled Project");
    let new_id = generate_unique_project_id(clean_title, &existing);
    let starter = clean_opt_str(initial_code).unwrap_or(crate::DEFAULT_INITIAL_SCRIPT);
    state.active_project_id.clone_from(&new_id);
    reset_isolated_project_state(
        state,
        String::from(starter),
        alloc::collections::BTreeMap::new(),
        "Create project",
    );
    upsert_active_project_on_disk(state, Some(clean_title))
}

/// Lists all durably persisted projects in `state.storage_dir` (`M39.9`).
pub fn handle_list_projects(state: &StudioInnerState) -> StudioBridgeResponse {
    match upsert_active_project_on_disk(state, None) {
        Ok(active) => StudioBridgeResponse::ProjectsListed(build_project_manager_payload(
            state,
            Some(active),
            None,
        )),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

/// Archives the current project and creates a new durable project on disk (`M39.9`).
pub fn handle_create_project(
    state: &mut StudioInnerState,
    input: &CreateProjectInput,
) -> StudioBridgeResponse {
    if let Err(message) = upsert_active_project_on_disk(state, None) {
        return StudioBridgeResponse::Error { message };
    }
    let title = clean_opt_str(input.new_name.as_deref())
        .or_else(|| clean_opt_str(input.title.as_deref()))
        .or_else(|| clean_opt_str(input.label.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "title"));
    let code =
        clean_opt_str(input.code.as_deref()).or_else(|| clean_opt_str(input.source.as_deref()));
    match create_project_inner(state, title, code) {
        Ok(created) => StudioBridgeResponse::ProjectCreated(build_project_manager_payload(
            state,
            Some(created),
            None,
        )),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

/// Persists the active project and switches to `project_id` from durable disk storage (`M39.9`).
pub fn handle_switch_project(
    state: &mut StudioInnerState,
    input: &SwitchProjectInput,
) -> StudioBridgeResponse {
    let raw_id = clean_opt_str(input.target_id.as_deref())
        .or_else(|| clean_opt_str(input.project_id.as_deref()))
        .or_else(|| clean_opt_str(input.session_hash.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "project_id"));
    let Some(target) = raw_id else {
        return StudioBridgeResponse::Error {
            message: String::from("switch_project requires project_id"),
        };
    };
    if let Err(message) = upsert_active_project_on_disk(state, None) {
        return StudioBridgeResponse::Error { message };
    }
    let target_id = normalize_native_project_id(target);
    let catalog = load_projects_catalog(&state.storage_dir);
    let in_catalog = catalog.iter().find(|e| e.project_id == target_id).cloned();
    let loaded_source = match read_project_source(&state.storage_dir, &target_id) {
        Ok(Some(src)) => src,
        Ok(None) => {
            if in_catalog.is_some() {
                String::from(crate::DEFAULT_INITIAL_SCRIPT)
            } else {
                return StudioBridgeResponse::Error {
                    message: format!("Project '{target_id}' was not found"),
                };
            }
        }
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    state.active_project_id.clone_from(&target_id);
    activate_switched_project_state(state, &target_id, loaded_source);
    let preserved_title = in_catalog.as_ref().map(|e| e.title.as_str());
    match upsert_active_project_on_disk(state, preserved_title) {
        Ok(active) => StudioBridgeResponse::ProjectSwitched(build_project_manager_payload(
            state,
            Some(active),
            None,
        )),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

/// Duplicates the active project under a new title and unique durable project ID (`M39.9`).
pub fn handle_save_project_as(
    state: &mut StudioInnerState,
    input: &SaveProjectAsInput,
) -> StudioBridgeResponse {
    let raw_title = clean_opt_str(input.new_name.as_deref())
        .or_else(|| clean_opt_str(input.title.as_deref()))
        .or_else(|| clean_opt_str(input.label.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "title"));
    let Some(clean_title) = raw_title else {
        return StudioBridgeResponse::Error {
            message: String::from("save_project_as requires a non-empty title"),
        };
    };
    if let Err(message) = upsert_active_project_on_disk(state, None) {
        return StudioBridgeResponse::Error { message };
    }
    let existing = load_projects_catalog(&state.storage_dir);
    let requested_id = clean_opt_str(input.target_id.as_deref())
        .or_else(|| clean_opt_str(input.project_id.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "project_id"))
        .map(normalize_native_project_id)
        .filter(|id| !existing.iter().any(|e| e.project_id == *id));
    let new_id = requested_id.unwrap_or_else(|| generate_unique_project_id(clean_title, &existing));
    let cloned_code = clean_opt_str(input.code.as_deref())
        .or_else(|| clean_opt_str(input.source.as_deref()))
        .map_or_else(|| state.source.clone(), String::from);
    let retained_cas: alloc::collections::BTreeMap<String, String> = state
        .metadata
        .sample_cas_refs
        .iter()
        .filter(|(k, _)| !k.starts_with("__") && cloned_code.contains(k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    state.active_project_id.clone_from(&new_id);
    reset_isolated_project_state(state, cloned_code, retained_cas, "Save project as");
    match upsert_active_project_on_disk(state, Some(clean_title)) {
        Ok(saved) => StudioBridgeResponse::ProjectSavedAs(build_project_manager_payload(
            state,
            Some(saved),
            None,
        )),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

/// Renames a saved project's catalog title without modifying its `.tona` source (`M39.9`).
pub fn handle_rename_project(
    state: &StudioInnerState,
    input: &RenameProjectInput,
) -> StudioBridgeResponse {
    let raw_title = clean_opt_str(input.new_name.as_deref())
        .or_else(|| clean_opt_str(input.title.as_deref()))
        .or_else(|| clean_opt_str(input.label.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "title"));
    let Some(clean_title) = raw_title else {
        return StudioBridgeResponse::Error {
            message: String::from("rename_project requires a non-empty title"),
        };
    };
    let active_id = normalize_native_project_id(&state.active_project_id);
    let target_id = clean_opt_str(input.target_id.as_deref())
        .or_else(|| clean_opt_str(input.project_id.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "project_id"))
        .map_or_else(|| active_id.clone(), normalize_native_project_id);
    let updated = if target_id == active_id {
        match upsert_active_project_on_disk(state, Some(clean_title)) {
            Ok(item) => item,
            Err(message) => return StudioBridgeResponse::Error { message },
        }
    } else {
        let mut entries = load_projects_catalog(&state.storage_dir);
        let Some(slot) = entries.iter_mut().find(|e| e.project_id == target_id) else {
            return StudioBridgeResponse::Error {
                message: format!("Project '{target_id}' was not found"),
            };
        };
        slot.title = String::from(clean_title);
        slot.updated_at_ms = current_unix_ms();
        let cloned = slot.clone();
        if let Err(message) = save_projects_catalog(&state.storage_dir, &entries) {
            return StudioBridgeResponse::Error { message };
        }
        cloned
    };
    StudioBridgeResponse::ProjectRenamed(build_project_manager_payload(state, Some(updated), None))
}

/// Deletes a saved project from `projects_catalog.json` and removes `<project_id>.tona` (`M39.9`).
pub fn handle_delete_project(
    state: &mut StudioInnerState,
    input: &DeleteProjectInput,
) -> StudioBridgeResponse {
    let raw_id = clean_opt_str(input.target_id.as_deref())
        .or_else(|| clean_opt_str(input.project_id.as_deref()))
        .or_else(|| clean_opt_str(input.session_hash.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "project_id"));
    let Some(target) = raw_id else {
        return StudioBridgeResponse::Error {
            message: String::from("delete_project requires project_id"),
        };
    };
    let target_id = normalize_native_project_id(target);
    let mut entries = load_projects_catalog(&state.storage_dir);
    entries.retain(|e| e.project_id != target_id);
    let proj_path = project_source_path(&state.storage_dir, &target_id);
    if let Err(err) = std::fs::remove_file(&proj_path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %proj_path.display(), error = %err, "Failed deleting project .tona file");
    }
    let meta_path = project_sidecar_path(&state.storage_dir, &target_id);
    if let Err(err) = std::fs::remove_file(&meta_path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %meta_path.display(), error = %err, "Failed deleting project .meta.json sidecar");
    }
    if let Err(message) = save_projects_catalog(&state.storage_dir, &entries) {
        return StudioBridgeResponse::Error { message };
    }
    let active_id = normalize_native_project_id(&state.active_project_id);
    let active = if active_id == target_id {
        if let Some(next_proj) = entries.first().cloned() {
            let next_src = match read_project_source(&state.storage_dir, &next_proj.project_id) {
                Ok(Some(s)) => s,
                Ok(None) => String::from(crate::DEFAULT_INITIAL_SCRIPT),
                Err(message) => return StudioBridgeResponse::Error { message },
            };
            state.active_project_id.clone_from(&next_proj.project_id);
            activate_switched_project_state(state, &next_proj.project_id, next_src);
            match upsert_active_project_on_disk(state, Some(&next_proj.title)) {
                Ok(item) => item,
                Err(message) => return StudioBridgeResponse::Error { message },
            }
        } else {
            match create_project_inner(state, Some("Untitled Project"), None) {
                Ok(item) => item,
                Err(message) => return StudioBridgeResponse::Error { message },
            }
        }
    } else {
        match upsert_active_project_on_disk(state, None) {
            Ok(item) => item,
            Err(message) => return StudioBridgeResponse::Error { message },
        }
    };
    StudioBridgeResponse::ProjectDeleted(build_project_manager_payload(
        state,
        Some(active),
        Some(target_id),
    ))
}

/// Imports a `.tona` script either as a new durable project or into the active project (`M39.9`).
pub fn handle_import_tona_file(
    state: &mut StudioInnerState,
    input: &ImportTonaFileInput,
) -> StudioBridgeResponse {
    let source_code = clean_opt_str(input.code.as_deref())
        .or_else(|| clean_opt_str(input.source.as_deref()))
        .or_else(|| clean_opt_str(input.content.as_deref()));
    let Some(source_code) = source_code else {
        return StudioBridgeResponse::Error {
            message: String::from("Imported .tona file cannot be empty"),
        };
    };
    let file_name = clean_opt_str(input.file_path.as_deref())
        .or_else(|| clean_opt_str(input.file_name.as_deref()))
        .or_else(|| clean_opt_str(input.new_name.as_deref()))
        .or_else(|| clean_opt_str(input.label.as_deref()))
        .or_else(|| ev_str(input.event.as_ref(), "file_name"))
        .unwrap_or("imported.tona");
    let open_as_new = input
        .open_as_new_project
        .or_else(|| ev_bool(input.event.as_ref(), "open_as_new_project"))
        .unwrap_or(DEFAULT_OPEN_AS_NEW_PROJECT);
    let derived_title = derive_project_title_from_vs_filename(file_name);
    let active = if open_as_new {
        if let Err(message) = upsert_active_project_on_disk(state, None) {
            return StudioBridgeResponse::Error { message };
        }
        match create_project_inner(state, Some(&derived_title), Some(source_code)) {
            Ok(item) => item,
            Err(message) => return StudioBridgeResponse::Error { message },
        }
    } else {
        apply_project_source_logged(state, String::from(source_code), "Import .tona file");
        match upsert_active_project_on_disk(state, None) {
            Ok(item) => item,
            Err(message) => return StudioBridgeResponse::Error { message },
        }
    };
    StudioBridgeResponse::TonaImported(build_project_manager_payload(state, Some(active), None))
}

/// Dispatches `M39.9` Multi-Project CRUD / FLAC / Stems ZIP and `M39.10` IDE / OT domain events.
pub fn handle_projects_exports_and_ide_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> core::ops::ControlFlow<StudioBridgeResponse, StudioDomainEvent> {
    use core::ops::ControlFlow::{Break, Continue};
    match event {
        StudioDomainEvent::ListProjects => Break(handle_list_projects(state)),
        StudioDomainEvent::CreateProject(input) => Break(handle_create_project(state, &input)),
        StudioDomainEvent::SwitchProject(input) => Break(handle_switch_project(state, &input)),
        StudioDomainEvent::SaveProjectAs(input) => Break(handle_save_project_as(state, &input)),
        StudioDomainEvent::RenameProject(input) => Break(handle_rename_project(state, &input)),
        StudioDomainEvent::DeleteProject(input) => Break(handle_delete_project(state, &input)),
        StudioDomainEvent::ImportTonaFile(input) => Break(handle_import_tona_file(state, &input)),
        StudioDomainEvent::ExportFlacAudio(input) => Break(handle_export_flac_audio(state, &input)),
        StudioDomainEvent::ExportStemsZip(input) => Break(handle_export_stems_zip(state, &input)),
        StudioDomainEvent::GetHoverInfo(input) => Break(handle_get_hover_info(state, &input)),
        StudioDomainEvent::GetDefinitionSpan(input) => {
            Break(handle_get_definition_span(state, &input))
        }
        StudioDomainEvent::RebaseClientPendingEdits(input) => {
            Break(handle_rebase_client_pending_edits(state, &input))
        }
        other => Continue(other),
    }
}
