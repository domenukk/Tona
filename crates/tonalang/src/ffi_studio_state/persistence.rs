use alloc::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{
    HybridSyncChannelKind, JJ_AUTO_KEYFRAME_INTERVAL, JJ_PROJECT_META_TREE_PATH, JjSnapshotSummary,
    JjSyncBundle, PersistedStudioState, StudioEventLogEntry, StudioMergeConflictState,
    StudioPreferences, StudioProjectMetadata, StudioStateSnapshot, StudioThemePaletteSpec,
};
use crate::{
    collab::{compute_sha256_hex, current_unix_ms},
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    lens::extract_document_lens,
    workspace::{JjMerge, TonaJjRepo, TonaWorkspace},
};

pub(crate) fn default_project_metadata() -> StudioProjectMetadata {
    crate::ffi_workspace_ext::default_studio_project_metadata()
}

const MAX_PERSISTED_SIDECAR_DIR_DEPTH: usize = 4;

struct PersistedSidecarDir {
    dir_name: &'static str,
    dir_prefix: &'static str,
}

const PERSISTED_SIDECAR_DIRS: [PersistedSidecarDir; 2] = [
    PersistedSidecarDir {
        dir_name: "patches",
        dir_prefix: tona_studio_protocol::tonarack_patch::TONARACK_PATCH_DIR_PREFIX,
    },
    PersistedSidecarDir {
        dir_name: "models",
        dir_prefix: "models/",
    },
];

fn collect_persisted_sidecar_assets(
    dir: &Path,
    rel_prefix: &str,
    depth: usize,
    runtime: &mut crate::runtime::AudioRuntime,
    out_files: &mut BTreeMap<String, String>,
) {
    if depth > MAX_PERSISTED_SIDECAR_DIR_DEPTH {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(err) => {
            tracing::debug!(dir = %dir.display(), error = %err, "Failed reading persisted sidecar dir");
            return;
        }
    };
    for entry_res in entries {
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                tracing::debug!(dir = %dir.display(), error = %err, "Skipping unreadable entry in sidecar dir");
                continue;
            }
        };
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) => {
                tracing::debug!(path = %entry.path().display(), error = %err, "Skipping sidecar entry without file_type");
                continue;
            }
        };
        if file_type.is_symlink() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        let rel_path = alloc::format!("{rel_prefix}{name_str}");
        if file_type.is_dir() {
            let child_prefix = alloc::format!("{rel_path}/");
            collect_persisted_sidecar_assets(
                &entry.path(),
                &child_prefix,
                depth + 1,
                runtime,
                out_files,
            );
            continue;
        }
        if !file_type.is_file() || !crate::lens::is_workspace_sidecar_asset_key(&rel_path) {
            continue;
        }
        match std::fs::read_to_string(entry.path()) {
            Ok(text) => {
                runtime.set_workspace_patch_file(rel_path.clone(), text.clone());
                out_files.insert(rel_path, text);
            }
            Err(err) => {
                tracing::debug!(path = %rel_path, error = %err, "Failed reading persisted workspace sidecar asset");
            }
        }
    }
}

