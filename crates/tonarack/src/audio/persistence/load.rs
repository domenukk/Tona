#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;

use bevy::prelude::*;

use super::events::{ClearGraphEvent, LoadGraphEvent};
use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{editor::GraphEditorWorld, widgets::cables_3d::Cable3d},
};

/// Upper bound on patch JSON file size accepted by [`load_state_system`] (`32 MiB`).
pub const MAX_PATCH_JSON_BYTES: usize = 32 * 1024 * 1024;
const BYTES_PER_MIB: usize = 1024 * 1024;
const UTF8_BOM: char = '\u{feff}';

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct LoadStateQueries<'w, 's> {
    pub node_query: Query<
        'w,
        's,
        Entity,
        (
            With<crate::audio::graph::AudioNode>,
            Without<crate::ui::file_browser::PreviewAudioNode>,
        ),
    >,
    pub wire_query: Query<'w, 's, Entity, With<Cable3d>>,
    pub world_query: Query<'w, 's, (Entity, Option<&'static Children>), With<GraphEditorWorld>>,
    pub children_query: Query<'w, 's, &'static Children>,
}

const MIN_VIEW_SCALE: f32 = 0.05;
const MAX_VIEW_SCALE: f32 = 10.0;
const CMD_DESPAWN_NODE: &str = "DespawnNode";
const CMD_SET_MASTER_OUTPUT: &str = "SetMasterOutput";
#[cfg(target_arch = "wasm32")]
const UPLOAD_REQUEST_MARKER: &str = "upload";
#[cfg(target_arch = "wasm32")]
const JSON_FILE_ACCEPT_FILTER: &str = ".json,.zip,application/json,application/zip";
#[cfg(target_arch = "wasm32")]
const MEM_URI_PREFIX: &str = "mem://";

#[must_use]
const fn sanitize_scale_axis(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v.clamp(MIN_VIEW_SCALE, MAX_VIEW_SCALE)
    } else {
        1.0
    }
}

#[must_use]
const fn sanitize_view_scale(scale: Vec3) -> Vec3 {
    Vec3::new(
        sanitize_scale_axis(scale.x),
        sanitize_scale_axis(scale.y),
        sanitize_scale_axis(scale.z),
    )
}

