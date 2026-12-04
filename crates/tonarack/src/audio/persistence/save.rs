#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;

use bevy::prelude::*;

use super::{
    events::{CollectAndSaveEvent, SaveGraphEvent, SaveUserPresetEvent},
    user_library::{
        ActivePatchTitle, DEFAULT_UNTITLED_PATCH_NAME, PersistenceStatusToast, UserPresetLibrary,
        next_saved_preset_name, sanitize_preset_name, save_user_preset, set_status_toast,
    },
};
use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{editor::GraphEditorWorld, physics::NodePhysics, widgets::cables_3d::Cable3d},
};

#[cfg(target_arch = "wasm32")]
pub(super) const WEB_PATCH_STORAGE_KEY: &str = "tona_patch";
#[cfg(target_arch = "wasm32")]
pub(super) const WEB_AUTOSAVE_STORAGE_KEY: &str = "tona_autosave";
#[cfg(target_arch = "wasm32")]
const JSON_DOWNLOAD_MIME_TYPE: &str = "application/json;charset=utf-8";
const DEFAULT_DOWNLOAD_STEM: &str = "tona_patch";
const MAX_DOWNLOAD_STEM_CHARS: usize = 64;
#[cfg(any(target_arch = "wasm32", test))]
const MEM_URI_PREFIX: &str = "mem://";
pub(super) const PATCH_ASSET_PARAM_KEYS: [&str; 5] = [
    "sample_path",
    "plugin_path",
    "wasm_path",
    "ir_path",
    "model_path",
];
const AUTOSAVE_INTERVAL_SECS: f32 = 120.0;

/// Sanitizes an arbitrary patch title into a safe, portable filename stem (without extension).
#[must_use]
pub(crate) fn sanitize_download_stem(raw: &str) -> String {
    let mut stem = String::new();
    let mut prev_underscore = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            stem.push(ch);
            prev_underscore = false;
        } else if ch == '_' || ch.is_whitespace() || !ch.is_control() {
            if !stem.is_empty() && !prev_underscore {
                stem.push('_');
                prev_underscore = true;
            }
        }
        if stem.len() >= MAX_DOWNLOAD_STEM_CHARS {
            break;
        }
    }
    let trimmed = stem.trim_matches(|c| c == '_' || c == '-' || c == '.');
    if trimmed.is_empty() {
        DEFAULT_DOWNLOAD_STEM.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Derives a sanitized `.json` download filename from a patch title.
#[must_use]
pub(crate) fn derived_patch_download_filename(title: &str) -> String {
    format!("{}.json", sanitize_download_stem(title))
}

/// Returns `true` if any node in `state` references a browser session-local `mem://` asset URI.
#[cfg(any(target_arch = "wasm32", test))]
#[must_use]
pub(crate) fn state_references_mem_samples(state: &TonaRackState) -> bool {
    for node_data in state.nodes.values() {
        if let Some(path_meta) = node_data.metadata.get::<crate::core::metadata::FilePath>()
            && path_meta.0.to_string_lossy().starts_with(MEM_URI_PREFIX)
        {
            return true;
        }
        for key in PATCH_ASSET_PARAM_KEYS {
            if let Some(val) = node_data.state.get_string_parameter(key)
                && val.starts_with(MEM_URI_PREFIX)
            {
                return true;
            }
        }
    }
    false
}

/// Builds the status toast message shown after downloading a `.json` patch file.
#[cfg(any(target_arch = "wasm32", test))]
#[must_use]
pub(crate) fn build_download_toast_message(filename: &str, has_mem_samples: bool) -> String {
    if has_mem_samples {
        format!("Downloaded: {filename} (session audio stays local)")
    } else {
        format!("Downloaded: {filename}")
    }
}

pub fn keyboard_persistence_trigger(
    mut commands: Commands,
    mut action_events: Option<MessageReader<crate::ui::keybindings::ActionEvent>>,
    mut save_preset_writer: MessageWriter<SaveUserPresetEvent>,
    asset_server: Option<Res<AssetServer>>,
    overlay_cam_q: Query<Entity, With<crate::ui::editor::OverlayCamera>>,
    user_library: Option<Res<UserPresetLibrary>>,
) {
    let Some(action_events) = action_events.as_mut() else {
        return;
    };
    for event in action_events.read() {
        match event.0 {
            crate::ui::keybindings::Action::SaveProject => {
                save_preset_writer.write(SaveUserPresetEvent(None));
            }
            crate::ui::keybindings::Action::LoadProject => {
                if let (Some(assets), Some(overlay_cam)) =
                    (asset_server.as_deref(), overlay_cam_q.iter().next())
                {
                    let initial_tab = if user_library
                        .as_deref()
                        .is_some_and(|l| !l.entries.is_empty())
                    {
                        crate::ui::library_browser::PresetCategoryFilter::Saved
                    } else {
                        crate::ui::library_browser::PresetCategoryFilter::All
                    };
                    crate::ui::library_browser::spawn_library_browser_modal_with_filter(
                        &mut commands,
                        assets,
                        overlay_cam,
                        initial_tab,
                    );
                }
            }
            _ => {}
        }
    }
}

#[derive(serde::Serialize)]
pub(super) struct SavedProjectEnvelope<'a> {
    pub(super) name: &'a str,
    pub(super) version: &'a str,
    pub(super) data: &'a TonaRackState,
}

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct SaveLibraryContext<'w> {
    pub user_library: Option<ResMut<'w, UserPresetLibrary>>,
    pub active_title: Option<ResMut<'w, ActivePatchTitle>>,
    pub toast: Option<ResMut<'w, PersistenceStatusToast>>,
    pub transport: Option<Res<'w, crate::audio::music::Transport>>,
    pub time: Option<Res<'w, Time>>,
}