pub(crate) fn build_studio_inner_state(sample_rate: f32, storage_dir: PathBuf) -> StudioInnerState {
    use crate::{
        collab::{CollabSessionManager, DEFAULT_INITIAL_SCRIPT, SessionStorageBackend},
        runtime::AudioRuntime,
    };
    let mut initial_save_error: Option<String> = None;
    let storage = match SessionStorageBackend::new(storage_dir.clone(), None) {
        Ok(s) => s,
        Err(err) => {
            initial_save_error = Some(err);
            SessionStorageBackend::new_unchecked(storage_dir.clone(), None)
        }
    };
    let collab_manager = CollabSessionManager::new(storage);
    let (
        source,
        workspace,
        jj_repo,
        metadata,
        event_log,
        last_keyframe_revision,
        revision,
        sha256_hex,
        had_valid_state_file,
    ) = if let Some(p) = load_persisted_state(&storage_dir) {
        let exists = state_file_path(&storage_dir).exists();
        (
            p.source,
            p.workspace,
            p.jj_repo,
            p.metadata,
            p.event_log,
            p.last_keyframe_revision,
            p.revision,
            p.sha256_hex,
            exists,
        )
    } else {
        let src = DEFAULT_INITIAL_SCRIPT.to_string();
        let ws = crate::ffi_workspace_ext::default_studio_workspace();
        let meta = default_project_metadata();
        let repo = build_initial_jj_repo(&src, &ws, &meta);
        let sha = compute_sha256_hex(&src);
        (src, ws, repo, meta, Vec::new(), 1, 1, sha, false)
    };
    let mut initial_workspace_files = crate::lens::workspace_files_from_source(&source);
    let ws_root_dir = storage_dir.join("workspace");
    let base_dir_opt = ws_root_dir.is_dir().then_some(ws_root_dir.as_path());
    let init_compiled = crate::compile_with_base_dir_and_virtual_files(
        &source,
        base_dir_opt,
        &initial_workspace_files,
    );
    let lens = crate::lens::extract_document_lens_with_compile_result(&source, &init_compiled);
    let sr_clamped = sample_rate.max(8_000.0);
    let mut runtime = AudioRuntime::new(sr_clamped);
    runtime.patch_base_dir = Some(ws_root_dir.clone());
    runtime.set_subsystem_enabled("video", false);
    if let Some(graph) = init_compiled.graph {
        runtime.load_graph(graph, false);
    }
    let session_launcher = runtime.create_session_launcher();
    let session_launcher_graph_epoch = runtime.graph_epoch;
    let master_punch_in_fx =
        crate::runtime::live_control::MasterPunchInFxProcessor::new(sr_clamped);
    let (last_left, last_right) = runtime.render_live_block(DEFAULT_STEP_FRAMES);
    let route_manager = audio_engine::engine::rt_os::AudioRouteManager::new(
        String::from("Default Studio Output"),
        sr_clamped as u32,
        DEFAULT_STEP_FRAMES as u32,
        2,
    );
    let last_known_good_rev = revision;
    let last_known_good_source = source.clone();
    let last_known_good_lens_json = serialize_document_lens_json(&lens);
    for spec in PERSISTED_SIDECAR_DIRS {
        let sidecar_dir = ws_root_dir.join(spec.dir_name);
        if !sidecar_dir.is_dir() {
            continue;
        }
        collect_persisted_sidecar_assets(
            &sidecar_dir,
            spec.dir_prefix,
            0,
            &mut runtime,
            &mut initial_workspace_files,
        );
    }
    let initial_project_id =
        crate::ffi_studio_events::ffi_studio_events_ext::load_active_project_id_from_disk(
            &storage_dir,
        );
    let mut state = StudioInnerState {
        storage_dir,
        source,
        workspace,
        jj_repo,
        metadata,
        event_log,
        last_keyframe_revision,
        revision,
        sha256_hex,
        lens,
        runtime,
        link_sync: audio_engine::link_sync::LinkTransportSync::new(120.0),
        session_launcher,
        session_launcher_graph_epoch,
        master_punch_in_fx,
        last_left,
        last_right,
        collab_manager,
        active_session_hash: None,
        video_subsystem_enabled: false,
        video_dispatch_count: 0,
        #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
        live_gpu_renderer: None,
        remote_vst_sessions: BTreeMap::new(),
        route_manager,
        calibration_test_tone_enabled: false,
        spatial_head_quaternion: (1.0, 0.0, 0.0, 0.0),
        spatial_output_mode: String::from("binaural"),
        active_track_id: None,
        active_track_file: String::from("main.tona"),
        active_project_id: initial_project_id,
        deep_link_mode: String::from("view"),
        cue_audition_rms: 0.0,
        last_save_error: initial_save_error,
        last_known_good_rev,
        last_known_good_source,
        last_known_good_lens_json,
        active_diagnostics: Vec::new(),
        holding_last_known_good: false,
        redo_stack: Vec::new(),
        persisted_file_digests: BTreeMap::new(),
        workspace_files: initial_workspace_files,
        workspace_rev: revision,
        last_changed_files: Vec::new(),
        last_changed_slices: Vec::new(),
        pending_take: None,
        pending_note_offs: Vec::new(),
        missing_policy: crate::capabilities::MissingPolicy::Error,
        frozen_stem_blobs: BTreeMap::new(),
    };
    crate::ffi::hydrate_persisted_frozen_stems(
        &state.storage_dir,
        &mut state.workspace.manifest,
        &mut state.frozen_stem_blobs,
    );
    if !state.frozen_stem_blobs.is_empty()
        || !state.workspace.manifest.audio_lock.frozen_stems.is_empty()
    {
        let resolved = crate::ffi::compile_studio_source(&state, &state.source);
        state.lens =
            crate::lens::extract_document_lens_with_compile_result(&state.source, &resolved);
        state.last_known_good_lens_json = serialize_document_lens_json(&state.lens);
        if let Some(graph) = resolved.graph {
            state.runtime.load_graph(graph, false);
            let (l, r) = state.runtime.render_live_block(DEFAULT_STEP_FRAMES);
            state.last_left = l;
            state.last_right = r;
        }
    }
    if let Some(restored_env) =
        crate::workspace::TonaSessionEnv::load_from_workspace_dir(&state.storage_dir)
    {
        if restored_env.playhead_beat > 0.0 {
            state.runtime.seek_to_beat(restored_env.playhead_beat);
        }
        if restored_env.active_track_id.is_some() {
            state.active_track_id = restored_env.active_track_id;
        }
        if !restored_env.active_track_file.trim().is_empty() {
            state.active_track_file = restored_env.active_track_file;
        }
    }
    let startup_graph = state.runtime.current_graph.clone();
    crate::ffi::ffi_collab_dispatch::runtime_and_style::prune_stale_track_mix_states_for_graph(
        &mut state.metadata,
        &state.lens,
        startup_graph.as_ref(),
    );
    crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(&mut state);
    if had_valid_state_file {
        persist_session_env_sidecar(&state);
    } else {
        persist_studio_state_to_disk(&mut state);
    }
    state
}

