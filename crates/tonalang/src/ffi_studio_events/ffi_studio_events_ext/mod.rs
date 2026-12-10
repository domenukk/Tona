mod handlers;
pub mod selection_and_sections;

use alloc::collections::BTreeMap;
use std::path::Path;

pub use handlers::*;
pub use selection_and_sections::*;
use serde::{Deserialize, Deserializer};

use crate::{
    collab::{compute_sha256_hex, current_unix_ms},
    ffi::{StudioBridgeResponse, StudioInnerState},
    ffi_studio_state::{
        HybridSyncChannelKind, PersistedStudioState, StudioDomainEvent, StudioTrackMixState,
        apply_new_source_and_persist, apply_ui_intent_source_and_persist, build_initial_jj_repo,
        record_mutation_and_persist, snapshot_document_and_studio_response,
    },
    ffi_workspace_ext::{
        ensure_track_clips_populated_for_source, resolve_script_track_ident,
        restore_working_copy_from_jj,
    },
    lens::{
        TrackMixMutation, apply_value_scrub, extract_document_lens, mix::materialize_and_update_mix,
    },
    studio_preferences::StudioPreferences,
    workspace::{JjCommitId, TonaWorkspace},
};

/// Deserializes a `Vec<String>` where elements may be JSON strings or numbers (e.g. `[1, 2]` or `["clip_1"]`).
pub fn deserialize_string_or_number_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw: Option<Vec<serde_json::Value>> = Option::deserialize(deserializer)?;
    let Some(items) = raw else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            serde_json::Value::String(s) => out.push(s),
            serde_json::Value::Number(n) => out.push(n.to_string()),
            _ => {}
        }
    }
    Ok(out)
}

/// First bar of the song timeline (SPEC §13: song positions are 1-based bars).
const FIRST_SONG_BAR: f64 = 1.0;
/// Bar distance within which a tempo node gesture addresses an existing node.
pub const TEMPO_NODE_BAR_TOLERANCE: f64 = 0.2;

/// Lowers a tempo node `(bar, bpm)` to source. The tempo at bar 1 is the `bpm:` song setting
/// (SPEC §4), and a `bpm` lane's first value must match it or start after bar 1 (SPEC §13.4), so
/// a bar-1 node rewrites `bpm:` while later nodes add or move a point in the `bpm` lane (§19).
#[must_use]
pub fn lower_tempo_node_to_source(
    source: &str,
    lens: &crate::lens::TonaDocumentLens,
    (bar, bpm): (f64, f64),
    curve_tag: &str,
) -> Option<String> {
    if bar < FIRST_SONG_BAR + TEMPO_NODE_BAR_TOLERANCE {
        Some(rewrite_song_bpm_setting(source, lens, bpm))
    } else {
        crate::lens::workspace::update_song_automation_lane(
            source,
            lens,
            "bpm",
            bar,
            format!("{bpm:.1}"),
            bpm,
            curve_tag,
        )
    }
}

/// Rewrites the `bpm:` song setting (SPEC §4: the tempo at bar 1) to `bpm`, inserting the
/// setting at the top of the file when the source has none.
#[must_use]
pub fn rewrite_song_bpm_setting(
    source: &str,
    lens: &crate::lens::TonaDocumentLens,
    bpm: f64,
) -> String {
    if let Some(bpm_lens) = lens
        .in_code_values
        .iter()
        .find(|v| v.owner_id == "global" && v.param_name.eq_ignore_ascii_case("bpm"))
    {
        match apply_value_scrub(
            source,
            bpm_lens.span.start_byte,
            bpm_lens.span.end_byte,
            bpm,
            bpm_lens.unit.as_deref(),
        ) {
            Ok(edit) => return edit.new_source,
            Err(err) => {
                tracing::debug!(error = %err, "Failed scrubbing global bpm span; prepending bpm line");
            }
        }
    }
    format!(
        r#"bpm: {bpm:.1}
{source}"#
    )
}

#[derive(Debug, Default, Deserialize)]
struct InboundExportWorkspaceFilesDto {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    workspace_files: BTreeMap<String, String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    event: Option<InboundNestedWorkspaceFilesDto>,
}

#[derive(Debug, Default, Deserialize)]
struct InboundNestedWorkspaceFilesDto {
    #[serde(default)]
    workspace_files: BTreeMap<String, String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
}