fn commit_user_preset_save(
    custom_name: Option<&str>,
    state: &TonaRackState,
    lib_ctx: &mut SaveLibraryContext<'_>,
) {
    let existing: &[super::user_library::UserSavedPresetMeta] = lib_ctx
        .user_library
        .as_deref()
        .map_or(&[], |l| l.entries.as_slice());
    let base = lib_ctx
        .active_title
        .as_deref()
        .map_or(DEFAULT_UNTITLED_PATCH_NAME, |t| t.0.as_str());
    let chosen_name = custom_name
        .and_then(sanitize_preset_name)
        .unwrap_or_else(|| next_saved_preset_name(base, existing));
    let bpm = lib_ctx.transport.as_deref().map(|t| t.bpm);

    match save_user_preset(&chosen_name, state, bpm) {
        Ok(meta) => {
            info!("Saved preset '{}' (id={})", meta.name, meta.id);
            if let Some(ref mut title) = lib_ctx.active_title {
                title.0.clone_from(&meta.name);
            }
            set_status_toast(
                lib_ctx.toast.as_deref_mut(),
                lib_ctx.time.as_deref(),
                format!("Saved: {}", meta.name),
            );
            if let Some(ref mut library) = lib_ctx.user_library {
                library.entries.retain(|e| e.id != meta.id);
                library.entries.insert(0, meta);
            }
        }
        Err(err) => {
            error!("Failed saving preset '{chosen_name}': {err}");
            set_status_toast(
                lib_ctx.toast.as_deref_mut(),
                lib_ctx.time.as_deref(),
                format!("Save failed: {err}"),
            );
        }
    }
}