pub(crate) fn serialize_document_lens_json(lens: &crate::lens::TonaDocumentLens) -> String {
    match serde_json::to_string(lens) {
        Ok(json) => json,
        Err(err) => {
            tracing::warn!(error = %err, "Failed to serialize TonaDocumentLens for LKG cache");
            String::new()
        }
    }
}

pub(crate) fn build_initial_jj_repo(
    master_source: &str,
    workspace: &TonaWorkspace,
    metadata: &StudioProjectMetadata,
) -> TonaJjRepo {
    let mut files = BTreeMap::new();
    files.insert(String::from("main.tona"), String::from(master_source));
    for (track_id, src) in &workspace.track_sources {
        let rel = if track_id.starts_with("tracks/") {
            track_id.clone()
        } else {
            format!("tracks/{track_id}.tona")
        };
        files.insert(rel, src.clone());
    }
    match serde_json::to_string(metadata) {
        Ok(meta_json) => {
            files.insert(String::from(JJ_PROJECT_META_TREE_PATH), meta_json);
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to serialize initial StudioProjectMetadata");
        }
    }
    TonaJjRepo::new(
        String::from("local_studio"),
        String::from("Local Producer"),
        files,
        metadata.sample_cas_refs.clone(),
        current_unix_ms(),
    )
}

pub(crate) fn state_file_path(storage_dir: &Path) -> PathBuf {
    storage_dir.join("studio_state.json")
}

pub(crate) fn load_persisted_state(storage_dir: &Path) -> Option<PersistedStudioState> {
    let path = state_file_path(storage_dir);
    if path.exists() {
        match std::fs::read(&path) {
            Ok(bytes) => match super::compact_persistence::deserialize_persisted_state_disk(&bytes)
            {
                Ok(persisted) => return Some(persisted),
                Err(parse_err) => {
                    let unix_ts = current_unix_ms();
                    let corrupt_path =
                        storage_dir.join(format!("studio_state.corrupt.{unix_ts}.json"));
                    eprintln!(
                        "[load_persisted_state] Corrupt studio_state.json at '{}' ({parse_err}); quarantining to '{}'",
                        path.display(),
                        corrupt_path.display()
                    );
                    if let Err(rename_err) = std::fs::rename(&path, &corrupt_path) {
                        eprintln!(
                            "[load_persisted_state] Failed to quarantine corrupt state '{}': {rename_err}",
                            path.display()
                        );
                    }
                }
            },
            Err(read_err) => {
                eprintln!(
                    "[load_persisted_state] Failed to read '{}': {read_err}",
                    path.display()
                );
            }
        }
    }

    crate::ffi_studio_events::ffi_studio_events_ext::recover_studio_state_from_workspace_or_wal(
        storage_dir,
    )
}

