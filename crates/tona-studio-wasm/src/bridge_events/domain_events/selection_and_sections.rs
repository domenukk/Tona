//! Single-pass multi-clip clipboard/deletion and arrangement section handlers for [`WasmStudioWorker`] (`M40.8`).

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use tonalang::lens::workspace::{BatchedClipMutationSpec, LensMeterMap, SongClipMutation};

use super::{
    consolidate_selected_clips_in_source,
    event_payloads::{ClipSelectionEvent, SectionManageEvent, StringOrScalar, parse_event_payload},
    resolve_first_or_named_track_ident, resolve_script_track_ident,
};
use crate::worker::WasmStudioWorker;

/// Pre-indexed `(owner_track_ident, start_beat)` lookup built from a single AST parse so multi-clip
/// `paste_selection`, `cut_selection`, and `delete_selection` run in $O(1)$ per clip (`M40.8`).
struct WasmClipOwnerIndex {
    by_clip_id_lower: BTreeMap<String, (String, f64)>,
}

impl WasmClipOwnerIndex {
    #[must_use]
    fn build_scoped(
        source: &str,
        lens: &tonalang::lens::TonaDocumentLens,
        scoped_ident: Option<&str>,
    ) -> Self {
        let mut by_clip_id_lower = BTreeMap::new();
        let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(source).max(0.25);
        let compile_res = tonalang::lens::compile_cached_arc(source);
        let fallback_prog;
        let prog = if let Some(ref ast) = compile_res.ast {
            ast
        } else {
            fallback_prog = tonalang::parser::parse_script_lenient(source);
            &fallback_prog
        };
        let maybe_sb = prog.body.iter().find_map(|s| match s {
            tonalang::types::ast::Statement::Song(b) => Some(b),
            _ => None,
        });
        if let Some(sb) = maybe_sb {
            let meter_map = LensMeterMap::from_rows(&sb.rows, bpb);
            for inst in &lens.instruments {
                if scoped_ident.is_some_and(|only| !inst.instrument_id.eq_ignore_ascii_case(only)) {
                    continue;
                }
                let tref = tonalang::lens::workspace::clip_resolution::SongTrackRef {
                    track_id: &inst.instrument_id,
                    ident: &inst.instrument_id,
                };
                for clip in
                    tonalang::lens::workspace::clip_resolution::resolve_song_track_clips_with_meter(
                        &sb.rows, tref, lens, &meter_map,
                    )
                {
                    by_clip_id_lower
                        .entry(clip.clip_id.to_ascii_lowercase())
                        .or_insert_with(|| (inst.instrument_id.clone(), clip.start_beat));
                }
            }
        }
        for sec in &lens.sections {
            let sec_low = sec.name.to_ascii_lowercase();
            for inst in &lens.instruments {
                if scoped_ident.is_some_and(|only| !inst.instrument_id.eq_ignore_ascii_case(only)) {
                    continue;
                }
                let cand = format!("{}_{sec_low}", inst.instrument_id.to_ascii_lowercase());
                by_clip_id_lower
                    .entry(cand)
                    .or_insert_with(|| (inst.instrument_id.clone(), sec.start_beat));
            }
        }
        Self { by_clip_id_lower }
    }

    #[must_use]
    fn resolve(
        &self,
        cid: &str,
        fallback_tid: Option<&str>,
        lens: &tonalang::lens::TonaDocumentLens,
        tracks: &[tona_studio_core::TrackState],
    ) -> Option<(String, f64)> {
        if let Some(found) = self.by_clip_id_lower.get(&cid.to_ascii_lowercase()) {
            return Some(found.clone());
        }
        fallback_tid
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| (resolve_script_track_ident(t, lens, tracks), 0.0))
    }
}

impl WasmStudioWorker {
    pub(super) fn handle_consolidate_selection_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let p: ClipSelectionEvent = parse_event_payload(ev, event_kind);
        let explicit_tid = p.track_id.as_deref().or(p.target_track_id.as_deref());
        if explicit_tid.is_some_and(|raw| raw.trim().is_empty()) {
            return (
                crate::wasm_dtos::error_response_val("Missing or empty track_id for consolidate"),
                false,
            );
        }

        let mut raw_pairs: Vec<(Option<String>, String)> = Vec::new();
        if let Some(items) = p.items {
            for item in items {
                let cid = item.clip_id.trim();
                if !cid.is_empty() {
                    raw_pairs.push((item.track_id, String::from(cid)));
                }
            }
        }
        if let Some(arr) = p.clip_ids {
            for item in arr {
                let cid = item.into_string();
                let clean = cid.trim();
                if !clean.is_empty()
                    && !raw_pairs
                        .iter()
                        .any(|(_, existing)| existing.eq_ignore_ascii_case(clean))
                {
                    raw_pairs.push((None, String::from(clean)));
                }
            }
        }
        if raw_pairs.is_empty()
            && let Some(cid) = p.clip_id.filter(|s| !s.trim().is_empty())
        {
            raw_pairs.push((None, cid));
        }