pub fn save_state_system(
    mut events: MessageReader<SaveGraphEvent>,
    mut user_preset_events: Option<MessageReader<SaveUserPresetEvent>>,
    mut state: ResMut<TonaRackState>,
    node_query: Query<(&NodeId, &NodePhysics)>,
    wire_query: Query<&Cable3d>,
    world_query: Query<&Transform, With<GraphEditorWorld>>,
    (audio_graph, mut lib_ctx): (
        Option<Res<crate::audio::graph::AudioGraph>>,
        SaveLibraryContext,
    ),
) {
    let mut synced_world = false;
    let mut ensure_synced = |st: &mut TonaRackState| {
        if !synced_world {
            update_state_from_world_with_graph(
                st,
                &node_query,
                &wire_query,
                &world_query,
                audio_graph.as_deref(),
            );
            synced_world = true;
        }
    };

    if let Some(ref mut preset_reader) = user_preset_events {
        for ev in preset_reader.read() {
            ensure_synced(&mut state);
            commit_user_preset_save(ev.0.as_deref(), &state, &mut lib_ctx);
        }
    }

    for event in events.read() {
        ensure_synced(&mut state);

        let Some(filename) = event.0.as_deref() else {
            commit_user_preset_save(None, &state, &mut lib_ctx);
            continue;
        };

        let title = lib_ctx
            .active_title
            .as_deref()
            .map_or(DEFAULT_UNTITLED_PATCH_NAME, |t| t.0.as_str());
        let project_json = SavedProjectEnvelope {
            name: title,
            version: env!("CARGO_PKG_VERSION"),
            data: &state,
        };
        match serde_json::to_string_pretty(&project_json) {
            Ok(json) => {
                #[cfg(not(target_arch = "wasm32"))]
                write_json_to_file(filename, &json);

                #[cfg(target_arch = "wasm32")]
                {
                    if let Err(err) = save_json_to_local_storage(WEB_PATCH_STORAGE_KEY, &json) {
                        set_status_toast(
                            lib_ctx.toast.as_deref_mut(),
                            lib_ctx.time.as_deref(),
                            format!("Storage note: {err}"),
                        );
                    }
                    trigger_browser_download(filename, &json);
                }
            }
            Err(e) => {
                error!("Failed to serialize state: {}", e);
                set_status_toast(
                    lib_ctx.toast.as_deref_mut(),
                    lib_ctx.time.as_deref(),
                    format!("Save failed: {e}"),
                );
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn save_json_to_local_storage(key: &str, json: &str) -> Result<(), String> {
    let Some(window) = web_sys::window() else {
        warn!("Browser window unavailable; skipping localStorage write for '{key}'");
        return Err("browser window unavailable".to_string());
    };
    match window.local_storage() {
        Ok(Some(storage)) => match storage.set_item(key, json) {
            Ok(()) => {
                info!("State saved to localStorage '{key}'");
                Ok(())
            }
            Err(e) => {
                error!("Failed to save '{key}' to localStorage: {e:?}");
                Err("localStorage quota exceeded".to_string())
            }
        },
        Ok(None) => {
            warn!("Browser localStorage is unavailable for '{key}'");
            Err("localStorage unavailable".to_string())
        }
        Err(e) => {
            warn!("Failed to access browser localStorage for '{key}': {e:?}");
            Err("localStorage access denied".to_string())
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn trigger_browser_download(filename: &str, json: &str) {
    crate::ui::file_dialog_web::trigger_web_binary_download(
        filename,
        JSON_DOWNLOAD_MIME_TYPE,
        json.as_bytes(),
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn atomic_temp_path(target: &std::path::Path) -> std::path::PathBuf {
    let unique = uuid::Uuid::new_v4();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("patch.json");
    let tmp_name = format!(".{file_name}.{unique}.tmp");
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => std::path::PathBuf::from(tmp_name),
    }
}

/// Writes JSON content atomically to `target_path` via temp file + rename, returning an error string on failure.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_json_to_file_checked(
    target_path: &std::path::Path,
    json: &str,
) -> Result<(), String> {
    let tmp_path = atomic_temp_path(target_path);
    let write_result = (|| -> std::io::Result<()> {
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp_path, target_path)?;
        Ok(())
    })();
    match write_result {
        Ok(()) => Ok(()),
        Err(e) => {
            if tmp_path.exists()
                && let Err(rm_err) = std::fs::remove_file(&tmp_path)
            {
                bevy::log::debug!(
                    "Failed to remove temporary save file {}: {rm_err}",
                    tmp_path.display()
                );
            }
            Err(format!("Failed to save {}: {e}", target_path.display()))
        }
    }
}

/// Writes JSON content atomically to a file via temp file + rename.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_json_to_file(filename: &str, json: &str) {
    match write_json_to_file_checked(std::path::Path::new(filename), json) {
        Ok(()) => bevy::log::info!("State saved to {filename}"),
        Err(err) => bevy::log::error!("{err}"),
    }
}

pub fn update_state_from_world(
    state: &mut TonaRackState,
    node_query: &Query<(&NodeId, &NodePhysics)>,
    wire_query: &Query<&Cable3d>,
    world_query: &Query<&Transform, With<GraphEditorWorld>>,
) {
    update_state_from_world_with_graph(state, node_query, wire_query, world_query, None);
}

pub fn update_state_from_world_with_graph(
    state: &mut TonaRackState,
    node_query: &Query<(&NodeId, &NodePhysics)>,
    wire_query: &Query<&Cable3d>,
    world_query: &Query<&Transform, With<GraphEditorWorld>>,
    audio_graph: Option<&crate::audio::graph::AudioGraph>,
) {
    let mut physics_map = std::collections::HashMap::<uuid::Uuid, Vec2>::new();
    for (id, phys) in node_query.iter() {
        physics_map.insert(id.0, phys.target_position);
    }

    for (uuid, node_data) in &mut state.nodes {
        if let Some(pos) = physics_map.get(uuid) {
            node_data.position = *pos;
        }
    }

    let existing_colors: std::collections::HashMap<
        (uuid::Uuid, String, uuid::Uuid, String),
        LinearRgba,
    > = state
        .wires
        .iter()
        .map(|w| {
            (
                (
                    w.source_node,
                    w.source_port.clone(),
                    w.dest_node,
                    w.dest_port.clone(),
                ),
                w.color,
            )
        })
        .collect();

    let mut cable_colors =
        std::collections::HashMap::<(uuid::Uuid, String, uuid::Uuid, String), LinearRgba>::new();
    let mut cable_wires = Vec::new();
    for wire in wire_query.iter() {
        if wire.is_drag {
            continue;
        }
        if let (Some(sn), Some(sp), Some(tn), Some(tp)) = (
            wire.source_node,
            &wire.source_pin,
            wire.target_node,
            &wire.target_pin,
        ) {
            let color = LinearRgba::from(wire.color);
            cable_colors.insert((sn.0, sp.clone(), tn.0, tp.clone()), color);
            cable_wires.push(crate::core::state::WireData {
                source_node: sn.0,
                source_port: sp.clone(),
                dest_node: tn.0,
                dest_port: tp.clone(),
                color,
            });
        }
    }

    if let Some(graph) = audio_graph {
        if !graph.wires.is_empty() {
            state.wires = graph
                .wires
                .iter()
                .filter(|w| {
                    state.nodes.is_empty()
                        || (state.nodes.contains_key(&w.source_node.0)
                            && state.nodes.contains_key(&w.target_node.0))
                })
                .map(|w| {
                    let key = (
                        w.source_node.0,
                        w.source_pin.clone(),
                        w.target_node.0,
                        w.target_pin.clone(),
                    );
                    let color = cable_colors
                        .get(&key)
                        .or_else(|| existing_colors.get(&key))
                        .copied()
                        .unwrap_or(LinearRgba::WHITE);
                    crate::core::state::WireData {
                        source_node: key.0,
                        source_port: key.1,
                        dest_node: key.2,
                        dest_port: key.3,
                        color,
                    }
                })
                .collect();
        } else if !cable_wires.is_empty() {
            state.wires = cable_wires;
        } else {
            state.wires.clear();
        }
    } else if !cable_wires.is_empty() {
        state.wires = cable_wires;
    }

    if let Some(world_tf) = world_query.iter().next() {
        state.view = crate::core::state::ViewData {
            translation: world_tf.translation,
            scale: world_tf.scale,
        };
    }
}

pub fn autosave_system(
    time: Res<Time>,
    mut timer: Local<Timer>,
    mut state: ResMut<TonaRackState>,
    node_query: Query<(&NodeId, &NodePhysics)>,
    wire_query: Query<&Cable3d>,
    world_query: Query<&Transform, With<GraphEditorWorld>>,
    audio_graph: Option<Res<crate::audio::graph::AudioGraph>>,
) {
    if timer.duration().as_secs() == 0 {
        *timer = Timer::from_seconds(AUTOSAVE_INTERVAL_SECS, TimerMode::Repeating);
    }

    timer.tick(time.delta());

    if timer.just_finished() {
        info!("Autosaving project...");
        update_state_from_world_with_graph(
            &mut state,
            &node_query,
            &wire_query,
            &world_query,
            audio_graph.as_deref(),
        );

        let project_json = SavedProjectEnvelope {
            name: "Autosave",
            version: env!("CARGO_PKG_VERSION"),
            data: &state,
        };

        match serde_json::to_string_pretty(&project_json) {
            Ok(json) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    // Move file I/O to async task pool to avoid blocking the main thread.
                    bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default)
                        .spawn(async move {
                            let path = std::path::Path::new("autosaves");
                            if let Err(e) = std::fs::create_dir_all(path) {
                                bevy::log::error!("Failed to create autosave directory: {e}");
                                return;
                            }
                            let filepath = path.join("autosave.json");
                            write_json_to_file(&filepath.to_string_lossy(), &json);
                        })
                        .detach();
                }

                #[cfg(target_arch = "wasm32")]
                {
                    if let Err(err) = save_json_to_local_storage(WEB_AUTOSAVE_STORAGE_KEY, &json) {
                        warn!("Autosave localStorage write failed: {err}");
                    }
                }
            }
            Err(e) => {
                error!("Failed to serialize autosave state: {e}");
            }
        }
    }
}

/// # Errors
///
/// Returns an error if any I/O operation fails during asset collection.
pub fn collect_project_assets(
    state: &mut TonaRackState,
    project_dir: &std::path::Path,
) -> std::io::Result<usize> {
    let assets_dir = project_dir.join("assets");

    std::fs::create_dir_all(&assets_dir)?;

    let mut assets_collected = 0;
    // Collect copy operations to perform asynchronously.
    let mut copy_ops: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();

    for node_data in state.nodes.values_mut() {
        if let Some(path_meta) = node_data.metadata.get::<crate::core::metadata::FilePath>() {
            let path = &path_meta.0;
            if path.exists()
                && path.is_file()
                && let Some(file_name) = path.file_name()
            {
                let dest = assets_dir.join(file_name);
                copy_ops.push((path.clone(), dest));
                let rel_path = std::path::PathBuf::from("assets").join(file_name);
                node_data
                    .metadata
                    .insert(crate::core::metadata::FilePath(rel_path));
                assets_collected += 1;
            }
        }

        for key in PATCH_ASSET_PARAM_KEYS {
            if let Some(path_str) = node_data.state.get_string_parameter(key) {
                let path = std::path::Path::new(&path_str);
                if path.exists()
                    && path.is_file()
                    && let Some(file_name) = path.file_name()
                {
                    let dest = assets_dir.join(file_name);
                    copy_ops.push((path.to_path_buf(), dest));
                    let rel_path = std::path::PathBuf::from("assets").join(file_name);
                    node_data
                        .state
                        .set_string_parameter(key, rel_path.to_str().unwrap_or(""));
                    assets_collected += 1;
                }
            }
        }
    }

    // Perform file copies on the async task pool to avoid blocking the main thread.
    // Use get_or_init to safely handle contexts where the pool hasn't been initialized (e.g., tests).
    if !copy_ops.is_empty() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default)
            .spawn(async move {
                for (src, dest) in copy_ops {
                    if let Err(e) = std::fs::copy(&src, &dest) {
                        bevy::log::error!("Failed to copy asset {:?} to {:?}: {}", src, dest, e);
                    }
                }
            })
            .detach();
    }

    Ok(assets_collected)
}

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct CollectFeedbackContext<'w> {
    pub active_title: Option<Res<'w, ActivePatchTitle>>,
    pub toast: Option<ResMut<'w, PersistenceStatusToast>>,
    pub time: Option<Res<'w, Time>>,
    #[cfg(target_arch = "wasm32")]
    pub web_file_store: Option<Res<'w, crate::ui::file_dialog_web::WebFileStore>>,
}

