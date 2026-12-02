//! Version history, workspace file edits, agent patches, track lifecycle, IDE hover/definition,
//! client OT rebasing, and bounce handlers.

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tonalang::evaluator::consolidate_and_freeze::client_ot::{
    ClientRebaseOutcome, IncomingRemoteEdit, PendingLocalEdit,
    rebase_pending_local_edits_with_op_id,
};

use super::{
    event_payloads::{
        BounceInPlaceEvent, CommitAgentMutationEvent, SpawnTrackFileEvent, TrackManageEvent,
        WorkspaceFileEditEvent, parse_event_payload,
    },
    resolve_first_or_named_track_ident,
};
use crate::{bridge_commands::BridgeCommandRequest, worker::WasmStudioWorker};

const DEFAULT_BYTE_OFFSET: usize = 0;

#[derive(Debug, Default, Deserialize)]
struct HoverOrDefinitionEvent {
    #[serde(default)]
    line: Option<usize>,
    #[serde(default)]
    column: Option<usize>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    symbol: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RebaseClientEditsEvent {
    #[serde(default)]
    remote_source: Option<String>,
    #[serde(default)]
    relative_path: Option<String>,
    #[serde(default)]
    remote_revision: Option<u64>,
    #[serde(default)]
    remote_author_peer_id: Option<String>,
    #[serde(default)]
    remote_op_id: Option<String>,
    #[serde(default)]
    local_peer_id: Option<String>,
    #[serde(default)]
    remote_start_byte: Option<usize>,
    #[serde(default)]
    remote_end_byte: Option<usize>,
    #[serde(default)]
    remote_replacement_len: Option<usize>,
    #[serde(default)]
    local_cursor_byte: Option<usize>,
    #[serde(default)]
    pending_edits: Vec<PendingLocalEdit>,
}

#[derive(Debug, Serialize)]
struct HoverInfoEventResponse {
    status: &'static str,
    found: bool,
    line: usize,
    column: usize,
    title: Option<String>,
    contents: String,
    detail: Option<String>,
}

#[derive(Debug, Serialize)]
struct DefinitionSpanEventResponse {
    status: &'static str,
    found: bool,
    definition: Option<tonalang::completion::DefinitionLocation>,
}

#[derive(Debug, Serialize)]
struct RebaseClientEditsEventResponse {
    status: &'static str,
    outcome: ClientRebaseOutcome,
}

fn delegate_wasm_client_ot_rebase(
    p: &RebaseClientEditsEvent,
    fallback_source: &str,
) -> ClientRebaseOutcome {
    let remote_source = p.remote_source.as_deref().unwrap_or(fallback_source);
    let relative_path = p
        .relative_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main.tona");
    let r_start = p.remote_start_byte.unwrap_or(DEFAULT_BYTE_OFFSET);
    let incoming = IncomingRemoteEdit {
        remote_source,
        relative_path,
        remote_revision: p.remote_revision.unwrap_or(1),
        author_peer_id: p.remote_author_peer_id.as_deref().unwrap_or("").trim(),
        local_peer_id: p.local_peer_id.as_deref().unwrap_or("").trim(),
        start_byte: r_start,
        end_byte: p.remote_end_byte.unwrap_or(r_start),
        replacement_len: p.remote_replacement_len.unwrap_or(DEFAULT_BYTE_OFFSET),
    };
    rebase_pending_local_edits_with_op_id(
        &incoming,
        p.remote_op_id.as_deref().unwrap_or("").trim(),
        p.local_cursor_byte.unwrap_or(DEFAULT_BYTE_OFFSET),
        &p.pending_edits,
    )
}

impl WasmStudioWorker {
    pub(crate) fn hydrated_sample_bank_for_render(
        &self,
        sample_rate: u32,
    ) -> alloc::collections::BTreeMap<String, tonalang::runtime::SampleBuffer> {
        let mut bank = self.sample_bank.clone();
        for (key, raw) in &self.sample_wav_blobs {
            if !bank.contains_key(key) {
                match crate::samples_sync::decode_pcm_or_wav_bytes(raw, sample_rate as f32) {
                    Ok((buf, _)) => {
                        bank.insert(key.clone(), buf);
                    }
                    Err(err) => {
                        tracing::debug!(sample = %key, error = %err, "Skip undecodable WAV blob");
                    }
                }
            }
        }
        bank
    }

