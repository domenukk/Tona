//! Multi-project catalog persistence and CRUD command handlers for [`WasmStudioWorker`].

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::DEFAULT_OPEN_AS_NEW_PROJECT;
use crate::{
    bridge_commands::BridgeCommandRequest,
    bridge_events::{ev_bool, ev_str},
    opfs_store::normalize_project_id,
    worker::{WasmStudioWorker, now_epoch_ms},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedProjectSummaryDto {
    pub(super) project_id: String,
    title: String,
    bpm: f64,
    updated_at_ms: u64,
    revision: u64,
    is_active: bool,
}

#[derive(Debug, Serialize)]
struct ProjectManagerResponseDto<'a> {
    status: &'static str,
    active_project_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    deleted_project_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<SavedProjectSummaryDto>,
    projects: Vec<SavedProjectSummaryDto>,
    code: &'a str,
    source: &'a str,
    bpm: f64,
    revision: u64,
}

pub(super) fn derive_project_title_from_vs_filename(file_name: &str) -> String {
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
        .unwrap_or(base)
        .replace(['_', '-'], " ");
    let clean = stem.split_whitespace().collect::<Vec<&str>>().join(" ");
    if clean.is_empty() {
        String::from("Imported Project")
    } else {
        clean
    }
}

fn generate_unique_saved_project_id(title: &str, existing: &[SavedProjectSummaryDto]) -> String {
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
    let ts = now_epoch_ms();
    let mut seq = 0_u64;
    loop {
        let candidate = if seq == 0 {
            normalize_project_id(&format!("{prefix}_{ts}"))
        } else {
            normalize_project_id(&format!("{prefix}_{ts}_{seq}"))
        };
        if !existing.iter().any(|p| p.project_id == candidate) {
            return candidate;
        }
        seq = seq.saturating_add(1);
    }
}

impl WasmStudioWorker {
    fn load_saved_project_catalog(&self) -> Vec<SavedProjectSummaryDto> {
        let Some(raw) = self.read_raw_project_catalog_bytes() else {
            return Vec::new();
        };
        match serde_json::from_slice::<Vec<SavedProjectSummaryDto>>(&raw) {
            Ok(list) => list,
            Err(err) => {
                tracing::warn!("load_saved_project_catalog decode warning: {err}");
                Vec::new()
            }
        }
    }

    fn save_saved_project_catalog(&mut self, entries: &[SavedProjectSummaryDto]) {
        match serde_json::to_vec(entries) {
            Ok(bytes) => self.save_raw_project_catalog_bytes(&bytes),
            Err(err) => tracing::warn!("save_saved_project_catalog serialize warning: {err}"),
        }
    }