pub fn collect_and_save_system(
    mut events: MessageReader<CollectAndSaveEvent>,
    mut state: ResMut<TonaRackState>,
    node_query: Query<(&NodeId, &NodePhysics)>,
    wire_query: Query<&Cable3d>,
    world_query: Query<&Transform, With<GraphEditorWorld>>,
    (audio_graph, mut feedback): (
        Option<Res<crate::audio::graph::AudioGraph>>,
        CollectFeedbackContext,
    ),
) {
    for event in events.read() {
        update_state_from_world_with_graph(
            &mut state,
            &node_query,
            &wire_query,
            &world_query,
            audio_graph.as_deref(),
        );

        let title = feedback
            .active_title
            .as_deref()
            .and_then(|t| sanitize_preset_name(&t.0))
            .unwrap_or_else(|| DEFAULT_UNTITLED_PATCH_NAME.to_string());

        #[cfg(target_arch = "wasm32")]
        {
            let has_mem = state_references_mem_samples(&state);
            if has_mem && let Some(store) = feedback.web_file_store.as_deref() {
                match super::patch_bundle::pack_patch_bundle_zip(&title, &mut state, |uuid| {
                    store
                        .files
                        .get(uuid)
                        .map(|bytes| (bytes.as_slice(), store.names.get(uuid).map(String::as_str)))
                }) {
                    Ok(packed) if packed.bundled_count > 0 => {
                        let derived_zip =
                            super::patch_bundle::derived_patch_bundle_filename(&title);
                        let filename = match event.0.as_deref() {
                            Some(explicit) if explicit.ends_with(".zip") => explicit.to_string(),
                            Some(explicit) => {
                                let stem = explicit.strip_suffix(".json").unwrap_or(explicit);
                                format!("{stem}.zip")
                            }
                            None => derived_zip,
                        };
                        crate::ui::file_dialog_web::trigger_web_binary_download(
                            &filename,
                            super::patch_bundle::PATCH_BUNDLE_MIME,
                            &packed.zip_bytes,
                        );
                        set_status_toast(
                            feedback.toast.as_deref_mut(),
                            feedback.time.as_deref(),
                            super::patch_bundle::build_bundle_download_toast_message(
                                &filename,
                                packed.bundled_count,
                                packed.missing_count,
                            ),
                        );
                        continue;
                    }
                    Ok(_) => {}
                    Err(err) => {
                        error!("Failed packing patch .zip bundle: {err}");
                        set_status_toast(
                            feedback.toast.as_deref_mut(),
                            feedback.time.as_deref(),
                            format!("Bundle download failed: {err}"),
                        );
                        continue;
                    }
                }
            }
            let project_json = SavedProjectEnvelope {
                name: &title,
                version: env!("CARGO_PKG_VERSION"),
                data: &state,
            };
            match serde_json::to_string_pretty(&project_json) {
                Ok(json) => {
                    if let Err(err) = save_json_to_local_storage(WEB_PATCH_STORAGE_KEY, &json) {
                        warn!("Download localStorage backup failed: {err}");
                    }
                    let derived = derived_patch_download_filename(&title);
                    let filename = event.0.as_deref().unwrap_or(&derived);
                    trigger_browser_download(filename, &json);
                    set_status_toast(
                        feedback.toast.as_deref_mut(),
                        feedback.time.as_deref(),
                        build_download_toast_message(filename, has_mem),
                    );
                }
                Err(e) => {
                    error!("Failed to serialize state for download: {e}");
                    set_status_toast(
                        feedback.toast.as_deref_mut(),
                        feedback.time.as_deref(),
                        format!("Download failed: {e}"),
                    );
                }
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let base_path = event
                .0
                .clone()
                .unwrap_or_else(|| sanitize_download_stem(&title));
            let project_dir = std::path::Path::new(&base_path);

            let assets_collected = match collect_project_assets(&mut state, project_dir) {
                Ok(count) => count,
                Err(e) => {
                    error!(
                        "Failed to collect assets for project {:?}: {}",
                        project_dir, e
                    );
                    set_status_toast(
                        feedback.toast.as_deref_mut(),
                        feedback.time.as_deref(),
                        format!("Collect failed: {e}"),
                    );
                    continue;
                }
            };

            let project_json = SavedProjectEnvelope {
                name: &title,
                version: env!("CARGO_PKG_VERSION"),
                data: &state,
            };

            match serde_json::to_string_pretty(&project_json) {
                Ok(json) => {
                    let filename = project_dir.join("patch.json");
                    match write_json_to_file_checked(&filename, &json) {
                        Ok(()) => {
                            info!(
                                "Project collected with {} assets and saved to {:?}",
                                assets_collected, filename
                            );
                            set_status_toast(
                                feedback.toast.as_deref_mut(),
                                feedback.time.as_deref(),
                                format!("Collected: {title}"),
                            );
                        }
                        Err(err) => {
                            error!("{err}");
                            set_status_toast(
                                feedback.toast.as_deref_mut(),
                                feedback.time.as_deref(),
                                format!("Collect failed: {err}"),
                            );
                        }
                    }
                }
                Err(e) => {
                    error!("Failed to serialize state: {}", e);
                    set_status_toast(
                        feedback.toast.as_deref_mut(),
                        feedback.time.as_deref(),
                        format!("Collect failed: {e}"),
                    );
                }
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn save_preserves_audio_graph_wires_when_cables_3d_empty_and_enriches_colors() {
        let mut app = App::new();
        app.add_message::<SaveGraphEvent>()
            .init_resource::<TonaRackState>()
            .init_resource::<crate::audio::graph::AudioGraph>()
            .add_systems(Update, save_state_system);

        let a = NodeId::new();
        let b = NodeId::new();
        app.world_mut()
            .resource_mut::<crate::audio::graph::AudioGraph>()
            .wires
            .push(crate::audio::graph::Wire {
                source_node: a,
                source_pin: "out".into(),
                target_node: b,
                target_pin: "in".into(),
            });

        let dir = tempfile::tempdir().expect("tempdir must succeed");
        let save_path = dir.path().join("no_cables.json");
        let msg_id = app.world_mut().write_message(SaveGraphEvent(Some(
            save_path.to_string_lossy().into_owned(),
        )));
        assert!(msg_id.is_some());
        app.update();

        let state = app.world().resource::<TonaRackState>();
        assert_eq!(
            state.wires.len(),
            1,
            "AudioGraph wires must NOT be wiped when Cable3d query is empty"
        );
        assert_eq!(state.wires[0].source_node, a.0);
        assert_eq!(state.wires[0].dest_node, b.0);
        assert!(save_path.exists());

        // Now spawn a Cable3d with custom color and verify color enrichment + atomic overwrite.
        let red = Color::srgb(0.9, 0.1, 0.1);
        app.world_mut().spawn(Cable3d {
            source_node: Some(a),
            source_pin: Some("out".into()),
            target_node: Some(b),
            target_pin: Some("in".into()),
            is_drag: false,
            color: red,
            ..default()
        });
        let msg_id2 = app.world_mut().write_message(SaveGraphEvent(Some(
            save_path.to_string_lossy().into_owned(),
        )));
        assert!(msg_id2.is_some());
        app.update();

        let state_after = app.world().resource::<TonaRackState>();
        assert_eq!(state_after.wires.len(), 1);
        assert_eq!(state_after.wires[0].color, LinearRgba::from(red));

        // Verify atomic write left zero lingering .tmp files.
        let leftover_tmps: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read_dir must succeed")
            .map(|e| e.expect("dir entry must be readable").file_name())
            .filter(|name| name.to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftover_tmps.is_empty(),
            "No .tmp files should remain after atomic save"
        );
    }

    #[test]
    fn test_sanitize_download_stem_and_derived_filename() {
        assert_eq!(sanitize_download_stem("Bass Face 1"), "Bass_Face_1");
        assert_eq!(
            sanitize_download_stem("  My / Synth: Lead?!  "),
            "My_Synth_Lead"
        );
        assert_eq!(sanitize_download_stem("../../etc/passwd"), "etc_passwd");
        assert_eq!(sanitize_download_stem("...///..."), DEFAULT_DOWNLOAD_STEM);
        assert_eq!(sanitize_download_stem(""), DEFAULT_DOWNLOAD_STEM);
        assert_eq!(
            derived_patch_download_filename("Warm Pad 2"),
            "Warm_Pad_2.json"
        );
        let long_name = "a".repeat(120);
        assert!(sanitize_download_stem(&long_name).len() <= MAX_DOWNLOAD_STEM_CHARS);
    }

    #[test]
    fn test_state_references_mem_samples_detects_param_and_metadata() {
        use crate::core::state::NodeState;

        let mut state = TonaRackState::default();
        assert!(!state_references_mem_samples(&state));

        let mut sampler_state = crate::modules::sampler::SamplerModuleState::default();
        sampler_state.set_string_parameter("sample_path", "assets/audio/test_beep.wav");
        state.nodes.insert(
            uuid::Uuid::new_v4(),
            crate::core::state::NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::new(sampler_state),
                metadata: crate::core::state::NodeMetadata::default(),
            },
        );
        assert!(!state_references_mem_samples(&state));

        let conv_state = audio_engine::modules::convolution::ConvolutionState {
            mix: 0.4,
            ir_path: Some("mem://11111111-2222-3333-4444-555555555555".to_string()),
        };
        state.nodes.insert(
            uuid::Uuid::new_v4(),
            crate::core::state::NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::new(conv_state),
                metadata: crate::core::state::NodeMetadata::default(),
            },
        );
        assert!(state_references_mem_samples(&state));

        let mut meta_only_state = TonaRackState::default();
        let mut md = crate::core::state::NodeMetadata::new();
        md.insert(crate::core::metadata::FilePath(std::path::PathBuf::from(
            "mem://aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
        )));
        meta_only_state.nodes.insert(
            uuid::Uuid::new_v4(),
            crate::core::state::NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::new(crate::core::empty_state::EmptyNodeState),
                metadata: md,
            },
        );
        assert!(state_references_mem_samples(&meta_only_state));
    }

    #[test]
    fn test_build_download_toast_message_includes_mem_note_when_needed() {
        assert_eq!(
            build_download_toast_message("Warm_Pad.json", false),
            "Downloaded: Warm_Pad.json"
        );
        assert_eq!(
            build_download_toast_message("Warm_Pad.json", true),
            "Downloaded: Warm_Pad.json (session audio stays local)"
        );
    }

    #[test]
    fn test_collect_and_save_preserves_active_patch_title_and_sets_toast() {
        let mut app = App::new();
        app.add_message::<CollectAndSaveEvent>()
            .init_resource::<TonaRackState>()
            .insert_resource(ActivePatchTitle("Midnight Acid".to_string()))
            .init_resource::<PersistenceStatusToast>()
            .add_systems(Update, collect_and_save_system);

        let dir = tempfile::tempdir().expect("tempdir must succeed");
        let target_dir = dir.path().join("collected");
        let msg_id = app.world_mut().write_message(CollectAndSaveEvent(Some(
            target_dir.to_string_lossy().into_owned(),
        )));
        assert!(msg_id.is_some());
        app.update();

        let written = std::fs::read_to_string(target_dir.join("patch.json"))
            .expect("patch.json must be written");
        assert!(
            written.contains("\"name\": \"Midnight Acid\""),
            "collect_and_save_system must preserve ActivePatchTitle, got: {written}"
        );
        let toast = app.world().resource::<PersistenceStatusToast>();
        let (msg, _) = toast
            .active
            .as_ref()
            .expect("collect_and_save_system must update PersistenceStatusToast");
        assert_eq!(msg, "Collected: Midnight Acid");
    }
}