/// Durably persists `StudioInnerState` to disk (`M0.13`, `M0.14`).
///
/// Writes `studio_state.json`, `workspace/main.tona`, and `workspace/tracks/*.tona`
/// via [`crate::collab::storage::atomic_write_durable`].
///
/// # Errors
///
/// Returns an `io::Error` if any directory creation, serialization, or atomic write/fsync fails.
pub(crate) fn try_persist_studio_state_to_disk(
    state: &mut StudioInnerState,
) -> std::io::Result<()> {
    std::fs::create_dir_all(&state.storage_dir)?;
    let ws_dir = state.storage_dir.join("workspace");
    let tracks_dir = ws_dir.join("tracks");
    std::fs::create_dir_all(&tracks_dir)?;

    let persisted = PersistedStudioState {
        source: state.source.clone(),
        revision: state.revision,
        sha256_hex: state.sha256_hex.clone(),
        workspace: state.workspace.clone(),
        jj_repo: state.jj_repo.clone(),
        metadata: state.metadata.clone(),
        event_log: state.event_log.clone(),
        last_keyframe_revision: state.last_keyframe_revision,
    };
    let json_bytes = super::compact_persistence::serialize_persisted_state_compact(&persisted)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::collab::storage::atomic_write_durable(
        &state_file_path(&state.storage_dir),
        &json_bytes,
    )?;
    let mut workspace_files = Vec::with_capacity(state.workspace.track_sources.len() + 1);
    workspace_files.push((ws_dir.join(super::JJ_MAIN_TREE_PATH), state.source.clone()));
    for (track_id, src) in &state.workspace.track_sources {
        let file_name = track_id
            .trim_start_matches(super::JJ_TRACKS_TREE_PREFIX)
            .trim_end_matches(crate::workspace::VS_FILE_EXTENSION_WITH_DOT);
        workspace_files.push((
            tracks_dir.join(format!(
                "{file_name}{}",
                crate::workspace::VS_FILE_EXTENSION_WITH_DOT
            )),
            src.clone(),
        ));
    }
    for (rel_path, contents) in &state.workspace_files {
        if crate::lens::is_workspace_sidecar_asset_key(rel_path) {
            let full_path = ws_dir.join(rel_path);
            if let Some(parent) = full_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            workspace_files.push((full_path, contents.clone()));
        }
    }
    for (path, contents) in workspace_files {
        write_if_changed(&mut state.persisted_file_digests, &path, &contents)?;
    }
    extract_session_env_from_state(state).save_to_workspace_dir(&state.storage_dir)?;
    Ok(())
}

/// Durably writes `contents` to `path` unless the bytes last written there (tracked in
/// `digests`) are identical and the file still exists.
fn write_if_changed(
    digests: &mut BTreeMap<PathBuf, String>,
    path: &Path,
    contents: &str,
) -> std::io::Result<()> {
    let digest = compute_sha256_hex(contents);
    if digests.get(path) == Some(&digest) && path.exists() {
        return Ok(());
    }
    crate::collab::storage::atomic_write_durable(path, contents.as_bytes())?;
    digests.insert(path.to_path_buf(), digest);
    Ok(())
}

pub(crate) fn extract_session_env_from_state(
    state: &StudioInnerState,
) -> crate::workspace::TonaSessionEnv {
    let beat = state.runtime.current_beat();
    let loop_len = state
        .runtime
        .current_graph
        .as_ref()
        .map_or(16.0, |g| g.loop_length_beats.max(4.0));
    let wrapped_beat = if loop_len > 0.0 {
        beat.rem_euclid(loop_len)
    } else {
        beat.max(0.0)
    };
    let active_section = state
        .lens
        .sections
        .iter()
        .find(|sec| {
            wrapped_beat >= sec.start_beat && wrapped_beat < sec.start_beat + sec.duration_beats
        })
        .map(|sec| sec.name.trim_start_matches('#').to_string())
        .or_else(|| {
            state.runtime.current_graph.as_ref().and_then(|g| {
                g.sections
                    .iter()
                    .find(|(_, (s, d))| wrapped_beat >= *s && wrapped_beat < *s + *d)
                    .map(|(name, _)| name.clone())
            })
        });
    let sync_mode = match state.runtime.sync_participation_mode() {
        crate::runtime::SyncParticipationMode::GlobalLockstep => String::from("global_lockstep"),
        crate::runtime::SyncParticipationMode::FreeCueSolo => String::from("free_cue_solo"),
        crate::runtime::SyncParticipationMode::QuantizedBarSync => {
            String::from("quantized_bar_sync")
        }
    };
    crate::workspace::TonaSessionEnv::with_transport(
        beat,
        state.runtime.is_running,
        active_section,
        state.lens.loop_region_beats,
        state.lens.loop_enabled,
        current_unix_ms(),
    )
    .with_focus(
        state.active_track_id.clone(),
        state.active_track_file.clone(),
        state.runtime.cue_solo_beat(),
        sync_mode,
    )
}