fn try_recompose_export_code_from_request(val: &serde_json::Value) -> Option<String> {
    let parsed = match serde_json::from_value::<InboundExportWorkspaceFilesDto>(val.clone()) {
        Ok(dto) => dto,
        Err(err) => {
            tracing::trace!(error = %err, "Export request had no workspace_files map");
            return None;
        }
    };
    let mut merged = parsed.files;
    merged.extend(parsed.workspace_files);
    if let Some(ev) = parsed.event {
        merged.extend(ev.files);
        merged.extend(ev.workspace_files);
    }
    if merged.is_empty() {
        return None;
    }
    let raw_main = parsed
        .code
        .as_deref()
        .or(parsed.source.as_deref())
        .or_else(|| {
            merged
                .get("main.tona")
                .or_else(|| merged.get("main.vs"))
                .map(String::as_str)
        })?;
    if raw_main.trim().is_empty() {
        return None;
    }
    Some(crate::ffi_offline_render::recompose_workspace_source_for_export(raw_main, &merged))
}

pub fn normalize_studio_bridge_request_json(mut val: serde_json::Value) -> serde_json::Value {
    let recomposed_export_code = try_recompose_export_code_from_request(&val);
    if let Some(obj) = val.as_object_mut()
        && let Some(cmd) = obj
            .get("cmd")
            .and_then(serde_json::Value::as_str)
            .map(String::from)
    {
        if matches!(
            cmd.as_str(),
            "render_offline_audio"
                | "render_mastered_offline_audio"
                | "export_flac_audio"
                | "export_stems_zip"
        ) && let Some(recomposed) = recomposed_export_code
        {
            obj.insert(String::from("code"), serde_json::Value::String(recomposed));
        }
        if obj.contains_key("effect_module") {
            obj.remove("effect_id");
            obj.remove("module_type");
        }
        if obj.contains_key("new_tag") {
            obj.remove("tag");
        }
        match cmd.as_str() {
            "insert_effect" if obj.get("slot_index").is_some() => {
                obj.insert(
                    String::from("cmd"),
                    serde_json::Value::String(String::from("insert_effect_at_slot")),
                );
            }
            "scrub_in_code_value"
                if obj.get("line").is_some()
                    || obj.get("col").is_some()
                    || obj.get("delta").is_some()
                    || obj.get("new_value").is_none() =>
            {
                obj.insert(
                    String::from("cmd"),
                    serde_json::Value::String(String::from("scrub_in_code_value_at_line")),
                );
            }
            "select_in_code_tag" if obj.get("line").is_some() => {
                obj.insert(
                    String::from("cmd"),
                    serde_json::Value::String(String::from("select_in_code_tag_at_line")),
                );
            }
            "render_offline_audio"
                if obj.get("dither").is_some()
                    || obj.get("dither_mode").is_some()
                    || obj.get("normalize").is_some()
                    || obj.get("normalize_mode").is_some()
                    || obj.get("mode").is_some()
                    || obj.get("event").is_some()
                    || obj.get("code").is_some()
                    || obj.get("source").is_some() =>
            {
                obj.insert(
                    String::from("cmd"),
                    serde_json::Value::String(String::from("render_mastered_offline_audio")),
                );
            }
            "update_piano_roll_step" => {
                let notes_empty = obj
                    .get("note_names")
                    .and_then(serde_json::Value::as_array)
                    .is_none_or(Vec::is_empty);
                if notes_empty
                    && let (Some(from_n), Some(to_n)) = (
                        obj.get("from_note").and_then(serde_json::Value::as_str),
                        obj.get("to_note").and_then(serde_json::Value::as_str),
                    )
                    && !from_n.trim().is_empty()
                    && !to_n.trim().is_empty()
                {
                    let glide = format!("{}->{}", from_n.trim(), to_n.trim());
                    obj.insert(String::from("note_names"), serde_json::json!([glide]));
                }
            }
            "apply_workspace_file_edit" => {
                let p = obj
                    .remove("relative_path")
                    .or_else(|| obj.remove("path"))
                    .or_else(|| obj.remove("track_file"));
                obj.remove("path");
                obj.remove("track_file");
                if let Some(p_val) = p {
                    obj.insert(String::from("relative_path"), p_val);
                }
                let c = obj
                    .remove("content")
                    .or_else(|| obj.remove("text"))
                    .or_else(|| obj.remove("stem_source"))
                    .or_else(|| obj.remove("code"));
                obj.remove("text");
                obj.remove("stem_source");
                obj.remove("code");
                if let Some(c_val) = c {
                    obj.insert(String::from("content"), c_val);
                }
            }
            "push_take_input_pcm" => {
                let mut raw_le_bytes: Vec<u8> = Vec::new();
                if let Some(arr) = obj.get("samples").and_then(serde_json::Value::as_array) {
                    for pair in arr {
                        if let Some(lr) = pair.as_array()
                            && lr.len() >= 2
                        {
                            let l = lr[0].as_f64().unwrap_or(0.0) as f32;
                            let r = lr[1].as_f64().unwrap_or(0.0) as f32;
                            raw_le_bytes.extend_from_slice(&l.to_le_bytes());
                            raw_le_bytes.extend_from_slice(&r.to_le_bytes());
                        }
                    }
                } else if let Some(arr) =
                    obj.get("interleaved").and_then(serde_json::Value::as_array)
                {
                    for pair in arr.as_chunks::<2>().0 {
                        let l = pair[0].as_f64().unwrap_or(0.0) as f32;
                        let r = pair[1].as_f64().unwrap_or(0.0) as f32;
                        raw_le_bytes.extend_from_slice(&l.to_le_bytes());
                        raw_le_bytes.extend_from_slice(&r.to_le_bytes());
                    }
                }
                obj.insert(
                    String::from("cmd"),
                    serde_json::Value::String(String::from("load_custom_sample_wav")),
                );
                obj.insert(
                    String::from("sample_name"),
                    serde_json::Value::String(String::from(
                        crate::ffi_studio_events::TAKE_INPUT_PCM_SENTINEL,
                    )),
                );
                obj.insert(String::from("wav_bytes"), serde_json::json!(raw_le_bytes));
            }
            "route_track_to_bus"
            | "set_track_stereo_width"
            | "set_track_phase_invert"
            | "set_track_send_pre_fader"
            | "save_user_device_preset"
            | "delete_user_device_preset"
            | "list_user_device_presets"
            | "save_user_song_preset"
            | "delete_user_song_preset"
            | "list_user_song_presets"
            | "apply_device_preset"
            | "toggle_device_bypass"
            | "upsert_user_macro"
            | "rename_user_macro"
            | "remove_user_macro"
            | "add_section"
            | "rename_section"
            | "delete_section"
            | "paste_arrangement_clip"
            | "set_clip_color"
            | "rename_arrangement_clip"
            | "note_off"
            | "set_cell_follow_action"
            | "update_track_eq_band"
            | "diff_jj_commits"
            | "jj_diff"
            | "compute_jj_diff" => {
                let mut event_map = serde_json::Map::new();
                let nested_event = obj.remove("event");
                for (k, v) in std::mem::take(obj) {
                    if k != "cmd" {
                        event_map.insert(k, v);
                    }
                }
                if let Some(serde_json::Value::Object(nested)) = nested_event {
                    for (k, v) in nested {
                        match k.as_str() {
                            "name" | "old_name" => {
                                event_map.remove("var_name");
                                event_map.remove("preset");
                            }
                            "value" => {
                                event_map.remove("new_value");
                            }
                            "send_bus" => {
                                event_map.remove("target_id");
                            }
                            "device_type" => {
                                event_map.remove("module_type");
                                event_map.remove("effect_module");
                            }
                            "args" => {
                                event_map.remove("args_code");
                            }
                            _ => {}
                        }
                        event_map.insert(k, v);
                    }
                }
                event_map.insert(String::from("event_kind"), serde_json::Value::String(cmd));
                obj.insert(
                    String::from("cmd"),
                    serde_json::Value::String(String::from("dispatch_studio_event")),
                );
                obj.insert(String::from("event"), serde_json::Value::Object(event_map));
            }
            _ => {}
        }
    }
    val
}