    pub(super) fn purge_retired_sample_asset(&mut self, retired: &str) {
        let trimmed = retired.trim();
        if trimmed.is_empty() {
            return;
        }
        let low = trimmed.replace('\\', "/").to_ascii_lowercase();
        let base = low.rsplit('/').next().unwrap_or(&low);
        let stem = base.strip_suffix(".wav").unwrap_or(base);
        self.sample_bank.remove(retired);
        self.sample_bank.remove(trimmed);
        self.sample_bank.remove(low.as_str());
        if let Some(low_stem) = low.strip_suffix(".wav").filter(|s| !s.is_empty()) {
            self.sample_bank.remove(low_stem);
        }
        if !crate::samples_sync::is_internal_freeze_sample_path(&low) {
            for key in [
                base,
                stem,
                &format!("samples/{base}"),
                &format!("audio/rec/{base}"),
                &format!("audio/bounce/{base}"),
            ] {
                self.sample_bank.remove(key);
            }
        }
        self.sample_wav_blobs
            .retain(|k, _| !k.trim().replace('\\', "/").eq_ignore_ascii_case(&low));
        let mut retired_shas = Vec::new();
        let kept: Vec<_> = self
            .opfs
            .active_sample_cas_index()
            .map_or_else(Vec::new, |idx| {
                idx.iter()
                    .filter_map(|(k, e)| {
                        if k.trim().replace('\\', "/").eq_ignore_ascii_case(&low) {
                            retired_shas.push(e.sha256.clone());
                            None
                        } else {
                            Some((k.clone(), e.clone()))
                        }
                    })
                    .collect()
            });
        self.opfs.clear_active_sample_cas_index();
        for (k, e) in &kept {
            self.opfs.record_sample_cas_index(k, e.clone());
        }
        self.opfs.delete_named_blob(&format!("samples/{retired}"));
        if trimmed != retired {
            self.opfs.delete_named_blob(&format!("samples/{trimmed}"));
        }
        for sha in retired_shas {
            if !sha.is_empty()
                && !kept.iter().any(|(_, e)| e.sha256 == sha)
                && !self.opfs.is_cas_hash_referenced(&sha)
            {
                self.opfs.evict_cas_blob(&sha);
                self.idb.delete_binary_blob(&sha);
            }
        }
        self.repopulate_surviving_sample_aliases(&kept, base, stem);
        self.bump_sample_bank_generation();
        self.samples_manifest_dirty = true;
        self.persist_samples_manifest_to_stores();
    }

