//! Multi-file `use "tracks/..."` workspace snapshot and recomposition helpers for `WasmStudioWorker` (`M41.10`).

use alloc::{collections::BTreeMap, format, string::String};

use serde::Deserialize;
use tonalang::{
    ffi_offline_render::recompose_workspace_source_for_export,
    workspace::{TonaWorkspace, discover_tracks_from_main_imports},
};

use crate::worker::WasmStudioWorker;

#[derive(Debug, Default, Deserialize)]
struct EventWorkspaceFilesDto {
    #[serde(default)]
    workspace_files: BTreeMap<String, String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    track_sources: BTreeMap<String, String>,
}

fn is_project_meta_key(path: &str) -> bool {
    matches!(
        path,
        ".tona_project_meta.json" | ".vibe_project_meta.json" | "project_meta.json"
    )
}

fn normalize_track_source_key(raw_key: &str) -> String {
    let trimmed = raw_key.trim().replace('\\', "/");
    if matches!(trimmed.as_str(), "main" | "main.tona" | "main.vs") {
        return String::from("main.tona");
    }
    if trimmed.starts_with("tracks/") || trimmed.starts_with("scenes/") {
        if trimmed.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
        }) {
            return trimmed;
        }
        return format!("{trimmed}.tona");
    }
    let stem = trimmed
        .strip_suffix(".tona")
        .or_else(|| trimmed.strip_suffix(".vs"))
        .unwrap_or(&trimmed);
    format!("tracks/{stem}.tona")
}