pub(crate) fn persist_session_env_sidecar(state: &StudioInnerState) {
    if let Err(err) =
        extract_session_env_from_state(state).save_to_workspace_dir(&state.storage_dir)
    {
        eprintln!(
            "[persist_session_env_sidecar] Failed in '{}': {err}",
            state.storage_dir.display()
        );
    }
}

pub(crate) fn persist_studio_state_to_disk(state: &mut StudioInnerState) {
    match try_persist_studio_state_to_disk(state) {
        Ok(()) => state.last_save_error = None,
        Err(err) => {
            let msg = format!(
                "Failed to persist studio state to '{}': {err}",
                state.storage_dir.display()
            );
            eprintln!("[persist_studio_state_to_disk] {msg}");
            state.last_save_error = Some(msg);
        }
    }
}

pub(crate) fn build_sync_bundle(state: &StudioInnerState) -> JjSyncBundle {
    let mut commits = Vec::new();
    if let Some(wc) = state.jj_repo.working_copy_commit() {
        commits.push(wc.clone());
    }
    for cid in state.jj_repo.bookmarks.values() {
        if *cid != state.jj_repo.wc_commit_id
            && let Some(commit) = state.jj_repo.commits.get(cid)
            && !commits.iter().any(|c| c.commit_id == *cid)
        {
            commits.push(commit.clone());
        }
    }
    JjSyncBundle {
        head_change_id: state.jj_repo.wc_change_id.as_str().to_string(),
        head_commit_id: state.jj_repo.wc_commit_id.as_str().to_string(),
        commits,
        sample_cas_refs: state.metadata.sample_cas_refs.clone(),
        keyframe_revision: state.revision,
        keyframe_source: state.source.clone(),
    }
}