    fn repopulate_surviving_sample_aliases(
        &mut self,
        kept_cas: &[(String, crate::opfs_store::SampleCasIndexEntry)],
        retired_base: &str,
        retired_stem: &str,
    ) {
        let decode_sr = self.core.state().preferences.device.sample_rate.max(8_000) as f32;
        let decode_opt = |label: &str, bytes: &[u8]| {
            match crate::samples_sync::decode_pcm_or_wav_bytes(bytes, decode_sr) {
                Ok((buf, _)) => Some(buf),
                Err(err) => {
                    tracing::debug!(sample = %label, error = %err, "Skip undecodable surviving sample");
                    None
                }
            }
        };
        let mut surviving: Vec<(String, tonalang::runtime::SampleBuffer)> = Vec::new();
        let mut seen_low = alloc::collections::BTreeSet::new();
        for (path, entry) in kept_cas {
            let path_low = path.trim().replace('\\', "/").to_ascii_lowercase();
            let maybe_buf = self
                .sample_bank
                .get(path)
                .or_else(|| self.sample_bank.get(&path_low))
                .cloned()
                .or_else(|| {
                    self.sample_wav_blobs
                        .get(path)
                        .and_then(|raw| decode_opt(path, raw))
                })
                .or_else(|| {
                    self.opfs
                        .read_cas_blob_arc(&entry.sha256)
                        .and_then(|arc| decode_opt(path, &arc))
                });
            if let Some(buf) = maybe_buf {
                if !self.sample_wav_blobs.contains_key(path)
                    && let Some(arc) = self.opfs.read_cas_blob_arc(&entry.sha256)
                {
                    let sha_in_blobs = kept_cas.iter().any(|(p, e)| {
                        e.sha256 == entry.sha256 && self.sample_wav_blobs.contains_key(p)
                    });
                    if !sha_in_blobs {
                        self.sample_wav_blobs.insert(path.clone(), arc.to_vec());
                    }
                }
                seen_low.insert(path_low);
                surviving.push((path.clone(), buf));
            }
        }
        let extra_blobs: Vec<(String, Vec<u8>)> = self
            .sample_wav_blobs
            .iter()
            .filter(|(k, _)| !seen_low.contains(&k.trim().replace('\\', "/").to_ascii_lowercase()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (path, raw) in extra_blobs {
            let path_low = path.trim().replace('\\', "/").to_ascii_lowercase();
            let maybe_buf = self
                .sample_bank
                .get(&path)
                .or_else(|| self.sample_bank.get(&path_low))
                .cloned()
                .or_else(|| decode_opt(&path, &raw));
            if let Some(buf) = maybe_buf {
                surviving.push((path, buf));
            }
        }
        for (path, buf) in surviving {
            crate::samples_sync::insert_all_sample_aliases(&mut self.sample_bank, &path, &buf);
            if !crate::samples_sync::is_internal_freeze_sample_path(&path) {
                let p_low = path.trim().replace('\\', "/").to_ascii_lowercase();
                let p_base = p_low.rsplit('/').next().unwrap_or(&p_low);
                let p_stem = p_base.strip_suffix(".wav").unwrap_or(p_base);
                if p_base == retired_base || (!retired_stem.is_empty() && p_stem == retired_stem) {
                    self.forward_sample_buffer_to_audio_worklet(&path, &buf);
                }
            }
        }
    }

    pub(super) fn execute_collab_and_vcs_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
        req: &BridgeCommandRequest,
    ) -> Option<(serde_json::Value, bool)> {
        match event_kind {
            "jj_undo" | "undo" => Some(self.execute_undo_or_redo(false)),
            "redo" | "jj_redo" => Some(self.execute_undo_or_redo(true)),
            "retry_save" | "sync_outbox" | "save_project" => Some((
                crate::wasm_dtos::to_json_val(&crate::wasm_dtos::ProjectSavedDto {
                    status: "project_saved",
                    success: true,
                    code: String::from(code),
                    revision: self.core.state().revision.0,
                }),
                true,
            )),
            "reset_project_to_starter" => {
                self.core = tona_studio_core::StudioCore::new();
                self.bump_workspace_cache_epoch();
                let res = self.apply_mutated_code(String::from(tonalang::DEFAULT_INITIAL_SCRIPT));
                self.rebaseline_active_project_history();
                Some(res)
            }
            "apply_workspace_file_edit" => {
                let p: WorkspaceFileEditEvent = parse_event_payload(ev, event_kind);
                let relative_path = p
                    .relative_path
                    .as_deref()
                    .or(p.track_file.as_deref())
                    .unwrap_or("main.tona");
                let has_main_imports =
                    !tonalang::workspace::discover_tracks_from_main_imports(code).is_empty();
                if has_main_imports && relative_path != "main.tona" && p.start_byte.is_none() {
                    let content = p
                        .content
                        .as_deref()
                        .or(p.stem_source.as_deref())
                        .unwrap_or("");
                    let mut ws_files = self.collect_effective_workspace_files(Some(ev));
                    ws_files.insert(String::from(relative_path), String::from(content));
                    let recomposed =
                        tonalang::ffi_offline_render::recompose_workspace_source_for_export(
                            code, &ws_files,
                        );
                    let res = self.apply_mutated_code(recomposed);
                    self.core
                        .state_mut()
                        .workspace_files
                        .insert(String::from(relative_path), String::from(content));
                    self.sync_working_copy_to_jj_repo("Edit workspace track file");
                    return Some(res);
                }
                let base_code = if has_main_imports {
                    self.resolve_export_source_with_workspace_files(Some(code), Some(ev))
                } else {
                    String::from(code)
                };
                let edit_res = if let (Some(start), Some(end), Some(rep)) =
                    (p.start_byte, p.end_byte, p.replacement_text.as_deref())
                {
                    tonalang::lens::apply_workspace_byte_range_edit_to_source(
                        &base_code,
                        relative_path,
                        start as usize,
                        end as usize,
                        rep,
                    )
                } else {
                    let content = p
                        .content
                        .as_deref()
                        .or(p.stem_source.as_deref())
                        .unwrap_or("");
                    tonalang::lens::apply_workspace_file_edit_to_source(
                        &base_code,
                        relative_path,
                        content,
                    )
                };
                Some(match edit_res {
                    Ok((joined, _, _)) => self.apply_mutated_code(joined),
                    Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                })
            }
            "commit_agent_mutation" | "commit_agent_patch" => {
                let p: CommitAgentMutationEvent = parse_event_payload(ev, event_kind);
                if let Some(src) = p
                    .mutated_source
                    .or(p.code)
                    .or(p.new_source)
                    .or(p.proposed_code)
                    .filter(|s| !s.trim().is_empty())
                {
                    return Some(self.apply_mutated_code(src));
                }
                let norm = |v1: Option<f64>, v2: Option<f64>, def: f32| -> f32 {
                    let raw = v1.or(v2).map_or(def, |v| v as f32).clamp(0.0, 100.0);
                    if raw > 1.0 {
                        (raw / 100.0).clamp(0.0, 1.0)
                    } else {
                        raw
                    }
                };
                let mutation = tonalang::StyleMutation {
                    humanize_pct: norm(p.humanize_pct, p.humanize, 0.15),
                    harmonic_tension_pct: norm(p.harmonic_tension_pct, p.harmonic_tension, 0.30),
                    strum_ms: p.strum_ms.map_or(10.0, |v| (v as f32).clamp(0.0, 50.0)),
                    euclidean_density: p.euclidean_density.map_or(5, |v| (v as u32).clamp(1, 16)),
                    syncopation_pct: norm(p.syncopation_pct, p.syncopation, 0.25),
                };
                Some(
                    match tonalang::AgentBootstrapper::new().mutate_track_style(code, &mutation) {
                        Ok(mutated) => self.apply_mutated_code(mutated),
                        Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                    },
                )
            }
            "spawn_track_file" => {
                let p: SpawnTrackFileEvent = parse_event_payload(ev, event_kind);
                let file_path = p.file_path.as_deref().unwrap_or("tracks/05_synth.tona");
                let raw_name = p
                    .track_id
                    .as_deref()
                    .or(p.track_name.as_deref())
                    .unwrap_or(file_path);
                let var_name = raw_name
                    .trim()
                    .trim_start_matches("tracks/")
                    .trim_end_matches(".tona")
                    .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
                let resolved_var = if var_name.is_empty() {
                    "synth_1"
                } else {
                    var_name
                };
                if let Some(init_src) = p.initial_source.as_deref().filter(|s| !s.trim().is_empty())
                {
                    match tonalang::lens::apply_workspace_file_edit_to_source(
                        code, file_path, init_src,
                    ) {
                        Ok((merged, _, _)) if merged != code => {
                            return Some(self.apply_mutated_code(merged));
                        }
                        Ok(_) => {}
                        Err(err) => {
                            tracing::debug!(
                                "spawn_track_file workspace edit fallback for '{file_path}': {err}"
                            );
                        }
                    }
                }
                Some(
                    self.apply_surgical_result(tonalang::lens::spawn_instrument_in_script(
                        code,
                        resolved_var,
                        "PolySynth",
                    )),
                )
            }
            "bounce_in_place" | "bounce_clip_in_place" => {
                let p: BounceInPlaceEvent = parse_event_payload(ev, event_kind);
                let Some(ident) = resolve_first_or_named_track_ident(
                    p.track_id.as_deref().or(req.track_id.as_deref()),
                    lens,
                    &self.core.state().tracks,
                ) else {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "No target track available for bounce_in_place",
                        ),
                        false,
                    ));
                };
                let start_beat = p.start_beat.or(req.start_beat).unwrap_or(0.0).max(0.0);
                let dur = p
                    .duration_beats
                    .or_else(|| req.duration_beats.map(f64::from))
                    .unwrap_or(16.0)
                    .max(4.0);
                let bounce_params = tonalang::evaluator::BounceInPlaceParams {
                    track_id: ident.clone(),
                    start_beat,
                    duration_beats: dur,
                    sample_rate: 48_000,
                    bpm: lens.bpm.max(20.0),
                    ..tonalang::evaluator::BounceInPlaceParams::default()
                };
                Some(
                    match tonalang::evaluator::bounce_clip_in_place_with_samples(
                        code,
                        &bounce_params,
                        &self.sample_bank,
                    ) {
                        Ok(res) => {
                            if let Err(err) = self.register_sample_wav_bytes(
                                &res.clip_rel_path,
                                &res.wav_bytes,
                                true,
                            ) {
                                tracing::warn!(
                                    "bounce_in_place sample registration warning: {err}"
                                );
                            }
                            self.apply_mutated_code(res.updated_script)
                        }
                        Err(sample_bounce_err) => {
                            tracing::warn!(
                                error = %sample_bounce_err,
                                track_id = %ident,
                                "bounce_in_place failed; leaving source untouched"
                            );
                            (
                                crate::wasm_dtos::error_response_val(sample_bounce_err),
                                false,
                            )
                        }
                    },
                )
            }
            "delete_track" => {
                let p: TrackManageEvent = parse_event_payload(ev, event_kind);
                let raw_tid_opt = p
                    .track_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(ident) = resolve_first_or_named_track_ident(
                    raw_tid_opt,
                    lens,
                    &self.core.state().tracks,
                ) else {
                    return Some(self.build_document_updated_response(false));
                };
                let target = raw_tid_opt
                    .filter(|tid| code.contains(tid))
                    .unwrap_or(ident.as_str());
                let updated = tonalang::lens::workspace::delete_track_in_source(code, target);
                self.apply_formatted_full_code_intent(updated, "delete_track");
                self.core.state_mut().tracks.retain(|t| {
                    t.name.eq_ignore_ascii_case("master")
                        || (!t.name.eq_ignore_ascii_case(target)
                            && !t.name.eq_ignore_ascii_case(&ident))
                });
                self.sync_working_copy_to_jj_repo("Delete track");
                Some(self.build_document_updated_response(true))
            }
            "rename_track" => {
                let p: TrackManageEvent = parse_event_payload(ev, event_kind);
                let raw_tid_opt = p
                    .track_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(ident) = resolve_first_or_named_track_ident(
                    raw_tid_opt,
                    lens,
                    &self.core.state().tracks,
                ) else {
                    return Some(self.build_document_updated_response(false));
                };
                let default_renamed = format!("{ident}_renamed");
                let new_name = p
                    .new_name
                    .as_deref()
                    .or(p.name.as_deref())
                    .unwrap_or(&default_renamed);
                let target = raw_tid_opt
                    .filter(|tid| code.contains(tid))
                    .unwrap_or(ident.as_str());
                let slug = tonalang::lens::workspace::sanitize_track_ident(new_name);
                let prev_meta = self
                    .core
                    .state()
                    .tracks
                    .iter()
                    .find(|t| {
                        t.name.eq_ignore_ascii_case(target) || t.name.eq_ignore_ascii_case(&ident)
                    })
                    .map(|t| (t.id, t.soloed, t.armed));
                let updated =
                    tonalang::lens::workspace::rename_track_in_source(code, target, new_name);
                self.apply_formatted_full_code_intent(updated, "rename_track");
                if let Some((prev_id, prev_soloed, prev_armed)) = prev_meta
                    && let Some(t) = self
                        .core
                        .state_mut()
                        .tracks
                        .iter_mut()
                        .find(|t| t.name.eq_ignore_ascii_case(&slug))
                {
                    t.id = prev_id;
                    t.soloed = prev_soloed;
                    t.armed = prev_armed;
                } else {
                    for t in &mut self.core.state_mut().tracks {
                        if t.name.eq_ignore_ascii_case(target)
                            || t.name.eq_ignore_ascii_case(&ident)
                        {
                            t.name.clone_from(&slug);
                        }
                    }
                }
                self.sync_working_copy_to_jj_repo("Rename track");
                Some(self.build_document_updated_response(true))
            }
            "set_track_role_lock" => {
                let p: TrackManageEvent = parse_event_payload(ev, event_kind);
                let Some(ident) = resolve_first_or_named_track_ident(
                    p.track_id.as_deref(),
                    lens,
                    &self.core.state().tracks,
                ) else {
                    return Some(self.build_document_updated_response(false));
                };
                Some(self.apply_mutated_code(
                    tonalang::lens::workspace::set_track_role_lock_in_source(
                        code,
                        &ident,
                        p.role.as_deref().unwrap_or("anyone"),
                    ),
                ))
            }
            "get_hover_info" => {
                let p: HoverOrDefinitionEvent = parse_event_payload(ev, event_kind);
                let line = p.line.unwrap_or(1).max(1);
                let column = p.column.unwrap_or(1);
                let src = p.source.as_deref().unwrap_or(code);
                let hover = tonalang::completion::get_hover_info(src, line, column);
                let dto = match hover {
                    Some(info) => HoverInfoEventResponse {
                        status: "hover_info",
                        found: true,
                        line,
                        column,
                        title: info.title,
                        contents: info.contents,
                        detail: info.detail,
                    },
                    None => HoverInfoEventResponse {
                        status: "hover_info",
                        found: false,
                        line,
                        column,
                        title: None,
                        contents: String::new(),
                        detail: None,
                    },
                };
                Some((crate::wasm_dtos::to_json_val(&dto), false))
            }
            "get_definition_span" => {
                let p: HoverOrDefinitionEvent = parse_event_payload(ev, event_kind);
                let src = p.source.as_deref().unwrap_or(code);
                let def = if let Some(sym) = p.symbol.as_deref().filter(|s| !s.trim().is_empty()) {
                    tonalang::completion::find_definition_for_symbol(src, sym)
                } else {
                    let line = p.line.unwrap_or(1).max(1);
                    let column = p.column.unwrap_or(1);
                    tonalang::completion::find_definition_span(src, line, column)
                };
                let dto = DefinitionSpanEventResponse {
                    status: "definition_span",
                    found: def.is_some(),
                    definition: def,
                };
                Some((crate::wasm_dtos::to_json_val(&dto), false))
            }
            "rebase_client_pending_edits" => {
                let p: RebaseClientEditsEvent = parse_event_payload(ev, event_kind);
                let outcome = delegate_wasm_client_ot_rebase(&p, code);
                Some((
                    crate::wasm_dtos::to_json_val(&RebaseClientEditsEventResponse {
                        status: "rebased_client_edits",
                        outcome,
                    }),
                    false,
                ))
            }
            "diff_jj_commits" | "jj_diff" | "compute_jj_diff" => {
                self.execute_jj_vcs_action(event_kind, Some(ev), req)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