impl WasmStudioWorker {
    /// Collects all workspace `.tona` files (`main.tona` + `tracks/*.tona`) across `jj_repo`,
    /// `StudioCore::workspace_files`, and any explicit map attached to `ev` (`M41.10`).
    #[must_use]
    pub(crate) fn collect_effective_workspace_files(
        &self,
        ev: Option<&serde_json::Value>,
    ) -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        if let Some(wc) = self.jj_repo.working_copy_commit() {
            for (path, merge_val) in &wc.tree.files {
                if !is_project_meta_key(path) {
                    files.insert(path.clone(), merge_val.active_value().clone());
                }
            }
        }
        for (path, content) in &self.core.state().workspace_files {
            if !is_project_meta_key(path) {
                files.insert(path.clone(), content.clone());
            }
        }
        if !self.core.state().code_text.trim().is_empty() {
            files.insert(
                String::from("main.tona"),
                self.core.state().code_text.clone(),
            );
        }
        if let Some(ev_val) = ev {
            match serde_json::from_value::<EventWorkspaceFilesDto>(ev_val.clone()) {
                Ok(parsed) => {
                    for (k, v) in parsed.track_sources {
                        if !v.trim().is_empty() {
                            files.insert(normalize_track_source_key(&k), v);
                        }
                    }
                    for (k, v) in parsed.files {
                        if !k.trim().is_empty() {
                            files.insert(normalize_track_source_key(&k), v);
                        }
                    }
                    for (k, v) in parsed.workspace_files {
                        if !k.trim().is_empty() {
                            files.insert(normalize_track_source_key(&k), v);
                        }
                    }
                }
                Err(err) => {
                    tracing::trace!(
                        error = %err,
                        "Event payload had no custom workspace_files map"
                    );
                }
            }
        }
        files
    }

    /// Resolves and joins multi-file `use "tracks/..."` workspace sources for WASM exports (`M41.10`).
    #[must_use]
    pub(crate) fn resolve_export_source_with_workspace_files(
        &self,
        code_override: Option<&str>,
        ev: Option<&serde_json::Value>,
    ) -> String {
        let ws_files = self.collect_effective_workspace_files(ev);
        let raw_main = code_override
            .filter(|s| !s.trim().is_empty())
            .or_else(|| ws_files.get("main.tona").map(String::as_str))
            .unwrap_or(&self.core.state.code_text);
        recompose_workspace_source_for_export(raw_main, &ws_files)
    }

    /// Builds a [`TonaWorkspace`] snapshot from the current [`StudioCore`] script and multi-file tree.
    pub(crate) fn build_tona_workspace_snapshot(
        &self,
        code_override: Option<&str>,
        bpm_override: Option<f64>,
    ) -> TonaWorkspace {
        self.build_tona_workspace_snapshot_with_event(code_override, bpm_override, None)
    }

    /// Builds a [`TonaWorkspace`] snapshot honoring multi-file `use "tracks/..."` maps (`M41.10`).
    pub(crate) fn build_tona_workspace_snapshot_with_event(
        &self,
        code_override: Option<&str>,
        bpm_override: Option<f64>,
        ev: Option<&serde_json::Value>,
    ) -> TonaWorkspace {
        let ws_files = self.collect_effective_workspace_files(ev);
        let raw_main_owned = code_override
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .or_else(|| {
                ws_files
                    .get("main.tona")
                    .or_else(|| ws_files.get("main.vs"))
                    .cloned()
            })
            .unwrap_or_else(|| self.core.state.code_text.clone());
        let raw_main = raw_main_owned.as_str();
        let recomposed = recompose_workspace_source_for_export(raw_main, &ws_files);
        let lens =
            tonalang::lens::extract_document_lens_arc_with_virtual_files(&recomposed, &ws_files);

        let track_files_from_map: BTreeMap<String, String> = ws_files
            .into_iter()
            .filter(|(k, v)| {
                k != "main.tona"
                    && k != "main.vs"
                    && !is_project_meta_key(k)
                    && !v.trim().is_empty()
                    && k.rsplit_once('.').is_some_and(|(_, ext)| {
                        ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
                    })
            })
            .collect();

        let mut ws = if !discover_tracks_from_main_imports(raw_main).is_empty()
            && !track_files_from_map.is_empty()
        {
            match tonalang::workspace::explode_into_lane_files(&recomposed) {
                Ok(lws) if !lws.lanes.is_empty() => lws.to_tona_workspace(),
                Ok(_) => {
                    TonaWorkspace::from_bare_sources(String::from(raw_main), track_files_from_map)
                }
                Err(err) => {
                    tracing::debug!(
                        error = %err,
                        "build_tona_workspace_snapshot explode_into_lane_files fallback to bare sources"
                    );
                    TonaWorkspace::from_bare_sources(String::from(raw_main), track_files_from_map)
                }
            }
        } else {
            match tonalang::workspace::explode_into_lane_files(&recomposed) {
                Ok(lws) => lws.to_tona_workspace(),
                Err(err) => {
                    tracing::debug!(
                        error = %err,
                        "build_tona_workspace_snapshot fallback to un-exploded master source"
                    );
                    let mut track_files = track_files_from_map;
                    for inst in &lens.instruments {
                        let file_path = format!("tracks/{}.tona", inst.instrument_id);
                        track_files.entry(file_path.clone()).or_insert_with(|| {
                            tonalang::lens::extract_lane_source_from_main(&file_path, &recomposed)
                        });
                    }
                    TonaWorkspace::from_bare_sources(recomposed, track_files)
                }
            }
        };
        let effective_bpm = bpm_override
            .or_else(|| (lens.bpm > 20.0).then_some(lens.bpm))
            .unwrap_or_else(|| self.core.state().transport.bpm)
            .clamp(20.0, 300.0);
        ws.manifest.metadata.bpm = effective_bpm;
        if let Some(ref raw_manifest) = self.imported_manifest_json {
            match serde_json::from_str::<tonalang::workspace::ProjectManifest>(raw_manifest) {
                Ok(parsed) if !parsed.audio_lock.is_empty() => {
                    ws.manifest.audio_lock = parsed.audio_lock;
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "Failed parsing imported_manifest_json while preserving audio_lock for export"
                    );
                }
            }
        }
        ws
    }
}