    fn upsert_active_project_catalog(
        &mut self,
        title_override: Option<&str>,
    ) -> SavedProjectSummaryDto {
        let mut entries = self.load_saved_project_catalog();
        let active_id = self.project_id.clone();
        let title = title_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                entries
                    .iter()
                    .find(|e| e.project_id == active_id)
                    .map(|e| e.title.clone())
            })
            .unwrap_or_else(|| {
                if active_id == "default_project" {
                    String::from("Live Studio Session")
                } else {
                    active_id.replace('_', " ")
                }
            });
        for item in &mut entries {
            item.is_active = item.project_id == active_id;
        }
        let entry = SavedProjectSummaryDto {
            project_id: active_id.clone(),
            title,
            bpm: self.core.state().transport.bpm.clamp(20.0, 300.0),
            updated_at_ms: now_epoch_ms(),
            revision: self.core.state().revision.0,
            is_active: true,
        };
        if let Some(slot) = entries.iter_mut().find(|e| e.project_id == active_id) {
            *slot = entry.clone();
        } else {
            entries.push(entry.clone());
        }
        self.save_saved_project_catalog(&entries);
        entry
    }

    pub(super) fn build_project_manager_response(
        &self,
        status: &'static str,
        project: Option<SavedProjectSummaryDto>,
        deleted_project_id: Option<&str>,
    ) -> serde_json::Value {
        let mut projects = self.load_saved_project_catalog();
        for item in &mut projects {
            item.is_active = item.project_id == self.project_id;
        }
        projects.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.project_id.cmp(&b.project_id))
        });
        let code = &self.core.state().code_text;
        crate::wasm_dtos::to_json_val(&ProjectManagerResponseDto {
            status,
            active_project_id: &self.project_id,
            deleted_project_id,
            project,
            projects,
            code,
            source: code,
            bpm: self.core.state().transport.bpm,
            revision: self.core.state().revision.0,
        })
    }

    pub(super) fn create_project_record_inner(
        &mut self,
        title: Option<&str>,
        initial_code: Option<&str>,
    ) -> SavedProjectSummaryDto {
        let existing = self.load_saved_project_catalog();
        let clean_title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled Project");
        let new_id = generate_unique_saved_project_id(clean_title, &existing);
        self.bind_fresh_project_scope(&new_id);
        self.sample_bank.clear();
        self.bump_sample_bank_generation();
        self.sample_wav_blobs.clear();
        let starter_code = initial_code
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(tonalang::DEFAULT_INITIAL_SCRIPT);
        let (_, mutated) = self.apply_mutated_code_verbatim(String::from(starter_code));
        self.rebaseline_active_project_history();
        tracing::debug!(mutated, project_id = %new_id, "created project source");
        self.persist_current_project_logged("create_project_next");
        self.upsert_active_project_catalog(Some(clean_title))
    }

    pub(super) fn archive_outgoing_project(&mut self, context: &str) {
        if !self.sample_wav_blobs.is_empty()
            || self
                .opfs
                .active_sample_cas_index()
                .is_some_and(|idx| !idx.is_empty())
        {
            self.persist_samples_manifest_to_stores();
        }
        self.persist_jj_repo_to_stores();
        self.persist_current_project_logged(context);
        let prev = self.upsert_active_project_catalog(None);
        tracing::debug!(context = %context, prev_project_id = %prev.project_id, "archived outgoing project");
    }

    pub(super) fn execute_list_projects_command(&mut self) -> serde_json::Value {
        let active = self.upsert_active_project_catalog(None);
        self.build_project_manager_response("projects_listed", Some(active), None)
    }

    pub(super) fn execute_create_project_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        self.archive_outgoing_project("create_project_prev");
        let title = req
            .new_name
            .as_deref()
            .or(req.label.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "title")));
        let code = req.code.as_deref().or(req.source.as_deref());
        let created = self.create_project_record_inner(title, code);
        (
            self.build_project_manager_response("project_created", Some(created), None),
            true,
        )
    }

    pub(super) fn execute_switch_project_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let raw_id = req
            .target_id
            .as_deref()
            .or(req.session_hash.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "project_id")))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(target) = raw_id else {
            return (
                crate::wasm_dtos::error_response_val("switch_project requires project_id"),
                false,
            );
        };
        self.archive_outgoing_project("switch_project_prev");
        let target_id = normalize_project_id(target);
        self.has_explicit_project_id = true;
        self.bind_or_switch_project(&target_id);
        self.bump_workspace_cache_epoch();
        self.sync_audio_worklet_after_project_switch();
        let active = self.upsert_active_project_catalog(None);
        (
            self.build_project_manager_response("project_switched", Some(active), None),
            true,
        )
    }

    pub(super) fn execute_save_project_as_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let raw_title = req
            .new_name
            .as_deref()
            .or(req.label.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "title")))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(clean_title) = raw_title else {
            return (
                crate::wasm_dtos::error_response_val("save_project_as requires a non-empty title"),
                false,
            );
        };
        self.archive_outgoing_project("save_project_as_prev");
        let existing = self.load_saved_project_catalog();
        let requested_id = req
            .target_id
            .as_deref()
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "project_id")))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_project_id)
            .filter(|id| !existing.iter().any(|e| e.project_id == *id));
        let new_id = requested_id
            .unwrap_or_else(|| generate_unique_saved_project_id(clean_title, &existing));
        let cloned_code = req
            .code
            .as_deref()
            .or(req.source.as_deref())
            .map_or_else(|| self.core.state().code_text.clone(), String::from);
        let cloned_bpm = self.core.state().transport.bpm;
        let cloned_bank = self.sample_bank.clone();
        let cloned_blobs = self.sample_wav_blobs.clone();
        let cloned_cas_index: alloc::vec::Vec<(
            alloc::string::String,
            crate::opfs_store::SampleCasIndexEntry,
        )> = self
            .opfs
            .active_sample_cas_index()
            .map_or_else(alloc::vec::Vec::new, |idx| {
                idx.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            });
        self.bind_fresh_project_scope(&new_id);
        self.core.state_mut().transport.bpm = cloned_bpm;
        self.sample_bank = cloned_bank;
        self.bump_sample_bank_generation();
        self.sample_wav_blobs = cloned_blobs;
        for (logical_path, entry) in &cloned_cas_index {
            self.opfs
                .record_sample_cas_index(logical_path, entry.clone());
            let opfs_blob_name = alloc::format!("samples/{logical_path}");
            if let Err(err) = self
                .opfs
                .save_named_cas_alias(&opfs_blob_name, &entry.sha256)
            {
                tracing::warn!(
                    "save_project_as OPFS CAS alias warning for '{logical_path}': {err}"
                );
            }
        }
        let (_, mutated) = self.apply_mutated_code_verbatim(cloned_code);
        self.rebaseline_active_project_history();
        tracing::debug!(mutated, project_id = %new_id, "duplicated project for save_project_as");
        if !self.sample_wav_blobs.is_empty() || !cloned_cas_index.is_empty() {
            self.persist_samples_manifest_to_stores();
            self.samples_manifest_dirty = true;
        }
        self.persist_current_project_logged("save_project_as_next");
        let saved = self.upsert_active_project_catalog(Some(clean_title));
        (
            self.build_project_manager_response("project_saved_as", Some(saved), None),
            true,
        )
    }

    pub(super) fn execute_rename_project_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let raw_title = req
            .new_name
            .as_deref()
            .or(req.label.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "title")))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(clean_title) = raw_title else {
            return (
                crate::wasm_dtos::error_response_val("rename_project requires a non-empty title"),
                false,
            );
        };
        let target_id = req
            .target_id
            .as_deref()
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "project_id")))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| self.project_id.clone(), normalize_project_id);
        let updated = if target_id == self.project_id {
            self.upsert_active_project_catalog(Some(clean_title))
        } else {
            let mut entries = self.load_saved_project_catalog();
            let Some(slot) = entries.iter_mut().find(|e| e.project_id == target_id) else {
                return (
                    crate::wasm_dtos::error_response_val(format!(
                        "Project '{target_id}' was not found"
                    )),
                    false,
                );
            };
            slot.title = String::from(clean_title);
            slot.updated_at_ms = now_epoch_ms();
            let cloned = slot.clone();
            self.save_saved_project_catalog(&entries);
            cloned
        };
        (
            self.build_project_manager_response("project_renamed", Some(updated), None),
            true,
        )
    }

    pub(super) fn execute_delete_project_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let raw_id = req
            .target_id
            .as_deref()
            .or(req.session_hash.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "project_id")))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(target) = raw_id else {
            return (
                crate::wasm_dtos::error_response_val("delete_project requires project_id"),
                false,
            );
        };
        let target_id = normalize_project_id(target);
        let mut entries = self.load_saved_project_catalog();
        entries.retain(|e| e.project_id != target_id);
        let snap_key = format!("project:{target_id}:snapshot");
        let samples_key = format!("{target_id}/samples_manifest");
        let jj_key = format!("project:{target_id}:jj_repo");
        for key in [&snap_key, &samples_key, &jj_key] {
            if self.idb.delete(key).is_none() {
                tracing::debug!(storage_key = %key, "no IDB record existed for deleted project");
            }
        }
        self.opfs.delete_project_data(&target_id);
        self.save_saved_project_catalog(&entries);
        let active = if self.project_id == target_id {
            self.sample_bank.clear();
            self.bump_sample_bank_generation();
            self.sample_wav_blobs.clear();
            if let Some(next_proj) = entries.first().cloned() {
                self.bind_fresh_project_scope(&next_proj.project_id);
                self.hydrate_current_project_from_stores();
                self.sync_audio_worklet_after_project_switch();
                self.upsert_active_project_catalog(Some(&next_proj.title))
            } else {
                self.create_project_record_inner(Some("Untitled Project"), None)
            }
        } else {
            self.upsert_active_project_catalog(None)
        };
        (
            self.build_project_manager_response("project_deleted", Some(active), Some(&target_id)),
            true,
        )
    }

    pub(super) fn execute_import_tona_file_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let source_code = req
            .code
            .as_deref()
            .or(req.source.as_deref())
            .or(req.content.as_deref())
            .unwrap_or("");
        if source_code.trim().is_empty() {
            return (
                crate::wasm_dtos::error_response_val("Imported .tona file cannot be empty"),
                false,
            );
        }
        let file_name = req
            .file_path
            .as_deref()
            .or(req.new_name.as_deref())
            .or(req.label.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "file_name")))
            .unwrap_or("imported.tona");
        let open_as_new = req
            .open_as_new_project
            .or_else(|| {
                req.event
                    .as_ref()
                    .and_then(|e| ev_bool(e, "open_as_new_project"))
            })
            .unwrap_or(DEFAULT_OPEN_AS_NEW_PROJECT);
        let derived_title = derive_project_title_from_vs_filename(file_name);
        let active = if open_as_new {
            self.archive_outgoing_project("import_tona_prev");
            self.create_project_record_inner(Some(&derived_title), Some(source_code))
        } else {
            let (_, mutated) = self.apply_mutated_code_verbatim(String::from(source_code));
            self.rebaseline_active_project_history();
            tracing::debug!(mutated, file_name = %file_name, "loaded .tona into active project");
            self.persist_current_project_logged("import_tona_current");
            self.upsert_active_project_catalog(None)
        };
        (
            self.build_project_manager_response("tona_imported", Some(active), None),
            true,
        )
    }
}