pub(crate) fn build_studio_state_snapshot(state: &StudioInnerState) -> StudioStateSnapshot {
    let start_idx = state.event_log.len().saturating_sub(24);
    let mut jj_snapshots: Vec<JjSnapshotSummary> = state
        .jj_repo
        .bookmarks
        .iter()
        .filter_map(|(name, cid)| {
            let commit = state.jj_repo.commits.get(cid)?;
            Some(JjSnapshotSummary {
                bookmark_name: name.clone(),
                change_id: commit.change_id.as_str().to_string(),
                commit_id: commit.commit_id.as_str().to_string(),
                description: commit.description.clone(),
                timestamp_ms: commit.timestamp_ms,
            })
        })
        .collect();
    jj_snapshots.sort_by(|a, b| {
        a.timestamp_ms
            .cmp(&b.timestamp_ms)
            .then_with(|| a.bookmark_name.cmp(&b.bookmark_name))
    });

    let mut active_conflicts = Vec::new();
    let mut merge_conflicts = Vec::new();
    if let Some(wc) = state.jj_repo.working_copy_commit() {
        for (path, merge_val) in &wc.tree.files {
            if path != JJ_PROJECT_META_TREE_PATH
                && let JjMerge::Conflicted { base, sides } = merge_val
            {
                let side_a = sides.first().cloned().unwrap_or_else(String::new);
                let side_b = sides.get(1).cloned().unwrap_or_else(String::new);
                let idx = active_conflicts.len();
                merge_conflicts.push(crate::ffi_workspace_ext::build_musical_conflict_prompt(
                    idx, path, base, &side_a, &side_b,
                ));
                active_conflicts.push(StudioMergeConflictState {
                    file_path: path.clone(),
                    base_source: (**base).clone(),
                    side_a_source: side_a,
                    side_b_source: side_b,
                });
            }
        }
    }

    let save_state = if state.last_save_error.is_some() {
        String::from("error")
    } else {
        String::from("saved_local")
    };
    let active_theme_spec = serde_json::from_str::<StudioPreferences>(
        &state.metadata.preferences_json,
    )
    .map_or_else(
        |err| {
            if !state.metadata.preferences_json.trim().is_empty() {
                tracing::debug!(error = %err, "Invalid preferences_json; using arcade_pop theme");
            }
            StudioThemePaletteSpec::arcade_pop()
        },
        |prefs| StudioThemePaletteSpec::resolve_by_id(&prefs.user.theme_preset),
    );
    let session_env = extract_session_env_from_state(state);
    let session_env_vars = session_env.to_env_vars();
    let mut clip_warp_markers = BTreeMap::new();
    for entry in crate::lens::modulators::extract_all_clip_warp_markers_ast(&state.source) {
        let key =
            crate::lens::modulators::clip_warp_marker_state_key(&entry.track_id, entry.start_beat);
        clip_warp_markers.insert(key, entry.markers);
    }
    let mut cell_follow_actions = BTreeMap::new();
    for spec in
        crate::runtime::live_control::session_launcher::extract_cell_follow_actions_from_source(
            &state.source,
        )
    {
        if let Some(sec_idx) = state.lens.sections.iter().position(|s| {
            s.name
                .trim_start_matches('#')
                .eq_ignore_ascii_case(&spec.section_name)
        }) {
            cell_follow_actions.insert(
                format!("{sec_idx}:{}", spec.track_id.to_ascii_lowercase()),
                spec.action,
            );
        }
    }

    StudioStateSnapshot {
        revision: state.revision,
        jj_working_copy_change_id: state.jj_repo.wc_change_id.as_str().to_string(),
        jj_working_copy_commit_id: state.jj_repo.wc_commit_id.as_str().to_string(),
        jj_op_count: state.jj_repo.op_log.len(),
        forked_from_change_id: state
            .jj_repo
            .fork_origin
            .as_ref()
            .map(|o| o.upstream_change_id.as_str().to_string()),
        last_keyframe_revision: state.last_keyframe_revision,
        metadata: state.metadata.clone(),
        recent_events: state.event_log[start_idx..].to_vec(),
        latest_sync_bundle: Some(build_sync_bundle(state)),
        jj_snapshots,
        active_conflicts,
        musical_conflicts: merge_conflicts.clone(),
        merge_conflicts,
        active_peers: Vec::new(),
        active_track_id: state.active_track_id.clone(),
        active_track_file: state.active_track_file.clone(),
        current_beat: state.runtime.current_beat,
        deep_link_mode: state.deep_link_mode.clone(),
        holding_last_known_good: state.holding_last_known_good,
        last_known_good_rev: state.last_known_good_rev,
        last_known_good_source: state.last_known_good_source.clone(),
        last_known_good_lens_json: state.last_known_good_lens_json.clone(),
        diagnostics: state.active_diagnostics.clone(),
        save_state,
        save_error: state.last_save_error.clone(),
        active_theme_spec,
        session_env,
        session_env_vars,
        workspace_files: state.workspace_files.clone(),
        workspace_rev: state.workspace_rev,
        changed_files: state.last_changed_files.clone(),
        changed_slices: state.last_changed_slices.clone(),
        clip_warp_markers,
        cell_follow_actions,
    }
}

pub(crate) fn record_mutation_and_persist(
    state: &mut StudioInnerState,
    description: &str,
    sync_channel: HybridSyncChannelKind,
) {
    let now = current_unix_ms();
    let mut updated_files = Vec::with_capacity(state.workspace.track_sources.len() + 2);
    updated_files.push((String::from("main.tona"), state.source.clone()));
    for (track_id, src) in &state.workspace.track_sources {
        let rel = if track_id.starts_with("tracks/") {
            track_id.clone()
        } else {
            format!("tracks/{track_id}.tona")
        };
        updated_files.push((rel, src.clone()));
    }
    match serde_json::to_string(&state.metadata) {
        Ok(meta_json) => {
            updated_files.push((String::from(JJ_PROJECT_META_TREE_PATH), meta_json));
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to serialize StudioProjectMetadata for jj working copy");
        }
    }
    let commit_id = state.jj_repo.snapshot_working_copy_multi(
        updated_files,
        Some(state.metadata.sample_cas_refs.clone()),
        description,
        now,
    );

    if sync_channel == HybridSyncChannelKind::JjTreeAndCasKeyframe
        || state.revision.saturating_sub(state.last_keyframe_revision) >= JJ_AUTO_KEYFRAME_INTERVAL
    {
        state.last_keyframe_revision = state.revision;
    }

    let seq = state.event_log.last().map_or(1, |e| e.seq + 1);
    state.event_log.push(StudioEventLogEntry {
        seq,
        timestamp_ms: now,
        description: String::from(description),
        sync_channel,
        jj_change_id: state.jj_repo.wc_change_id.as_str().to_string(),
        jj_commit_id: commit_id.as_str().to_string(),
        jj_op_id: state.jj_repo.op_log.len().saturating_sub(1),
    });
    if state.event_log.len() > 32 {
        let drain_count = state.event_log.len() - 32;
        state.event_log.drain(0..drain_count);
    }

    persist_studio_state_to_disk(state);
}