        let mut grouped_tracks: Vec<(String, Vec<String>)> = Vec::new();
        if !raw_pairs.is_empty() {
            let owner_index = WasmClipOwnerIndex::build_scoped(code, lens, None);
            for (item_tid, cid) in raw_pairs {
                let resolved_owner = item_tid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|t| resolve_script_track_ident(t, lens, &self.core.state().tracks))
                    .or_else(|| {
                        owner_index
                            .by_clip_id_lower
                            .get(&cid.to_ascii_lowercase())
                            .map(|(t, _)| t.clone())
                    })
                    .or_else(|| self.infer_track_name_for_clip_ids(core::slice::from_ref(&cid)))
                    .or_else(|| {
                        explicit_tid
                            .map(|t| resolve_script_track_ident(t, lens, &self.core.state().tracks))
                    });
                let Some(owner) = resolved_owner else {
                    continue;
                };
                if let Some((_, bucket)) = grouped_tracks
                    .iter_mut()
                    .find(|(existing, _)| existing.eq_ignore_ascii_case(&owner))
                {
                    if !bucket.iter().any(|c| c.eq_ignore_ascii_case(&cid)) {
                        bucket.push(cid);
                    }
                } else {
                    grouped_tracks.push((owner, alloc::vec![cid]));
                }
            }
        }

        if grouped_tracks.is_empty() {
            let Some(ident) =
                resolve_first_or_named_track_ident(explicit_tid, lens, &self.core.state().tracks)
            else {
                return (
                    crate::wasm_dtos::error_response_val(
                        "No target track available for consolidate",
                    ),
                    false,
                );
            };
            grouped_tracks.push((ident, Vec::new()));
        }

        let end_beat = p
            .end_beat
            .or_else(|| p.start_beat.zip(p.duration_beats).map(|(s, d)| s + d));
        let mut working_code = String::from(code);
        let mut pure_verbatim = true;

        for (step_idx, (ident, track_clip_ids)) in grouped_tracks.iter().enumerate() {
            let owned_lens;
            let active_lens = if step_idx == 0 {
                lens
            } else {
                owned_lens = tonalang::lens::extract_document_lens(&working_code);
                &owned_lens
            };
            match tonalang::lens::workspace::consolidate_track_clips_in_source(
                &working_code,
                ident,
                track_clip_ids,
                p.start_beat,
                end_beat,
                active_lens,
            ) {
                Ok(mutated) => {
                    working_code = mutated;
                }
                Err(midi_err) => {
                    pure_verbatim = false;
                    let raw_sr = self.core.state().preferences.device.sample_rate;
                    let sr = if raw_sr > 0 {
                        raw_sr.max(8_000)
                    } else {
                        48_000
                    };
                    let bank = self.hydrated_sample_bank_for_render(sr);
                    match tonalang::evaluator::consolidate_and_freeze::consolidate_audio_or_mixed_clips_with_samples(
                        &working_code,
                        ident,
                        track_clip_ids,
                        p.start_beat,
                        end_beat,
                        sr,
                        &bank,
                    ) {
                        Ok(rendered) => {
                            if let Err(reg_err) = self.register_sample_wav_bytes(
                                &rendered.wav_path,
                                &rendered.wav_bytes,
                                true,
                            ) {
                                return (crate::wasm_dtos::error_response_val(reg_err), false);
                            }
                            working_code = rendered.new_source;
                        }
                        Err(render_err) => {
                            if midi_err.contains("without rendering audio")
                                || render_err.contains("not found")
                            {
                                return (crate::wasm_dtos::error_response_val(render_err), false);
                            }
                            if let Some(mutated) = consolidate_selected_clips_in_source(
                                &working_code,
                                ident,
                                track_clip_ids,
                                p.start_beat,
                                p.end_beat,
                                p.duration_beats,
                                active_lens,
                            ) {
                                working_code = mutated;
                            } else {
                                return (crate::wasm_dtos::error_response_val(render_err), false);
                            }
                        }
                    }
                }
            }
        }

        if pure_verbatim {
            self.apply_ui_mutated_code_verbatim(working_code)
        } else {
            self.apply_mutated_code(working_code)
        }
    }

    pub(super) fn handle_multi_clip_selection_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let p: ClipSelectionEvent = parse_event_payload(ev, event_kind);
        let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(code).max(0.25);
        let is_paste = event_kind == "paste_selection";
        let tracks = &self.core.state().tracks;
        let mut working = String::from(code);
        let mut any_changed = false;

        if let Some(items) = p.items.filter(|arr| !arr.is_empty()) {
            let all_have_explicit_track = items.iter().all(|it| {
                it.track_id
                    .as_deref()
                    .or(p.track_id.as_deref())
                    .is_some_and(|t| !t.trim().is_empty())
            });
            let owner_index_opt = (!all_have_explicit_track)
                .then(|| WasmClipOwnerIndex::build_scoped(&working, lens, None));
            let mut specs = Vec::with_capacity(items.len());
            for item in items {
                if item.clip_id.trim().is_empty() {
                    continue;
                }
                let raw_tid = item.track_id.as_deref().or(p.track_id.as_deref());
                let owner_ident = if let Some(ref idx) = owner_index_opt {
                    let Some((resolved_owner, _)) =
                        idx.resolve(&item.clip_id, raw_tid, lens, tracks)
                    else {
                        continue;
                    };
                    resolved_owner
                } else {
                    let Some(tid) = raw_tid.map(str::trim).filter(|t| !t.is_empty()) else {
                        continue;
                    };
                    resolve_script_track_ident(tid, lens, tracks)
                };
                let mutation = if is_paste {
                    let dest = item
                        .target_track_id
                        .as_deref()
                        .or(p.target_track_id.as_deref())
                        .filter(|s| !s.trim().is_empty())
                        .map(|t| resolve_script_track_ident(t, lens, tracks));
                    let bar = item
                        .target_beat
                        .or(p.target_beat)
                        .map(|b| 1.0 + (b.max(0.0) / bpb));
                    SongClipMutation::Paste {
                        new_start_bar: bar,
                        target_track_id: dest,
                    }
                } else {
                    SongClipMutation::Delete
                };
                specs.push(BatchedClipMutationSpec::new(
                    owner_ident,
                    item.clip_id,
                    mutation,
                ));
            }
            match tonalang::lens::workspace::apply_batched_song_clip_mutations_to_source(
                &working, &specs, lens, true,
            ) {
                Ok(outcome) if outcome.applied_count > 0 => {
                    working = outcome.new_source;
                    any_changed = true;
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::debug!("batched {event_kind} items skipped: {err}");
                }
            }
        } else {
            let mut clip_ids: Vec<String> = match p.clip_ids {
                Some(arr) => arr.into_iter().map(StringOrScalar::into_string).collect(),
                None => Vec::new(),
            };
            if let Some(cid) = p.clip_id.filter(|s| !s.trim().is_empty())
                && !clip_ids.iter().any(|c| c.eq_ignore_ascii_case(&cid))
            {
                clip_ids.insert(0, cid);
            }
            if clip_ids.is_empty()
                && let Some(ident) = resolve_first_or_named_track_ident(
                    p.track_id.as_deref().or(p.target_track_id.as_deref()),
                    lens,
                    tracks,
                )
            {
                clip_ids.push(format!("{ident}_clip"));
            }

            let explicit_owner = p
                .track_id
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(|t| resolve_script_track_ident(t, lens, tracks));
            let specs: Vec<BatchedClipMutationSpec> = if !is_paste
                && let Some(ref owner) = explicit_owner
            {
                clip_ids
                    .iter()
                    .map(|cid| {
                        BatchedClipMutationSpec::new(
                            owner.clone(),
                            cid.clone(),
                            SongClipMutation::Delete,
                        )
                    })
                    .collect()
            } else {
                let mut owner_index =
                    WasmClipOwnerIndex::build_scoped(&working, lens, explicit_owner.as_deref());
                if explicit_owner.is_some()
                    && clip_ids.iter().any(|cid| {
                        !owner_index
                            .by_clip_id_lower
                            .contains_key(&cid.to_ascii_lowercase())
                    })
                {
                    owner_index = WasmClipOwnerIndex::build_scoped(&working, lens, None);
                }
                if is_paste {
                    let explicit_dest = p
                        .target_track_id
                        .as_deref()
                        .or(p.track_id.as_deref())
                        .filter(|s| !s.trim().is_empty())
                        .map(|t| resolve_script_track_ident(t, lens, tracks));
                    let mut plan: Vec<(String, String, f64)> = Vec::with_capacity(clip_ids.len());
                    for cid in &clip_ids {
                        if let Some((owner_ident, orig_start)) =
                            owner_index.resolve(cid, p.track_id.as_deref(), lens, tracks)
                        {
                            plan.push((cid.clone(), owner_ident, orig_start));
                        }
                    }
                    let min_start = plan
                        .iter()
                        .map(|(_, _, s)| *s)
                        .fold(f64::INFINITY, f64::min);
                    let safe_min = if min_start.is_finite() {
                        min_start
                    } else {
                        0.0
                    };
                    plan.into_iter()
                        .map(|(cid, owner_ident, orig_start)| {
                            let new_start_bar = p.target_beat.map(|base_b| {
                                let beat = base_b.max(0.0) + (orig_start - safe_min).max(0.0);
                                1.0 + (beat / bpb)
                            });
                            BatchedClipMutationSpec::new(
                                owner_ident,
                                cid,
                                SongClipMutation::Paste {
                                    new_start_bar,
                                    target_track_id: explicit_dest.clone(),
                                },
                            )
                        })
                        .collect()
                } else {
                    let mut delete_specs = Vec::with_capacity(clip_ids.len());
                    for cid in &clip_ids {
                        if let Some((owner_ident, _)) =
                            owner_index.resolve(cid, p.track_id.as_deref(), lens, tracks)
                        {
                            delete_specs.push(BatchedClipMutationSpec::new(
                                owner_ident,
                                cid.clone(),
                                SongClipMutation::Delete,
                            ));
                        }
                    }
                    delete_specs
                }
            };
            match tonalang::lens::workspace::apply_batched_song_clip_mutations_to_source(
                &working, &specs, lens, true,
            ) {
                Ok(outcome) if outcome.applied_count > 0 => {
                    working = outcome.new_source;
                    any_changed = true;
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::debug!("batched {event_kind} skipped: {err}");
                }
            }
        }

        if any_changed {
            self.apply_ui_mutated_code_verbatim(working)
        } else {
            self.build_document_updated_response(false)
        }
    }

    pub(super) fn handle_section_domain_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let p: SectionManageEvent = parse_event_payload(ev, event_kind);
        let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(code).max(0.25);
        let res = match event_kind {
            "add_section" => {
                let name = p
                    .name
                    .as_deref()
                    .or(p.section_name.as_deref())
                    .or(p.new_name.as_deref())
                    .unwrap_or("section");
                let bars = p
                    .length_bars
                    .or_else(|| p.duration_beats.map(|b| (b / bpb).max(0.25)))
                    .unwrap_or(4.0);
                tonalang::lens::add_section_in_script(code, name, bars)
            }
            "rename_section" => {
                let query = p
                    .old_name
                    .or(p.section_name)
                    .or_else(|| p.section_idx.map(|i| format!("{i}")))
                    .unwrap_or_else(|| String::from("0"));
                let new_name = p
                    .new_name
                    .or(p.name)
                    .unwrap_or_else(|| String::from("section"));
                tonalang::lens::rename_section_in_script(code, &query, &new_name)
            }
            "delete_section" => {
                let query = p
                    .section_name
                    .or(p.name)
                    .or_else(|| p.section_idx.map(|i| format!("{i}")))
                    .unwrap_or_else(|| String::from("0"));
                tonalang::lens::delete_section_in_script(code, &query)
            }
            "resize_section" => {
                let idx = p
                    .section_idx
                    .or_else(|| {
                        let name = p.section_name.as_deref()?.trim().trim_start_matches('#');
                        lens.sections
                            .iter()
                            .position(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(name))
                    })
                    .unwrap_or(super::super::DEFAULT_INDEX);
                let beats = p
                    .duration_beats
                    .or_else(|| p.length_bars.map(|bars| bars * bpb))
                    .unwrap_or(4.0 * bpb);
                tonalang::lens::resize_section_beats(code, idx, beats)
            }
            "duplicate_section" => {
                let idx = p
                    .section_idx
                    .or_else(|| {
                        let name = p.section_name.as_deref()?.trim().trim_start_matches('#');
                        lens.sections
                            .iter()
                            .position(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(name))
                    })
                    .unwrap_or(super::super::DEFAULT_INDEX);
                let default_copy = lens.sections.get(idx).map_or_else(
                    || String::from("section_copy"),
                    |s| format!("{}_copy", s.name),
                );
                let new_name = p.new_name.as_deref().unwrap_or(&default_copy);
                tonalang::lens::duplicate_section(code, idx, new_name)
            }
            _ => tonalang::lens::reorder_sections(
                code,
                p.from_idx.unwrap_or(super::super::DEFAULT_INDEX),
                p.to_idx.unwrap_or(super::super::DEFAULT_INDEX),
            ),
        };
        self.apply_surgical_result(res)
    }
}
