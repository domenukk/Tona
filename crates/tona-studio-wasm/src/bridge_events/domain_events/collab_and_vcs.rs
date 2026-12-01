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
mod tests {
    use crate::worker::WasmStudioWorker;

    #[test]
    fn test_m39_10_wasm_hover_definition_and_client_ot_rebase_events() {
        let mut worker = WasmStudioWorker::new();
        let script = "bpm: 128\nlead = PolySynth(cutoff: 1200hz)\n\n#drop 4bars {\n    lead [C4 Eb4 G4]\n}\n\nsong {\n    #drop x2\n}\n";
        let load_resp = worker.execute_bridge_command_json(
            &serde_json::json!({ "cmd": "load_script", "code": script }).to_string(),
            "m39_10_test",
        );
        assert!(load_resp.contains("document_updated"));

        // 1. get_hover_info on `cutoff`
        let cutoff_col = script
            .lines()
            .nth(1)
            .expect("line 2")
            .find("cutoff")
            .expect("cutoff");
        let hover_raw = worker.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "get_hover_info",
                    "line": 2,
                    "column": cutoff_col + 2
                }
            })
            .to_string(),
            "m39_10_test",
        );
        let hover_val: serde_json::Value = serde_json::from_str(&hover_raw).expect("hover json");
        assert_eq!(hover_val["status"], "hover_info");
        assert_eq!(hover_val["found"], true);
        assert!(
            hover_val["contents"]
                .as_str()
                .is_some_and(|c| c.contains("Range:"))
        );

        // 2. get_definition_span on `#drop`
        let def_raw = worker.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "get_definition_span",
                    "symbol": "#drop"
                }
            })
            .to_string(),
            "m39_10_test",
        );
        let def_val: serde_json::Value = serde_json::from_str(&def_raw).expect("def json");
        assert_eq!(def_val["status"], "definition_span");
        assert_eq!(def_val["found"], true);
        assert_eq!(def_val["definition"]["line"], 4);

        // 3. rebase_client_pending_edits against remote prepend
        let base = "bpm: 120\nlead = Saw()\n";
        let saw_pos = base.find("Saw").expect("Saw pos");
        let remote_prefix = "// peer\n";
        let rebase_raw = worker.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "rebase_client_pending_edits",
                    "remote_source": format!("{remote_prefix}{base}"),
                    "relative_path": "main.tona",
                    "remote_revision": 2,
                    "remote_author_peer_id": "peer_b",
                    "local_peer_id": "peer_a",
                    "remote_start_byte": 0,
                    "remote_end_byte": 0,
                    "remote_replacement_len": remote_prefix.len(),
                    "local_cursor_byte": saw_pos + 3,
                    "pending_edits": [{
                        "op_id": "local_1",
                        "relative_path": "main.tona",
                        "base_revision": 1,
                        "start_byte": saw_pos,
                        "end_byte": saw_pos + 3,
                        "replacement_text": "PolySynth"
                    }]
                }
            })
            .to_string(),
            "m39_10_test",
        );
        let rebase_val: serde_json::Value = serde_json::from_str(&rebase_raw).expect("rebase json");
        assert_eq!(rebase_val["status"], "rebased_client_edits");
        assert_eq!(
            rebase_val["outcome"]["composed_source"],
            "// peer\nbpm: 120\nlead = PolySynth()\n"
        );
        assert_eq!(
            rebase_val["outcome"]["rebased_cursor_byte"],
            saw_pos + 3 + remote_prefix.len()
        );
    }

    #[test]
    fn test_m40_2_wasm_consolidate_freeze_unfreeze_diamond_ot_and_rev1_baseline_undo() {
        use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};

        let call = |w: &mut WasmStudioWorker, proj: &str, body: serde_json::Value| {
            let raw = w.execute_bridge_command_json(&body.to_string(), proj);
            serde_json::from_str::<serde_json::Value>(&raw).expect("valid JSON response")
        };

        // 1. Web WASM `load_script(revision: 1) -> edit -> undo -> undo -> redo -> undo`
        let mut undo_w = WasmStudioWorker::new();
        let starter = "bpm: 124\nkick = Drum(#kick)\nsnare = Drum(#snare)\nhat = Drum(#hihat)\nbass = Saw()\nlead = Saw()\npad = Sine()\n#m 2bars {\n    kick [x _ x _]\n}\n";
        let l0 = call(
            &mut undo_w,
            "m40_2_rev1",
            serde_json::json!({"cmd": "load_script", "code": starter, "revision": 1}),
        );
        assert_eq!(l0["revision"], 1);
        assert!(!undo_w.core.can_undo());
        assert_eq!(
            tonalang::lens::extract_document_lens(&undo_w.core.state().code_text)
                .instruments
                .len(),
            6
        );

        let edited = call(
            &mut undo_w,
            "m40_2_rev1",
            serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {"event_kind": "duplicate_track", "track_id": "lead"}
            }),
        );
        assert_eq!(
            tonalang::lens::extract_document_lens(edited["code"].as_str().expect("code"))
                .instruments
                .len(),
            7
        );
        assert!(undo_w.core.can_undo());

        // 1st undo restores exact 6-track baseline; 2nd undo stops at 6 tracks; redo restores 7!
        let u1 = call(
            &mut undo_w,
            "m40_2_rev1",
            serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "undo"}}),
        );
        assert_eq!(
            tonalang::lens::extract_document_lens(u1["code"].as_str().expect("u1"))
                .instruments
                .len(),
            6
        );
        assert!(!undo_w.core.can_undo() && undo_w.core.can_redo());

        let u2 = call(
            &mut undo_w,
            "m40_2_rev1",
            serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "undo"}}),
        );
        assert_eq!(
            tonalang::lens::extract_document_lens(u2["code"].as_str().expect("u2"))
                .instruments
                .len(),
            6
        );
        assert!(undo_w.core.can_redo());

        let redo = call(
            &mut undo_w,
            "m40_2_rev1",
            serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "jj_redo"}}),
        );
        assert_eq!(
            tonalang::lens::extract_document_lens(redo["code"].as_str().expect("redo"))
                .instruments
                .len(),
            7
        );
        let u3 = call(
            &mut undo_w,
            "m40_2_rev1",
            serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "undo"}}),
        );
        assert_eq!(
            tonalang::lens::extract_document_lens(u3["code"].as_str().expect("u3"))
                .instruments
                .len(),
            6
        );

        // 2. Web WASM `consolidate_selection` & `consolidate_clips` render 32f WAV into CAS + bank!
        let mut cons_w = WasmStudioWorker::for_project("m40_2_cons");
        let sr = 48_000_u32;
        let spb = 24_000_usize;
        let (wav_a, _) = encode_wav_bytes(
            &vec![0.5_f32; 2 * spb * 2],
            2,
            sr,
            WavEncodingFormat::Float32,
        );
        let (wav_b, _) = encode_wav_bytes(
            &vec![0.25_f32; 2 * spb * 2],
            2,
            sr,
            WavEncodingFormat::Float32,
        );
        cons_w
            .register_sample_wav_bytes("samples/wa.wav", &wav_a, true)
            .expect("reg wa");
        cons_w
            .register_sample_wav_bytes("samples/wb.wav", &wav_b, true)
            .expect("reg wb");
        assert_eq!(cons_w.opfs.take_pending_cas_blobs().len(), 2);

        let audio_src = "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/wa.wav\" dur: 1beat fade_out: 0.25beats name: \"a\"\n    vox 1.3 \"samples/wb.wav\" dur: 1beat fade_in: 0.25beats name: \"b\"\n}\n";
        call(
            &mut cons_w,
            "m40_2_cons",
            serde_json::json!({"cmd": "load_script", "code": audio_src}),
        );
        let c_resp = call(
            &mut cons_w,
            "m40_2_cons",
            serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {"event_kind": "consolidate_selection", "track_id": "vox", "clip_ids": ["a", "b"]}
            }),
        );
        assert_ne!(c_resp["status"], "error", "{c_resp}");
        let cons_path = "audio/consolidated/vox_0b_3b.wav";
        assert!(c_resp["code"].as_str().expect("c").contains(cons_path));
        assert!(cons_w.sample_bank.contains_key(cons_path));
        let cons_entry = cons_w
            .opfs
            .active_sample_cas_index()
            .and_then(|idx| idx.get(cons_path))
            .cloned()
            .expect("consolidated WAV indexed in OPFS CAS");
        let drained = cons_w.opfs.take_pending_cas_blobs();
        assert!(
            drained
                .iter()
                .any(|(sha, bytes)| sha == &cons_entry.sha256 && bytes.starts_with(b"RIFF")),
            "Consolidated 32f WAV must drain to durable binary CAS"
        );

        // 3. Web WASM `freeze_track` (32f CAS + missing-sample rollback) & `unfreeze_track` (purge!)
        let mut frz_w = WasmStudioWorker::new();
        let bad_src = "bpm: 120\nvox = Sample(\"missing_wasm.wav\")\n#a 1bar {\n    vox [C4]\n}\n";
        call(
            &mut frz_w,
            "m40_2_frz_bad",
            serde_json::json!({"cmd": "load_script", "code": bad_src}),
        );
        let before_bad = frz_w.core.state().code_text.clone();
        let bad_frz = call(
            &mut frz_w,
            "m40_2_frz_bad",
            serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "freeze_track", "track_id": "vox"}}),
        );
        assert_eq!(bad_frz["status"], "error");
        assert_eq!(frz_w.core.state().code_text, before_bad);
        assert!(frz_w.sample_wav_blobs.is_empty());

        let mut ok_frz_w = WasmStudioWorker::new();
        let frz_song = "bpm: 120\nlead = Saw(cutoff: 1600hz).reverb(decay: 0.85, mix: 0.4)\n#v 2bars {\n    lead [C4 E4 G4 B4]\n}\nsong {\n    #v x2\n}\n";
        call(
            &mut ok_frz_w,
            "m40_2_frz_ok",
            serde_json::json!({"cmd": "load_script", "code": frz_song}),
        );
        let f_resp = call(
            &mut ok_frz_w,
            "m40_2_frz_ok",
            serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "freeze_track", "track_id": "lead"}}),
        );
        assert_ne!(f_resp["status"], "error", "{f_resp}");
        let frz_path = "audio/freeze/lead.wav";
        let f_code = f_resp["code"].as_str().expect("frozen code");
        assert!(f_code.contains("dur: 6bars") && f_code.contains("warp: #off"));
        assert!(ok_frz_w.sample_bank.contains_key(frz_path));
        assert!(ok_frz_w.sample_wav_blobs.contains_key(frz_path));
        let frz_sha = ok_frz_w
            .opfs
            .active_sample_cas_index()
            .and_then(|idx| idx.get(frz_path))
            .expect("frozen CAS entry")
            .sha256
            .clone();
        assert!(ok_frz_w.opfs.has_cas_blob(&frz_sha) && ok_frz_w.idb.has_binary_blob(&frz_sha));

        let uf_resp = call(
            &mut ok_frz_w,
            "m40_2_frz_ok",
            serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "unfreeze_track", "track_id": "lead"}}),
        );
        assert_eq!(uf_resp["retired_wav_path"], frz_path);
        assert_eq!(uf_resp["code"], frz_song);
        assert!(!ok_frz_w.sample_bank.contains_key(frz_path));
        assert!(!ok_frz_w.sample_bank.contains_key("audio/freeze/lead"));
        assert!(
            ok_frz_w.sample_bank.is_empty(),
            "Synth unfreeze leaked aliases: {:?}",
            ok_frz_w.sample_bank.keys().collect::<Vec<_>>()
        );
        assert!(!ok_frz_w.sample_wav_blobs.contains_key(frz_path));
        assert!(
            ok_frz_w
                .opfs
                .active_sample_cas_index()
                .is_none_or(|idx| !idx.contains_key(frz_path))
        );
        assert!(!ok_frz_w.opfs.has_cas_blob(&frz_sha) && !ok_frz_w.idb.has_binary_blob(&frz_sha));
        assert!(
            ok_frz_w.opfs.take_pending_cas_hashes().is_empty(),
            "Unfreeze CAS eviction must purge unreferenced pending_cas_hashes"
        );

        // 3b. Freeze + unfreeze `vox = Sample("samples/vox.wav")` preserves user sample aliases!
        let mut vox_frz_w = WasmStudioWorker::for_project("m40_2_frz_vox");
        let orig_vox_pcm: Vec<f32> = (0..4800)
            .map(|i| ((i as f32) * core::f32::consts::TAU * 330.0 / (sr as f32)).sin() * 0.42)
            .collect();
        let (vox_wav, vox_sha) = encode_wav_bytes(&orig_vox_pcm, 1, sr, WavEncodingFormat::Float32);
        vox_frz_w
            .register_sample_wav_bytes("samples/vox.wav", &vox_wav, true)
            .expect("reg vox");
        assert_eq!(vox_frz_w.sample_bank["samples/vox.wav"].data, orig_vox_pcm);
        assert_eq!(vox_frz_w.sample_bank["vox.wav"].data, orig_vox_pcm);
        let vox_song = "bpm: 120\nvox = Sample(\"samples/vox.wav\").lpf(cutoff: 900hz)\n#a 1bar {\n    vox [C4 _ C4 _]\n}\nsong {\n    #a\n}\n";
        call(
            &mut vox_frz_w,
            "m40_2_frz_vox",
            serde_json::json!({"cmd": "load_script", "code": vox_song}),
        );
        for custom in [serde_json::Value::Null, serde_json::json!("custom/vox.wav")] {
            let retired = custom.as_str().unwrap_or("audio/freeze/vox.wav");
            let retired_stem = retired.strip_suffix(".wav").expect("wav");
            let vf = call(
                &mut vox_frz_w,
                "m40_2_frz_vox",
                serde_json::json!({
                    "cmd": "dispatch_studio_event",
                    "event": {"event_kind": "freeze_track", "track_id": "vox", "freeze_wav_path": custom}
                }),
            );
            assert_ne!(vf["status"], "error", "{vf}");
            assert!(vox_frz_w.sample_bank.contains_key(retired));
            if retired.starts_with("audio/freeze/") {
                assert_eq!(vox_frz_w.sample_bank["samples/vox.wav"].data, orig_vox_pcm);
                assert_eq!(vox_frz_w.sample_bank["vox.wav"].data, orig_vox_pcm);
            }
            let vu = call(
                &mut vox_frz_w,
                "m40_2_frz_vox",
                serde_json::json!({
                    "cmd": "dispatch_studio_event",
                    "event": {"event_kind": "unfreeze_track", "track_id": "vox"}
                }),
            );
            assert_eq!(vu["retired_wav_path"], retired);
            assert!(!vox_frz_w.sample_bank.contains_key(retired));
            assert!(!vox_frz_w.sample_bank.contains_key(retired_stem));
            assert_eq!(vox_frz_w.sample_bank["samples/vox.wav"].data, orig_vox_pcm);
            assert_eq!(vox_frz_w.sample_bank["vox.wav"].data, orig_vox_pcm);
            assert_eq!(vox_frz_w.sample_bank["vox"].data, orig_vox_pcm);
        }
        assert_eq!(vox_frz_w.opfs.take_pending_cas_hashes(), vec![vox_sha]);

        // 3c. Surgical `consolidate_clips` honors preferences sample_rate + hydrated WAV blobs!
        let mut surg_w = WasmStudioWorker::for_project("m40_2_surg_cons");
        surg_w.core.state_mut().preferences.device.sample_rate = 44_100;
        let (sa, _) = encode_wav_bytes(
            &vec![0.4_f32; 44_100],
            2,
            44_100,
            WavEncodingFormat::Float32,
        );
        let (sb, _) = encode_wav_bytes(
            &vec![0.2_f32; 44_100],
            2,
            44_100,
            WavEncodingFormat::Float32,
        );
        surg_w.sample_wav_blobs.insert("samples/sa.wav".into(), sa);
        surg_w.sample_wav_blobs.insert("samples/sb.wav".into(), sb);
        call(
            &mut surg_w,
            "m40_2_surg_cons",
            serde_json::json!({
                "cmd": "load_script",
                "code": "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/sa.wav\" dur: 1beat name: \"a\"\n    vox 1.3 \"samples/sb.wav\" dur: 1beat name: \"b\"\n}\n"
            }),
        );
        let sc = call(
            &mut surg_w,
            "m40_2_surg_cons",
            serde_json::json!({"cmd": "consolidate_clips", "track_id": "vox", "clip_ids": ["a", "b"]}),
        );
        assert_ne!(sc["status"], "error", "{sc}");
        assert_eq!(
            surg_w.sample_bank["audio/consolidated/vox_0b_3b.wav"].sample_rate as u32,
            44_100
        );

        // 4. Web WASM `rebase_client_pending_edits`: `remote_op_id` + chained +3/-3 + insert+backspace!
        let ot_resp = call(
            &mut ok_frz_w,
            "m40_2_frz_ok",
            serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "rebase_client_pending_edits",
                    "remote_source": "aXYbcd",
                    "relative_path": "main.tona",
                    "remote_revision": 2,
                    "remote_author_peer_id": "alice",
                    "remote_op_id": "other_tab",
                    "local_peer_id": "alice",
                    "remote_start_byte": 1,
                    "remote_end_byte": 1,
                    "remote_replacement_len": 2,
                    "local_cursor_byte": 5,
                    "pending_edits": [
                        {"op_id": "op_ins", "start_byte": 1, "end_byte": 1, "replacement_text": "hello"},
                        {"op_id": "op_bs", "start_byte": 5, "end_byte": 6, "replacement_text": ""}
                    ]
                }
            }),
        );
        assert_eq!(ot_resp["outcome"]["acked_op_ids"], serde_json::json!([]));
        assert_eq!(ot_resp["outcome"]["composed_source"], "aXYhellbcd");
        let ot_ack = call(
            &mut ok_frz_w,
            "m40_2_frz_ok",
            serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "rebase_client_pending_edits",
                    "remote_source": "aXYhellobcd",
                    "relative_path": "main.tona",
                    "remote_revision": 3,
                    "remote_author_peer_id": "alice",
                    "remote_op_id": "op_ins",
                    "local_peer_id": "alice",
                    "remote_start_byte": 3,
                    "remote_end_byte": 3,
                    "remote_replacement_len": 5,
                    "local_cursor_byte": 7,
                    "pending_edits": ot_resp["outcome"]["rebased_pending_edits"]
                }
            }),
        );
        assert_eq!(
            ot_ack["outcome"]["acked_op_ids"],
            serde_json::json!(["op_ins"])
        );
        assert_eq!(ot_ack["outcome"]["composed_source"], "aXYhellbcd");

        // 4b. Web WASM 3 sequentially chained edits with +3 and -3 length deltas vs remote insert & delete
        let ot_chain = call(
            &mut ok_frz_w,
            "m40_2_frz_ok",
            serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "rebase_client_pending_edits",
                    "remote_source": "// r\nbpm: 120\nlead = SawOsc()\nbass = Sine()\n",
                    "relative_path": "main.tona",
                    "remote_revision": 4,
                    "remote_author_peer_id": "bob",
                    "remote_op_id": "bob_4",
                    "local_peer_id": "alice",
                    "remote_start_byte": 0,
                    "remote_end_byte": 0,
                    "remote_replacement_len": 5,
                    "local_cursor_byte": 40,
                    "pending_edits": [
                        {"op_id": "c0_p3", "start_byte": 5, "end_byte": 8, "replacement_text": "128.50"},
                        {"op_id": "c1_m3", "start_byte": 19, "end_byte": 25, "replacement_text": "Saw"},
                        {"op_id": "c2_p3", "start_byte": 32, "end_byte": 36, "replacement_text": "FmSynth"}
                    ]
                }
            }),
        );
        assert_eq!(
            ot_chain["outcome"]["composed_source"],
            "// r\nbpm: 128.50\nlead = Saw()\nbass = FmSynth()\n"
        );
    }
}