pub(crate) fn apply_ui_intent_source_and_persist(
    state: &mut StudioInnerState,
    candidate_source: String,
    quantized: bool,
    description: &str,
) -> StudioBridgeResponse {
    let formatted = crate::formatter::format_script(&candidate_source);
    let mut sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    match crate::lexer::Lexer::new(&state.source).tokenize() {
        Ok(prev_tokens) => {
            for tok in prev_tokens {
                if tok.token_type == crate::types::TokenType::String {
                    let trimmed = tok.value.trim_matches('"').trim();
                    if !trimmed.is_empty() && !sample_keys.iter().any(|k| k == trimmed) {
                        sample_keys.push(trimmed.to_owned());
                    }
                }
            }
        }
        Err(err) => {
            tracing::debug!(
                error = %err,
                "Skipping previous-source sample key scan due to lex error"
            );
        }
    }
    let compile_res =
        match crate::ffi_workspace_ext::validate_ui_intent_candidate_source_with_samples(
            &formatted,
            Some(&state.storage_dir),
            &sample_keys,
        ) {
            Ok(res) => res,
            Err(message) => {
                tracing::warn!("Rejecting invalid UI intent candidate source: {message}");
                return StudioBridgeResponse::Error { message };
            }
        };
    state.redo_stack.clear();
    apply_new_source_with_compile_result_and_persist(
        state,
        formatted,
        compile_res,
        quantized,
        description,
    )
}

pub(crate) fn apply_new_source_and_persist(
    state: &mut StudioInnerState,
    new_source: String,
    quantized: bool,
    description: &str,
) -> StudioBridgeResponse {
    state.redo_stack.clear();
    let compile_res = crate::ffi::compile_studio_source(state, &new_source);
    apply_new_source_with_compile_result_and_persist(
        state,
        new_source,
        compile_res,
        quantized,
        description,
    )
}