fn read_non_empty_vs_file(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(content) if !content.trim().is_empty() => Some(content),
        Ok(_) => None,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed reading workspace recovery file");
            None
        }
    }
}

const DEFAULT_ROUTE_BLUETOOTH_A2DP: bool = false;

pub fn recover_studio_state_from_workspace_or_wal(
    storage_dir: &Path,
) -> Option<PersistedStudioState> {
    let ws_main = storage_dir.join("workspace").join("main.tona");
    let root_main = storage_dir.join("main.tona");
    let mut recovered_master =
        read_non_empty_vs_file(&ws_main).or_else(|| read_non_empty_vs_file(&root_main));

    let mut recovered_tracks = BTreeMap::new();
    for tracks_dir in [
        storage_dir.join("workspace").join("tracks"),
        storage_dir.join("tracks"),
    ] {
        let entries = match std::fs::read_dir(&tracks_dir) {
            Ok(iter) => iter,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                tracing::warn!(dir = %tracks_dir.display(), error = %err, "Failed reading tracks dir during recovery");
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("tona" | "vs")
            ) && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && let Some(src) = read_non_empty_vs_file(&path)
            {
                recovered_tracks.entry(stem.to_string()).or_insert(src);
            }
        }
    }

    let mut recovered_rev = 1u64;
    for wal_dir in [storage_dir.to_path_buf(), storage_dir.join("sessions")] {
        let entries = match std::fs::read_dir(&wal_dir) {
            Ok(iter) => iter,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                tracing::warn!(dir = %wal_dir.display(), error = %err, "Failed reading WAL dir during recovery");
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if (!Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wal"))
                && !name.ends_with(".wal.jsonl"))
                || !path.is_file()
            {
                continue;
            }
            let raw = match std::fs::read_to_string(&path) {
                Ok(content) => content,
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "Failed reading WAL file during recovery");
                    continue;
                }
            };
            for line in raw.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<crate::collab::SessionRevisionEntry>(trimmed) {
                    Ok(wal_entry)
                        if wal_entry.revision >= recovered_rev
                            && !wal_entry.source_snapshot.trim().is_empty() =>
                    {
                        recovered_rev = wal_entry.revision;
                        if recovered_master.is_none() {
                            recovered_master = Some(wal_entry.source_snapshot);
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::debug!(path = %path.display(), error = %err, "Skipping malformed WAL entry line");
                    }
                }
            }
        }
    }

    if recovered_master.is_none() && recovered_tracks.is_empty() {
        return None;
    }

    let source =
        recovered_master.unwrap_or_else(|| crate::collab::DEFAULT_INITIAL_SCRIPT.to_string());
    let mut ws = if recovered_tracks.is_empty() {
        crate::ffi_workspace_ext::default_studio_workspace()
    } else {
        TonaWorkspace::from_bare_sources(source.clone(), recovered_tracks)
    };
    ws.master_source.clone_from(&source);
    let metadata =
        crate::ffi_clip_derivation::derive_project_metadata_from_workspace(&source, &ws, None);
    let jj_repo = build_initial_jj_repo(&source, &ws, &metadata);
    let sha256_hex = compute_sha256_hex(&source);

    Some(PersistedStudioState {
        source,
        revision: recovered_rev.max(1),
        sha256_hex,
        workspace: ws,
        jj_repo,
        metadata,
        event_log: Vec::new(),
        last_keyframe_revision: 1,
    })
}