#[must_use]
const fn sanitize_translation_axis(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[must_use]
const fn sanitize_view_translation(translation: Vec3) -> Vec3 {
    Vec3::new(
        sanitize_translation_axis(translation.x),
        sanitize_translation_axis(translation.y),
        sanitize_translation_axis(translation.z),
    )
}

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct LoadSystemResources<'w, 's> {
    pub asset_server: Res<'w, AssetServer>,
    pub registry: Res<'w, crate::core::module::ModuleRegistry>,
    pub audio_graph: ResMut<'w, crate::audio::graph::AudioGraph>,
    pub sync_state: Option<ResMut<'w, crate::audio::backend::SyncState>>,
    pub backend: Option<Res<'w, crate::audio::backend::AudioBackend>>,
    pub world_transform_query: Query<'w, 's, &'static mut Transform, With<GraphEditorWorld>>,
    pub world_style_query: Query<'w, 's, &'static mut Node, With<GraphEditorWorld>>,
    pub window_query: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    pub interaction_state: Option<ResMut<'w, crate::ui::interaction::InteractionState>>,
    pub undo_stack: Option<ResMut<'w, crate::ui::undo::UndoStack>>,
    pub transport: Option<ResMut<'w, crate::audio::music::Transport>>,
    pub overlay_cam_query: Query<'w, 's, Entity, With<crate::ui::editor::OverlayCamera>>,
    pub toast_and_time: (
        Option<ResMut<'w, super::user_library::PersistenceStatusToast>>,
        Option<Res<'w, Time>>,
    ),
    #[cfg(target_arch = "wasm32")]
    pub web_file_sender: Option<Res<'w, crate::ui::file_dialog_web::WebFileSender>>,
    #[cfg(target_arch = "wasm32")]
    pub web_file_store: Option<ResMut<'w, crate::ui::file_dialog_web::WebFileStore>>,
}

/// Validates patch payload bytes against `max_bytes` BEFORE decoding UTF-8.
///
/// # Errors
/// Returns a concise user-facing error if `data` exceeds `max_bytes` or is not valid UTF-8.
pub(crate) fn decode_bounded_patch_utf8(
    label: &str,
    data: Vec<u8>,
    max_bytes: usize,
) -> Result<String, String> {
    if data.len() > max_bytes {
        let max_mib = max_bytes / BYTES_PER_MIB;
        return Err(if max_mib > 0 {
            format!("Patch '{label}' too large (max {max_mib} MiB)")
        } else {
            format!("Patch '{label}' too large (max {max_bytes} bytes)")
        });
    }
    String::from_utf8(data).map_err(|err| format!("Patch '{label}' is not valid UTF-8: {err}"))
}

/// Opens the browser `.json` patch file picker for [`poll_web_patch_upload_system`].
#[cfg(target_arch = "wasm32")]
pub fn spawn_web_patch_upload_dialog(
    commands: &mut Commands,
    web_file_sender: Option<&crate::ui::file_dialog_web::WebFileSender>,
) {
    let Some(sender) = web_file_sender else {
        warn!("WebFileSender unavailable; cannot open patch upload dialog");
        return;
    };
    commands.insert_resource(crate::ui::file_dialog_web::PendingFileRequest {
        requester: Entity::PLACEHOLDER,
        param_name: None,
    });
    crate::ui::file_dialog_web::spawn_file_dialog(JSON_FILE_ACCEPT_FILTER, sender.0.clone());
}

/// Polls uploaded patch JSON bytes from the browser file dialog when `PendingFileRequest`
/// targets `Entity::PLACEHOLDER`, storing them in [`crate::ui::file_dialog_web::WebFileStore`]
/// and dispatching `LoadGraphEvent(Some("mem://..."))`.
#[cfg(target_arch = "wasm32")]
pub fn poll_web_patch_upload_system(
    receiver: Option<Res<crate::ui::file_dialog_web::WebFileReceiver>>,
    pending_req: Option<Res<crate::ui::file_dialog_web::PendingFileRequest>>,
    mut file_store: Option<ResMut<crate::ui::file_dialog_web::WebFileStore>>,
    registry: Option<Res<crate::core::module::ModuleRegistry>>,
    mut load_events: MessageWriter<LoadGraphEvent>,
    mut toast: Option<ResMut<super::user_library::PersistenceStatusToast>>,
    time: Option<Res<Time>>,
    mut commands: Commands,
) {
    let is_patch_upload = pending_req
        .as_ref()
        .is_some_and(|req| req.requester == Entity::PLACEHOLDER && req.param_name.is_none());
    if !is_patch_upload {
        return;
    }
    let Some(receiver) = receiver else {
        return;
    };
    while let Ok(outcome) = receiver.0.try_recv() {
        match outcome {
            crate::ui::file_dialog_web::WebFileDialogOutcome::Cancelled => {
                commands.remove_resource::<crate::ui::file_dialog_web::PendingFileRequest>();
            }
            crate::ui::file_dialog_web::WebFileDialogOutcome::Selected { name, data } => {
                let prepared: Result<(Vec<u8>, Vec<super::patch_bundle::RestoredMemFile>), String> =
                    if super::patch_bundle::is_patch_bundle_zip(&data) {
                        match registry.as_deref() {
                            Some(reg) => super::patch_bundle::unpack_patch_bundle_zip(&data, reg)
                                .map(|unpacked| {
                                    (unpacked.patch_json.into_bytes(), unpacked.restored_files)
                                }),
                            None => {
                                Err(String::from("Module registry unavailable for .zip import"))
                            }
                        }
                    } else {
                        decode_bounded_patch_utf8(&name, data, MAX_PATCH_JSON_BYTES)
                            .map(|valid_utf8| (valid_utf8.into_bytes(), Vec::new()))
                    };
                match prepared {
                    Ok((raw_bytes, restored_files)) => {
                        let restored_count = restored_files.len();
                        let uuid = uuid::Uuid::new_v4().to_string();
                        let mem_uri = format!("{MEM_URI_PREFIX}{uuid}");
                        let insert_all = |store: &mut crate::ui::file_dialog_web::WebFileStore| {
                            for asset in restored_files {
                                store.names.insert(asset.uuid.clone(), asset.display_name);
                                store.files.insert(asset.uuid, asset.bytes);
                            }
                            store.files.insert(uuid, raw_bytes);
                        };
                        if let Some(ref mut store) = file_store {
                            insert_all(store);
                        } else {
                            let mut new_store = crate::ui::file_dialog_web::WebFileStore::default();
                            insert_all(&mut new_store);
                            commands.insert_resource(new_store);
                        }
                        if restored_count > 0 {
                            let noun = if restored_count == 1 {
                                "audio file"
                            } else {
                                "audio files"
                            };
                            super::user_library::set_status_toast(
                                toast.as_deref_mut(),
                                time.as_deref(),
                                format!("Loaded bundle '{name}' ({restored_count} {noun})"),
                            );
                        }
                        info!("Uploaded web patch '{name}' stored at {mem_uri}");
                        load_events.write(LoadGraphEvent(Some(mem_uri)));
                    }
                    Err(err) => {
                        error!("{err}");
                        super::user_library::set_status_toast(
                            toast.as_deref_mut(),
                            time.as_deref(),
                            err,
                        );
                    }
                }
                commands.remove_resource::<crate::ui::file_dialog_web::PendingFileRequest>();
            }
        }
    }
}

pub fn load_state_system(
    mut events: MessageReader<LoadGraphEvent>,
    mut commands: Commands,
    cleanup_queries: LoadStateQueries,
    mut resources: LoadSystemResources,
) {
    for event in events.read() {
        #[cfg(target_arch = "wasm32")]
        if event.0.as_deref() == Some(UPLOAD_REQUEST_MARKER) {
            spawn_web_patch_upload_dialog(&mut commands, resources.web_file_sender.as_deref());
            continue;
        }

        let json_result = read_patch_json(event, &mut resources);

        match json_result {
            Ok(json) => match parse_state_json_with_title(&json, &resources.registry) {
                Ok((loaded_state, title_opt)) => {
                    cleanup_existing_graph(
                        &mut commands,
                        &cleanup_queries,
                        &mut resources.audio_graph,
                        resources.sync_state.as_deref_mut(),
                        resources.backend.as_deref(),
                    );
                    if let Some(ref mut stack) = resources.undo_stack {
                        stack.clear();
                    }
                    let bounds = crate::ui::library::calculate_graph_bounds(&loaded_state);
                    let voice_ids = crate::ui::library::scan_default_voice_ids(&loaded_state);
                    let loaded_bpm = loaded_state
                        .get_global::<crate::core::data_model::GlobalSettings>()
                        .map(|g| g.bpm)
                        .filter(|b| b.is_finite() && *b > 0.0);
                    rehydrate_state(
                        &mut commands,
                        &resources.asset_server,
                        &resources.registry,
                        &mut resources.audio_graph,
                        &cleanup_queries,
                        &mut resources.world_transform_query,
                        loaded_state,
                    );
                    commands.insert_resource(voice_ids);
                    if let Some(title) = title_opt {
                        commands.insert_resource(super::user_library::ActivePatchTitle(title));
                    }
                    if let (Some(bpm), Some(tp)) = (loaded_bpm, resources.transport.as_deref_mut())
                    {
                        tp.bpm = bpm;
                    }
                    if let (Some(b), Some(window)) = (bounds, resources.window_query.iter().next())
                    {
                        crate::ui::library::frame_graph_to_viewport(
                            b,
                            window,
                            &mut resources.interaction_state,
                            &mut resources.world_style_query,
                        );
                    }
                }
                Err(e) => {
                    error!("Failed to deserialize: {}", e);
                    super::user_library::set_status_toast(
                        resources.toast_and_time.0.as_deref_mut(),
                        resources.toast_and_time.1.as_deref(),
                        "Failed to load patch: invalid JSON".to_string(),
                    );
                }
            },
            Err(e) => {
                #[cfg(target_arch = "wasm32")]
                if event.0.is_none() {
                    info!(
                        "No saved patch in localStorage ({}); opening patch upload dialog",
                        e
                    );
                    spawn_web_patch_upload_dialog(
                        &mut commands,
                        resources.web_file_sender.as_deref(),
                    );
                } else {
                    error!("{}", e);
                    super::user_library::set_status_toast(
                        resources.toast_and_time.0.as_deref_mut(),
                        resources.toast_and_time.1.as_deref(),
                        format!("Load failed: {e}"),
                    );
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    error!("{}", e);
                    super::user_library::set_status_toast(
                        resources.toast_and_time.0.as_deref_mut(),
                        resources.toast_and_time.1.as_deref(),
                        format!("Load failed: {e}"),
                    );
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_bounded_patch_reader<R: Read>(
    reader: R,
    label: &str,
    max_bytes: usize,
) -> Result<String, String> {
    let limit = (max_bytes as u64).saturating_add(1);
    let mut raw = Vec::new();
    reader
        .take(limit)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Failed to read {label}: {e}"))?;
    decode_bounded_patch_utf8(label, raw, max_bytes)
}

#[cfg(not(target_arch = "wasm32"))]
fn read_patch_json(event: &LoadGraphEvent, _: &mut LoadSystemResources) -> Result<String, String> {
    if let Some(id) = event
        .0
        .as_deref()
        .and_then(|p| p.strip_prefix(super::user_library::USER_PRESET_URI_PREFIX))
    {
        return super::user_library::read_user_preset_json(id);
    }
    let Some(filename) = event.0.as_deref() else {
        let index = super::user_library::load_user_preset_index();
        if let Some(latest) = index.entries.first() {
            return super::user_library::read_user_preset_json(&latest.id);
        }
        return Err("No saved presets found in user preset library".to_string());
    };
    let file =
        File::open(filename).map_err(|e| format!("Failed to open or read {filename}: {e}"))?;
    read_bounded_patch_reader(file, filename, MAX_PATCH_JSON_BYTES)
}

#[cfg(target_arch = "wasm32")]
fn read_patch_json(
    event: &LoadGraphEvent,
    resources: &mut LoadSystemResources,
) -> Result<String, String> {
    if let Some(id) = event
        .0
        .as_deref()
        .and_then(|p| p.strip_prefix(super::user_library::USER_PRESET_URI_PREFIX))
    {
        return super::user_library::read_user_preset_json(id);
    }
    if let Some(path) = &event.0
        && let Some(uuid) = path.strip_prefix(MEM_URI_PREFIX)
    {
        let store = resources
            .web_file_store
            .as_deref_mut()
            .ok_or_else(|| "WebFileStore unavailable".to_string())?;
        let bytes = store
            .files
            .remove(uuid)
            .ok_or_else(|| format!("In-memory file {MEM_URI_PREFIX}{uuid} not found"))?;
        store.names.remove(uuid);
        if bytes.len() > MAX_PATCH_JSON_BYTES {
            return Err(format!(
                "Selected patch exceeds maximum allowed size of {MAX_PATCH_JSON_BYTES} bytes"
            ));
        }
        return String::from_utf8(bytes)
            .map_err(|e| format!("Selected file is not valid UTF-8 JSON: {e}"));
    }

    let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_string())?;
    let storage = match window.local_storage() {
        Ok(Some(s)) => s,
        Ok(None) => return Err("localStorage unavailable".to_string()),
        Err(err) => {
            warn!("Failed to access localStorage: {err:?}");
            return Err("Failed to access localStorage".to_string());
        }
    };
    let read_key = |key: &str| -> Option<String> {
        match storage.get_item(key) {
            Ok(val) => val.filter(|s| !s.trim().is_empty()),
            Err(err) => {
                warn!("Failed to read localStorage key '{key}': {err:?}");
                None
            }
        }
    };
    let raw = read_key(super::save::WEB_PATCH_STORAGE_KEY)
        .or_else(|| read_key(super::save::WEB_AUTOSAVE_STORAGE_KEY))
        .ok_or_else(|| "No patch found in localStorage".to_string())?;
    if raw.len() > MAX_PATCH_JSON_BYTES {
        return Err(format!(
            "Saved localStorage patch exceeds maximum allowed size of {MAX_PATCH_JSON_BYTES} bytes"
        ));
    }
    Ok(raw)
}

#[cfg(test)]
pub(crate) fn parse_state_json(
    json: &str,
    registry: &crate::core::module::ModuleRegistry,
) -> Result<TonaRackState, String> {
    parse_state_json_with_title(json, registry).map(|(state, _)| state)
}

pub(crate) fn parse_state_json_with_title(
    json: &str,
    registry: &crate::core::module::ModuleRegistry,
) -> Result<(TonaRackState, Option<String>), String> {
    let clean_json = json.strip_prefix(UTF8_BOM).unwrap_or(json);
    let (mut loaded_state, title_opt) =
        match crate::core::state::ProjectState::from_json_with_registry(clean_json, registry) {
            Ok(project) => {
                info!(
                    "Project loaded: {} (v{}). Nodes: {}, Wires: {}",
                    project.name,
                    project.version,
                    project.data.nodes.len(),
                    project.data.wires.len()
                );
                let title = super::user_library::sanitize_preset_name(&project.name);
                (project.data, title)
            }
            Err(primary_err) => {
                match TonaRackState::from_json_with_registry(clean_json, registry) {
                    Ok(legacy_state) => {
                        info!(
                            "Legacy state loaded. Nodes: {}, Wires: {}",
                            legacy_state.nodes.len(),
                            legacy_state.wires.len()
                        );
                        (legacy_state, None)
                    }
                    // Neither the current `ProjectState` nor the legacy `TonaRackState`
                    // format parsed; surface both errors to aid debugging.
                    Err(e) => {
                        return Err(format!(
                            "failed to parse project (current format: {primary_err}); \
                         legacy format: {e}"
                        ));
                    }
                }
            }
        };
    crate::ui::library::sanitize_connections(&mut loaded_state);
    crate::core::state_serde::validate_patch_graph_integrity(&loaded_state, registry)?;
    Ok((loaded_state, title_opt))
}

pub(crate) fn cleanup_existing_graph(
    commands: &mut Commands,
    queries: &LoadStateQueries,
    audio_graph: &mut crate::audio::graph::AudioGraph,
    sync_state: Option<&mut crate::audio::backend::SyncState>,
    backend: Option<&crate::audio::backend::AudioBackend>,
) {
    audio_graph.wires.clear();

    for entity in &queries.wire_query {
        crate::ui::despawn_with_children(commands, entity, &queries.children_query);
    }

    for entity in &queries.node_query {
        crate::ui::despawn_with_children(commands, entity, &queries.children_query);
    }

    for (_, children) in &queries.world_query {
        if let Some(children) = children {
            for child in children {
                commands.entity(*child).try_despawn();
            }
        }
    }

    // Despawn previously spawned audio-engine nodes BEFORE resetting SyncState
    // so old DSP nodes never leak inside the audio thread.
    if let Some(sync_state) = sync_state {
        if let Some(backend) = backend {
            let mut spawned_ids: Vec<NodeId> = sync_state.spawned_nodes.iter().copied().collect();
            spawned_ids.sort_unstable();
            for id in spawned_ids {
                backend.send_cmd_with_ack(
                    crate::audio::backend::AudioCommand::DespawnNode(id.into()),
                    CMD_DESPAWN_NODE,
                    Some(id),
                );
            }
            if sync_state.last_master_node.is_some() {
                backend.send_cmd_with_ack(
                    crate::audio::backend::AudioCommand::SetMasterOutput(None),
                    CMD_SET_MASTER_OUTPUT,
                    None,
                );
            }
        }
        *sync_state = crate::audio::backend::SyncState::default();
        info!("SyncState reset after graph cleanup");
    }
}

pub(crate) fn rehydrate_state(
    commands: &mut Commands,
    asset_server: &AssetServer,
    registry: &crate::core::module::ModuleRegistry,
    audio_graph: &mut crate::audio::graph::AudioGraph,
    queries: &LoadStateQueries,
    world_transform_query: &mut Query<&mut Transform, With<GraphEditorWorld>>,
    mut loaded_state: TonaRackState,
) {
    loaded_state.view.scale = sanitize_view_scale(loaded_state.view.scale);
    loaded_state.view.translation = sanitize_view_translation(loaded_state.view.translation);

    if let Some(mut tf) = world_transform_query.iter_mut().next() {
        tf.translation = loaded_state.view.translation;
        tf.scale = loaded_state.view.scale;
    }

    let parent_entity = queries.world_query.iter().next().map(|(e, _)| e);

    let mut sorted_nodes: Vec<(&uuid::Uuid, &crate::core::state::NodeData)> =
        loaded_state.nodes.iter().collect();
    sorted_nodes.sort_by_key(|(uuid, _)| *uuid);

    for (uuid, node_data) in sorted_nodes {
        let module_name = node_data.state.module_name();
        crate::ui::ui_actions::spawn_node_core(
            commands,
            asset_server,
            crate::ui::ui_actions::SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry,
                name: module_name,
                display_name: None,
                pos: node_data.position,
                node_id: NodeId(*uuid),
                parent: parent_entity,
                initial_settings: None,
                node_data: Some(node_data),
            },
        );
    }

    for wire in &loaded_state.wires {
        crate::ui::ui_actions::spawn_connection_core(
            audio_graph,
            NodeId(wire.source_node),
            wire.source_port.clone(),
            NodeId(wire.dest_node),
            wire.dest_port.clone(),
        );
    }

    commands.insert_resource(loaded_state);
    info!("Rehydration complete.");
}

/// Default canvas position for the pre-placed `Output` node in a fresh rack (`File -> Clear / New`).
const NEW_RACK_OUTPUT_POS: Vec2 = Vec2::new(640.0, 200.0);

/// Grouped optional spawn resources so `clear_graph_system` provisions a default `Output` node
/// on a fresh rack without breaking headless graph-clearing unit tests.
#[derive(bevy::ecs::system::SystemParam)]
pub struct ClearGraphSpawnParams<'w, 's> {
    registry: Option<Res<'w, crate::core::module::ModuleRegistry>>,
    asset_server: Option<Res<'w, AssetServer>>,
    voice_ids: Option<ResMut<'w, audio_engine::data_model::DefaultVoiceNodeIds>>,
    backend: Option<Res<'w, crate::audio::backend::AudioBackend>>,
    world_q: Query<'w, 's, Entity, With<crate::ui::editor::GraphEditorWorld>>,
}

impl std::fmt::Debug for ClearGraphSpawnParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClearGraphSpawnParams")
            .finish_non_exhaustive()
    }
}

pub fn clear_graph_system(
    mut events: MessageReader<ClearGraphEvent>,
    mut commands: Commands,
    mut audio_graph: ResMut<crate::audio::graph::AudioGraph>,
    mut state: Option<ResMut<TonaRackState>>,
    mut sync_state: Option<ResMut<crate::audio::backend::SyncState>>,
    cleanup_queries: LoadStateQueries,
    mut spawn_params: ClearGraphSpawnParams,
) {
    for _ in events.read() {
        info!("Clearing Audio Graph...");
        cleanup_existing_graph(
            &mut commands,
            &cleanup_queries,
            &mut audio_graph,
            sync_state.as_deref_mut(),
            spawn_params.backend.as_deref(),
        );
        if let Some(tonarack_state) = state.as_deref_mut() {
            tonarack_state.nodes.clear();
            tonarack_state.wires.clear();
            tonarack_state.groups.clear();

            if let (Some(registry), Some(asset_server)) = (
                spawn_params.registry.as_deref(),
                spawn_params.asset_server.as_deref(),
            ) && registry.get("Output").is_some()
            {
                let out_id = NodeId::new();
                let parent = spawn_params.world_q.iter().next();
                crate::ui::ui_actions::spawn_node_dynamic(
                    &mut commands,
                    asset_server,
                    registry,
                    tonarack_state,
                    crate::ui::ui_actions::DynamicNodeParams {
                        name: "Output",
                        pos: NEW_RACK_OUTPUT_POS,
                        options: crate::ui::ui_actions::SpawnNodeOptions {
                            parent,
                            id_override: Some(out_id),
                            ..default()
                        },
                    },
                );
                if let Some(ref mut ids) = spawn_params.voice_ids {
                    ids.output = out_id.into();
                }
            }
        }
        commands.insert_resource(super::user_library::ActivePatchTitle::default());
        commands.queue(|world: &mut World| {
            if let Some(mut stack) = world.get_resource_mut::<crate::ui::undo::UndoStack>() {
                stack.clear();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::engine::CommandReceiver;

    use super::*;

    #[test]
    fn sanitize_view_scale_clamps_and_replaces_degenerate_values() {
        assert_eq!(sanitize_view_scale(Vec3::ZERO), Vec3::ONE);
        assert_eq!(
            sanitize_view_scale(Vec3::new(-2.0, f32::NAN, f32::INFINITY)),
            Vec3::ONE
        );
        assert_eq!(sanitize_view_scale(Vec3::splat(2.0)), Vec3::splat(2.0));
        assert_eq!(
            sanitize_view_scale(Vec3::splat(100.0)),
            Vec3::splat(MAX_VIEW_SCALE)
        );
    }

    #[test]
    fn clear_graph_despawns_engine_nodes_clears_master_and_empties_tonarack_state() {
        let mut app = App::new();
        app.add_message::<ClearGraphEvent>()
            .init_resource::<crate::audio::graph::AudioGraph>()
            .init_resource::<TonaRackState>()
            .init_resource::<crate::audio::backend::SyncState>()
            .add_systems(Update, clear_graph_system);

        let tx = audio_engine::queues::CommandQueue::new();
        let rx = tx.clone();
        app.insert_resource(crate::audio::backend::AudioBackend {
            command_sender: tx,
            ..Default::default()
        });

        let n1 = NodeId::new();
        let n2 = NodeId::new();
        let audio_entity = app
            .world_mut()
            .spawn((crate::audio::graph::AudioNode, n1))
            .id();
        {
            let mut sync = app
                .world_mut()
                .resource_mut::<crate::audio::backend::SyncState>();
            sync.spawned_nodes.insert(n1);
            sync.spawned_nodes.insert(n2);
            sync.last_master_node = Some(n2);
        }
        {
            let mut st = app.world_mut().resource_mut::<TonaRackState>();
            st.nodes.insert(
                n1.0,
                crate::core::state::NodeData {
                    name: None,
                    group_id: None,
                    position: Vec2::ZERO,
                    state: Box::new(crate::core::empty_state::EmptyNodeState),
                    metadata: crate::core::state::NodeMetadata::default(),
                },
            );
            st.wires.push(crate::core::state::WireData {
                source_node: n1.0,
                source_port: "out".into(),
                dest_node: n2.0,
                dest_port: "in".into(),
                color: LinearRgba::WHITE,
            });
        }

        let msg_id = app.world_mut().write_message(ClearGraphEvent);
        assert!(msg_id.is_some());
        app.update();

        let mut despawned = Vec::new();
        let mut cleared_master = false;
        while let Some(cmd) = rx.try_receive() {
            match cmd {
                crate::audio::backend::AudioCommand::DespawnNode(id) => {
                    despawned.push(NodeId::from(id));
                }
                crate::audio::backend::AudioCommand::SetMasterOutput(None) => {
                    cleared_master = true;
                }
                _ => {}
            }
        }
        assert!(despawned.contains(&n1) && despawned.contains(&n2));
        assert!(cleared_master);
        assert!(app.world().get_entity(audio_entity).is_err());

        let sync = app.world().resource::<crate::audio::backend::SyncState>();
        assert!(sync.spawned_nodes.is_empty());
        assert_eq!(sync.last_master_node, None);

        let st = app.world().resource::<TonaRackState>();
        assert!(st.nodes.is_empty());
        assert_eq!(st.wires.len(), 0);
    }

    #[test]
    fn decode_bounded_patch_utf8_enforces_size_limit_before_utf8() {
        let oversized_invalid_utf8 = vec![0xFFu8; 32];
        let err = decode_bounded_patch_utf8("huge.json", oversized_invalid_utf8, 16)
            .expect_err("oversized payload must fail before UTF-8 validation");
        assert!(
            err.contains("too large"),
            "Expected size-cap error before UTF-8 check, got: {err}"
        );

        let small_invalid_utf8 = vec![0xFFu8, 0xFE];
        let utf8_err = decode_bounded_patch_utf8("bad.json", small_invalid_utf8, 16)
            .expect_err("invalid UTF-8 must fail");
        assert!(
            utf8_err.contains("UTF-8"),
            "Expected UTF-8 error, got: {utf8_err}"
        );

        let ok = decode_bounded_patch_utf8("ok.json", b"{}".to_vec(), 16)
            .expect("valid bounded UTF-8 must succeed");
        assert_eq!(ok, "{}");
    }

    #[test]
    fn parse_state_json_strips_leading_utf8_bom() {
        let mut registry = crate::core::module::ModuleRegistry::default();
        crate::register_default_modules(&mut registry);
        let state = crate::ui::library::Preset::BassFace.build_state(&registry);
        let expected_nodes = state.nodes.len();
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = super::super::user_library::save_user_preset_in_dir(
            dir.path(),
            "BOM Patch",
            &state,
            Some(124.0),
        )
        .expect("save preset");
        let raw = super::super::user_library::read_user_preset_json_from_dir(dir.path(), &meta.id)
            .expect("read preset");
        let bom_prefixed = format!("{UTF8_BOM}{raw}");
        let (parsed, title) =
            parse_state_json_with_title(&bom_prefixed, &registry).expect("BOM JSON must parse");
        assert_eq!(title.as_deref(), Some("BOM Patch"));
        assert_eq!(parsed.nodes.len(), expected_nodes);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn load_state_system_surfaces_deserialize_error_to_toast() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .add_message::<LoadGraphEvent>()
            .init_resource::<crate::core::module::ModuleRegistry>()
            .init_resource::<crate::audio::graph::AudioGraph>()
            .init_resource::<super::super::user_library::PersistenceStatusToast>()
            .add_systems(Update, load_state_system);

        let dir = tempfile::tempdir().expect("tempdir");
        let bad_file = dir.path().join("corrupt.json");
        std::fs::write(&bad_file, "{ not valid json").expect("write bad file");

        let msg_id = app.world_mut().write_message(LoadGraphEvent(Some(
            bad_file.to_string_lossy().into_owned(),
        )));
        assert!(msg_id.is_some());
        app.update();

        let toast = app
            .world()
            .resource::<super::super::user_library::PersistenceStatusToast>();
        let (msg, _) = toast
            .active
            .as_ref()
            .expect("Corrupt patch JSON must update PersistenceStatusToast");
        assert!(
            msg.contains("invalid JSON"),
            "Unexpected deserialize toast: {msg}"
        );
    }

    #[test]
    fn clear_graph_spawns_default_output_node_when_registry_present() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .add_message::<ClearGraphEvent>()
            .init_resource::<crate::audio::graph::AudioGraph>()
            .init_resource::<TonaRackState>()
            .init_resource::<crate::audio::backend::SyncState>()
            .init_resource::<audio_engine::data_model::DefaultVoiceNodeIds>()
            .add_systems(Update, clear_graph_system);

        let mut registry = crate::core::module::ModuleRegistry::default();
        registry.register::<crate::modules::output::OutputModule>();
        app.insert_resource(registry);
        app.world_mut().spawn(crate::ui::editor::GraphEditorWorld);

        app.world_mut().write_message(ClearGraphEvent);
        app.update();

        let st = app.world().resource::<TonaRackState>();
        assert_eq!(
            st.nodes.len(),
            1,
            "New rack must contain a single default Output node"
        );
        let (&out_uuid, node_data) = st.nodes.iter().next().expect("Output node present");
        assert_eq!(node_data.state.typetag_name(), "Output");
        let voice_ids = app
            .world()
            .resource::<audio_engine::data_model::DefaultVoiceNodeIds>();
        assert_eq!(voice_ids.output, audio_engine::graph::NodeId(out_uuid));

        // A second ClearGraphEvent and a subsequent LoadGraphEvent must never duplicate Output.
        app.world_mut().write_message(ClearGraphEvent);
        app.update();
        let st_after_second_clear = app.world().resource::<TonaRackState>();
        assert_eq!(
            st_after_second_clear.nodes.len(),
            1,
            "Repeated ClearGraphEvent must still leave strictly one Output node"
        );
        let (&second_uuid, second_node) = st_after_second_clear.nodes.iter().next().unwrap();
        assert_eq!(second_node.state.typetag_name(), "Output");
        assert_ne!(second_uuid, out_uuid);
    }
}