pub(crate) fn apply_new_source_with_compile_result_and_persist(
    state: &mut StudioInnerState,
    new_source: String,
    compile_res: crate::CompileResult,
    quantized: bool,
    description: &str,
) -> StudioBridgeResponse {
    let active_diags = crate::ffi_workspace_ext::build_studio_compile_diagnostics(
        &new_source,
        &compile_res.diagnostics,
    );
    let has_compile_errors = compile_res.graph.is_none()
        || active_diags
            .iter()
            .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR);

    state.redo_stack.clear();
    let mut next_ws_files = crate::lens::workspace_files_from_source(&new_source);
    crate::lens::preserve_workspace_companion_files(&state.workspace_files, &mut next_ws_files);
    let changed_files = crate::lens::diff_workspace_files(&state.workspace_files, &next_ws_files);
    if !changed_files.is_empty() {
        state.workspace_rev = state.workspace_rev.saturating_add(1);
    }
    state.workspace_files = next_ws_files;
    state.last_changed_files = changed_files;
    state.last_changed_slices = vec![
        String::from("code"),
        String::from("tracks"),
        String::from("clips"),
        String::from("workspace"),
    ];
    state.source = new_source;
    state.workspace.master_source.clone_from(&state.source);
    state.revision += 1;
    state.sha256_hex = compute_sha256_hex(&state.source);

    if has_compile_errors {
        state.holding_last_known_good = true;
        state.active_diagnostics = active_diags;
        let current_lens =
            crate::lens::extract_document_lens_with_compile_result(&state.source, &compile_res);
        let mut retained_lens = serde_json::from_str::<crate::lens::TonaDocumentLens>(
            &state.last_known_good_lens_json,
        )
        .unwrap_or_else(|err| {
            tracing::debug!(error = %err, "Re-extracting LKG lens from last_known_good_source");
            extract_document_lens(&state.last_known_good_source)
        });
        if !current_lens.in_code_values.is_empty() {
            retained_lens.in_code_values = current_lens.in_code_values;
        }
        if !current_lens.melodic_sequences.is_empty() {
            retained_lens.melodic_sequences = current_lens.melodic_sequences;
        }
        if !current_lens.instruments.is_empty() {
            retained_lens.instruments = current_lens.instruments;
        }
        if !current_lens.device_chains.is_empty() {
            retained_lens.device_chains = current_lens.device_chains;
        }
        if !current_lens.mix_rows.is_empty() {
            retained_lens.mix_rows = current_lens.mix_rows;
        }
        if !current_lens.track_groups.is_empty() {
            retained_lens.track_groups = current_lens.track_groups;
        }
        retained_lens.diagnostics = compile_res.diagnostics;
        retained_lens.semantic_tokens = current_lens.semantic_tokens;
        state.lens = retained_lens;
        let (l, r) = state.runtime.render_live_block(DEFAULT_STEP_FRAMES);
        state.last_left = l;
        state.last_right = r;
    } else {
        state.holding_last_known_good = false;
        state.active_diagnostics.clear();
        state.lens =
            crate::lens::extract_document_lens_with_compile_result(&state.source, &compile_res);
        crate::ffi::ffi_collab_dispatch::runtime_and_style::prune_stale_track_mix_states_for_graph(
            &mut state.metadata,
            &state.lens,
            compile_res.graph.as_ref(),
        );
        state.last_known_good_source.clone_from(&state.source);
        state.last_known_good_rev = state.revision;
        state.last_known_good_lens_json = serialize_document_lens_json(&state.lens);
        crate::ffi_workspace_ext::sync_arrangement_clips_from_source_with_samples(
            &mut state.metadata,
            &state.source,
            &state.lens,
            |key| state.runtime.sample_bank.get(key),
        );
        crate::ffi_workspace_ext::sync_workspace_track_stems_from_source(
            &mut state.workspace,
            &mut state.metadata,
            &state.source,
            &state.lens,
        );
        if let Some(graph) = compile_res.graph {
            crate::ffi::ffi_collab_dispatch::runtime_and_style::flush_pending_note_offs(state);
            state.runtime.load_graph(graph, quantized);
            crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(
                state,
            );
            crate::ffi::ffi_collab_dispatch::runtime_and_style::step_studio_live_block(
                state,
                DEFAULT_STEP_FRAMES,
            );
        }
    }

    let collab_err = if let Some(ref hash) = state.active_session_hash
        && let Err(err) =
            state
                .collab_manager
                .try_sync_authoritative_source(hash, &state.source, description)
    {
        Some(err.to_string())
    } else {
        None
    };

    record_mutation_and_persist(
        state,
        description,
        HybridSyncChannelKind::LiveWebSocketEphemeral,
    );
    if state.last_save_error.is_none() && collab_err.is_some() {
        state.last_save_error = collab_err;
    }
    snapshot_document_and_studio_response(state)
}

pub(crate) fn snapshot_document_and_studio_response(
    state: &StudioInnerState,
) -> StudioBridgeResponse {
    let telemetry = state
        .runtime
        .capture_telemetry_frame(&state.last_left, &state.last_right);
    let save_state = if state.last_save_error.is_some() {
        String::from("error")
    } else {
        String::from("saved_local")
    };
    let studio_snapshot = build_studio_state_snapshot(state);
    StudioBridgeResponse::DocumentUpdated {
        code: state.source.clone(),
        revision: state.revision,
        sha256_hex: state.sha256_hex.clone(),
        lens: Box::new(state.lens.clone()),
        telemetry,
        holding_last_known_good: state.holding_last_known_good,
        last_known_good_rev: state.last_known_good_rev,
        diagnostics: state.active_diagnostics.clone(),
        studio_state: Some(Box::new(studio_snapshot)),
        save_state,
        save_error: state.last_save_error.clone(),
        workspace_files: state.workspace_files.clone(),
        workspace_rev: state.workspace_rev,
        changed_files: state.last_changed_files.clone(),
        changed_slices: state.last_changed_slices.clone(),
    }
}