pub fn plan_workspace_or_system_mutation(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> (Option<String>, String, HybridSyncChannelKind) {
    let mut description = String::from("Studio event");
    let mut sync_channel = HybridSyncChannelKind::LiveWebSocketEphemeral;

    match event {
        StudioDomainEvent::SpawnTrackFile {
            file_path,
            track_id,
            track_name,
            color_hex,
            initial_source,
        } => {
            if !state.metadata.workspace_track_files.contains(&file_path) {
                state.metadata.workspace_track_files.push(file_path.clone());
            }
            state.workspace.upsert_track_with_path(
                &track_id,
                &track_name,
                &color_hex,
                &file_path,
                &initial_source,
            );
            state
                .workspace_files
                .insert(file_path.clone(), initial_source.clone());
            let track_lens = extract_document_lens(&initial_source);
            ensure_track_clips_populated_for_source(
                &mut state.metadata,
                &track_id,
                &initial_source,
                &track_lens,
            );
            if !state
                .metadata
                .track_mix_states
                .iter()
                .any(|t| t.track_id == track_id)
            {
                state.metadata.track_mix_states.push(StudioTrackMixState {
                    track_id: track_id.clone(),
                    track_name: track_name.clone(),
                    color_hex: color_hex.clone(),
                    volume_db: -3.0,
                    pan: 0.0,
                    muted: false,
                    soloed: false,
                    armed: false,
                    send_reverb: 0.2,
                    send_delay: 0.15,
                    output_bus: String::from("Master"),
                    file_path: file_path.clone(),
                });
            }
            description = format!("Spawn track file {file_path}");
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::SavePreferences { preferences_json } => {
            state.metadata.preferences_json = preferences_json;
            description = String::from("Save studio preferences");
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::JjForkProject {
            new_author_peer_id,
            new_author_name,
            upstream_session_hash,
        } => {
            state.jj_repo = state.jj_repo.fork_project(
                &new_author_peer_id,
                &new_author_name,
                &upstream_session_hash,
                current_unix_ms(),
            );
            description = format!("Fork project as {new_author_name}");
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::JjCreateKeyframeSnapshot { label } => {
            let now = current_unix_ms();
            let (_, cid) = state.jj_repo.jj_new(&label, now);
            state.jj_repo.set_bookmark("latest_keyframe", cid);
            state.last_keyframe_revision = state.revision;
            description = format!("Keyframe snapshot: {label}");
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::AudioRouteEvent {
            event_type,
            device_name,
            input_device,
            is_bluetooth_a2dp,
            sample_rate,
            buffer_frames,
            channels,
            output_latency_ms,
        } => {
            use audio_engine::engine::rt_os::{AudioRouteTransportState, RouteChangeEvent};
            if state.last_left.len() < 128 {
                state.last_left.resize(128, 0.25);
            }
            if state.last_right.len() < 128 {
                state.last_right.resize(128, 0.25);
            }
            let route_ev = match event_type.as_str() {
                "old_device_unavailable" | "unplug" | "headphone_unplug" => {
                    RouteChangeEvent::OldDeviceUnavailable { device_name }
                }
                "new_device_available" | "plug" => RouteChangeEvent::NewDeviceAvailable {
                    device_name,
                    is_bluetooth_a2dp: is_bluetooth_a2dp.unwrap_or(DEFAULT_ROUTE_BLUETOOTH_A2DP),
                    sample_rate: sample_rate.unwrap_or(48_000),
                    channels: channels.unwrap_or(2),
                    output_latency_ms: output_latency_ms.unwrap_or(10.0),
                },
                _ => RouteChangeEvent::UserSelectedDevice {
                    output_device: device_name,
                    input_device: input_device
                        .unwrap_or_else(|| String::from("Default Studio Input")),
                    is_bluetooth_a2dp: is_bluetooth_a2dp.unwrap_or(DEFAULT_ROUTE_BLUETOOTH_A2DP),
                    sample_rate: sample_rate.unwrap_or(48_000),
                    buffer_frames: buffer_frames.unwrap_or(128),
                    channels: channels.unwrap_or(2),
                    output_latency_ms: output_latency_ms.unwrap_or(10.0),
                },
            };
            let transport_state = state.route_manager.handle_route_event(
                route_ev,
                &mut state.last_left,
                &mut state.last_right,
            );
            if transport_state == AudioRouteTransportState::PausedByHeadphoneUnplug {
                state.runtime.pause();
            }
            state.runtime.sample_rate = (state.route_manager.sample_rate as f32).max(8_000.0);
            description = format!("Audio route event: {event_type}");
        }
        StudioDomainEvent::JjImportSyncBundle { bundle } => {
            for commit in &bundle.commits {
                state
                    .jj_repo
                    .commits
                    .entry(commit.commit_id.clone())
                    .or_insert_with(|| commit.clone());
            }
            for (k, v) in &bundle.sample_cas_refs {
                state.metadata.sample_cas_refs.insert(k.clone(), v.clone());
            }
            let incoming_id = JjCommitId(bundle.head_commit_id.clone());
            if state.jj_repo.commits.contains_key(&incoming_id) {
                state.jj_repo.wc_commit_id = incoming_id;
                state.jj_repo.wc_change_id = crate::workspace::JjChangeId(bundle.head_change_id);
                restore_working_copy_from_jj(state);
            }
            description = String::from("Import jj sync bundle");
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        _ => {}
    }

    (None, description, sync_channel)
}

pub fn handle_extended_studio_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> Option<StudioBridgeResponse> {
    match event {
        StudioDomainEvent::RegisterSampleCasAsset {
            logical_path,
            sha256_hex,
            byte_data,
        } => {
            let final_hash = if let Some(ref bytes) = byte_data {
                let cas_dir = state.storage_dir.join("assets").join("cas");
                if let Err(err) = std::fs::create_dir_all(&cas_dir) {
                    let message = format!(
                        "Failed to create CAS directory '{}': {err}",
                        cas_dir.display()
                    );
                    state.last_save_error = Some(message.clone());
                    return Some(StudioBridgeResponse::Error { message });
                }
                let computed = crate::workspace::compute_sha256_bytes_hex(bytes);
                let blob_path = cas_dir.join(&computed);
                if let Err(err) = std::fs::write(&blob_path, bytes) {
                    let message =
                        format!("Failed to write CAS asset '{}': {err}", blob_path.display());
                    state.last_save_error = Some(message.clone());
                    return Some(StudioBridgeResponse::Error { message });
                }
                computed
            } else {
                sha256_hex
            };
            state
                .metadata
                .sample_cas_refs
                .insert(logical_path.clone(), final_hash);
            record_mutation_and_persist(
                state,
                &format!("Register CAS asset {logical_path}"),
                HybridSyncChannelKind::JjTreeAndCasKeyframe,
            );
            Some(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::Redo => {
            if let Some((redo_source, redo_cid, redo_chg)) = state.redo_stack.pop() {
                state.jj_repo.wc_commit_id = redo_cid;
                state.jj_repo.wc_change_id = redo_chg;
                state.source = redo_source;
                return Some(crate::ffi_studio_events::commit_jj_mutation_response(state));
            }
            if state.jj_repo.op_log.len() >= 2
                && state
                    .jj_repo
                    .op_log
                    .last()
                    .is_some_and(|op| op.description.starts_with("restore operation"))
                && state.jj_repo.undo_operation()
            {
                return Some(crate::ffi_studio_events::commit_jj_mutation_response(state));
            }
            Some(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::SetBpm { bpm } => {
            let clamped = bpm.clamp(20.0, 300.0);
            let updated = rewrite_song_bpm_setting(&state.source, &state.lens, clamped);
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Set BPM {clamped:.1}"),
            ))
        }
        StudioDomainEvent::SetTrackColor {
            track_id,
            color_hex,
        } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let strip = crate::ffi_studio_events::ensure_track_mix_strip_mut(
                &mut state.metadata,
                &track_id,
            );
            strip.color_hex.clone_from(&color_hex);
            let mutation = TrackMixMutation::color(color_hex);
            match materialize_and_update_mix(&state.source, &ident, &mutation, &state.lens) {
                Ok(mutated) => Some(apply_ui_intent_source_and_persist(
                    state,
                    mutated,
                    true,
                    &format!("Set track color on {track_id}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackVolume {
            track_id,
            volume_db,
        } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let clamped = volume_db.clamp(-60.0, 6.0);
            let strip = crate::ffi_studio_events::ensure_track_mix_strip_mut(
                &mut state.metadata,
                &track_id,
            );
            strip.volume_db = clamped;
            let mutation = TrackMixMutation::volume(clamped);
            match materialize_and_update_mix(&state.source, &ident, &mutation, &state.lens) {
                Ok(mutated) => Some(apply_ui_intent_source_and_persist(
                    state,
                    mutated,
                    true,
                    &format!("Set track volume on {track_id}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackPan { track_id, pan } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let clamped = pan.clamp(-1.0, 1.0);
            let strip = crate::ffi_studio_events::ensure_track_mix_strip_mut(
                &mut state.metadata,
                &track_id,
            );
            strip.pan = clamped;
            let mutation = TrackMixMutation::pan(clamped);
            match materialize_and_update_mix(&state.source, &ident, &mutation, &state.lens) {
                Ok(mutated) => Some(apply_ui_intent_source_and_persist(
                    state,
                    mutated,
                    true,
                    &format!("Set track pan on {track_id}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackSend {
            track_id,
            send_index,
            level_db,
            send_target,
        } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let strip = crate::ffi_studio_events::ensure_track_mix_strip_mut(
                &mut state.metadata,
                &track_id,
            );
            if send_index == 0 {
                strip.send_reverb = ((level_db + 60.0) / 60.0).clamp(0.0, 1.0);
            } else {
                strip.send_delay = ((level_db + 60.0) / 60.0).clamp(0.0, 1.0);
            }
            let bus = send_target
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("send_{}", send_index + 1));
            let mutation = TrackMixMutation::send(bus, level_db);
            match materialize_and_update_mix(&state.source, &ident, &mutation, &state.lens) {
                Ok(mutated) => Some(apply_ui_intent_source_and_persist(
                    state,
                    mutated,
                    true,
                    &format!("Set track send on {track_id}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackOutputBus {
            track_id,
            output_bus,
        } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let strip = crate::ffi_studio_events::ensure_track_mix_strip_mut(
                &mut state.metadata,
                &track_id,
            );
            strip.output_bus.clone_from(&output_bus);
            let mutation = TrackMixMutation::volume(strip.volume_db);
            match materialize_and_update_mix(&state.source, &ident, &mutation, &state.lens) {
                Ok(mutated) => {
                    return Some(apply_ui_intent_source_and_persist(
                        state,
                        mutated,
                        true,
                        &format!("Set output bus on {track_id} to {output_bus}"),
                    ));
                }
                Err(err) => {
                    tracing::debug!(track_id = %track_id, error = %err, "Skipped mix materialization for SetTrackOutputBus");
                }
            }
            record_mutation_and_persist(
                state,
                &format!("Set output bus on {track_id} to {output_bus}"),
                HybridSyncChannelKind::LiveWebSocketEphemeral,
            );
            Some(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::SetMasterVolume { volume_db } => {
            let clamped = volume_db.clamp(-60.0, 6.0);
            let mutation = TrackMixMutation::volume(clamped);
            match materialize_and_update_mix(&state.source, "master", &mutation, &state.lens) {
                Ok(mutated) => Some(apply_ui_intent_source_and_persist(
                    state,
                    mutated,
                    true,
                    &format!("Set master volume {clamped:.1} dB"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetQuantizedLaunch {
            quantization,
            quantize_beats,
            enabled: _,
        } => {
            let mut prefs = parse_studio_preferences(&state.metadata.preferences_json);
            let raw_q = quantization
                .filter(|s| !s.trim().is_empty())
                .or_else(|| quantize_beats.map(|b| format!("{b}beats")));
            if let Some(ref q) = raw_q {
                prefs.project.default_quantize_grid.clone_from(q);
            }
            save_studio_preferences(&mut state.metadata, &prefs);
            if let Some(ref q) = raw_q {
                let updated = update_live_block_launch_in_source(&state.source, q);
                if updated != state.source {
                    return Some(apply_new_source_and_persist(
                        state,
                        updated,
                        true,
                        "Set quantized launch",
                    ));
                }
            }
            record_mutation_and_persist(
                state,
                "Set quantized launch",
                HybridSyncChannelKind::LiveWebSocketEphemeral,
            );
            Some(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::CommitAgentMutation {
            mutated_source,
            track_id,
            humanize_pct,
            harmonic_tension_pct,
            strum_ms,
            euclidean_density,
            syncopation_pct,
        } => {
            if let Some(src) = mutated_source.filter(|s| !s.trim().is_empty()) {
                Some(apply_new_source_and_persist(
                    state,
                    src,
                    true,
                    "Commit agent mutation",
                ))
            } else {
                Some(crate::ffi_extended_commands::handle_mutate_track_style(
                    state,
                    track_id,
                    humanize_pct.unwrap_or(15.0),
                    harmonic_tension_pct.unwrap_or(30.0),
                    strum_ms.unwrap_or(10.0),
                    euclidean_density.unwrap_or(5),
                    syncopation_pct.unwrap_or(25.0),
                ))
            }
        }
        StudioDomainEvent::CopySelection { .. } | StudioDomainEvent::SelectAll { .. } => {
            record_mutation_and_persist(
                state,
                "Update arrangement selection",
                HybridSyncChannelKind::LiveWebSocketEphemeral,
            );
            Some(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::CutSelection {
            track_id,
            clip_id,
            clip_ids,
            items,
        }
        | StudioDomainEvent::DeleteSelection {
            track_id,
            clip_id,
            clip_ids,
            items,
        } => Some(selection_and_sections::handle_delete_or_cut_selection(
            state, track_id, clip_id, clip_ids, items,
        )),
        StudioDomainEvent::BatchClipMutations { mutations } => Some(
            selection_and_sections::handle_batch_clip_mutations(state, mutations),
        ),
        StudioDomainEvent::PasteSelection {
            track_id,
            clip_id,
            clip_ids,
            target_beat,
            items,
        } => Some(selection_and_sections::handle_paste_selection(
            state,
            track_id,
            clip_id,
            clip_ids,
            target_beat,
            items,
        )),
        StudioDomainEvent::ConsolidateSelection {
            track_id,
            clip_id,
            mut clip_ids,
            start_beat,
            duration_beats,
        } => {
            if let Some(c) = clip_id.filter(|s| !s.trim().is_empty())
                && !clip_ids.contains(&c)
            {
                clip_ids.insert(0, c);
            }
            Some(handle_consolidate_clips(
                state,
                track_id,
                clip_ids,
                start_beat,
                duration_beats,
            ))
        }
        StudioDomainEvent::ToggleMetronome { enabled } => {
            let mut prefs = parse_studio_preferences(&state.metadata.preferences_json);
            let is_on = enabled.unwrap_or_else(|| !state.runtime.is_metronome_enabled());
            state.runtime.set_metronome_enabled(is_on);
            prefs.device.master_monitor_trim_db = if is_on { 0.0 } else { -0.1 };
            save_studio_preferences(&mut state.metadata, &prefs);
            record_mutation_and_persist(
                state,
                &format!("Toggle metronome enabled={is_on}"),
                HybridSyncChannelKind::LiveWebSocketEphemeral,
            );
            Some(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::SetTimeSignature {
            numerator,
            denominator,
        } => {
            let updated = crate::lens::workspace::update_time_signature_in_source(
                &state.source,
                numerator,
                denominator,
            );
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Set time signature {numerator}/{denominator}"),
            ))
        }
        other => selection_and_sections::try_handle_section_domain_event(state, &other)
            .or_else(|| handlers::handle_track_and_clip_extended_event(state, other)),
    }
}

fn parse_studio_preferences(raw_json: &str) -> StudioPreferences {
    match serde_json::from_str::<StudioPreferences>(raw_json) {
        Ok(prefs) => prefs,
        Err(err) => {
            if !raw_json.trim().is_empty() {
                tracing::warn!(
                    error = %err,
                    "Failed to parse preferences_json; using StudioPreferences::default()"
                );
            }
            StudioPreferences::default()
        }
    }
}

fn save_studio_preferences(
    metadata: &mut crate::ffi_studio_state::StudioProjectMetadata,
    prefs: &StudioPreferences,
) {
    match serde_json::to_string(prefs) {
        Ok(json) => metadata.preferences_json = json,
        Err(err) => tracing::warn!(error = %err, "Failed to serialize StudioPreferences"),
    }
}

pub fn resolve_numeric_or_named_track(
    track_id: &str,
    lens: &crate::lens::TonaDocumentLens,
) -> String {
    let trimmed = track_id.trim();
    if !trimmed.is_empty()
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && let Some(idx1) = match trimmed.parse::<usize>() {
            Ok(n) if n >= 1 => Some(n),
            Ok(_) => None,
            Err(err) => {
                tracing::trace!(track_id = %trimmed, error = %err, "Numeric track index overflow");
                None
            }
        }
        && let Some(inst) = lens.instruments.get(idx1 - 1)
    {
        return inst.instrument_id.clone();
    }
    resolve_script_track_ident(trimmed, lens)
}

pub fn resolve_modulator_target(
    track_id: &str,
    target_param_id: u32,
    explicit_param: Option<&str>,
    lens: &crate::lens::TonaDocumentLens,
) -> (String, String) {
    let ident = resolve_numeric_or_named_track(track_id, lens);
    if let Some(p) = explicit_param.map(str::trim).filter(|s| !s.is_empty()) {
        return (ident, String::from(p));
    }
    let track_params: Vec<&str> = lens
        .in_code_values
        .iter()
        .filter(|v| v.owner_id == ident && v.numeric_value.is_some())
        .map(|v| v.param_name.as_str())
        .collect();
    let idx = (target_param_id.saturating_sub(1)) as usize;
    let param = track_params
        .get(idx)
        .copied()
        .unwrap_or(match target_param_id {
            2 => "resonance",
            3 => "detune",
            4 => "drive",
            _ => "cutoff",
        });
    (ident, String::from(param))
}
