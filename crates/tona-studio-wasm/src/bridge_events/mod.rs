//! Surgical `Tona` AST command executor and `StudioDomainEvent` dispatcher for `WasmStudioWorker`.

mod audio_timeline_and_cas;
mod domain_events;
mod export_import;
mod extended_actions;
mod fast_lens_json;
mod surgical_commands;

use alloc::{format, string::String, vec::Vec};

use tona_studio_core::TrackState;
use tonalang::lens::{DrumStepState, TonaDocumentLens, workspace::SongClipMutation};

use crate::worker::WasmStudioWorker;

const NOTE_NAMES_SHARP: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub(super) const DEFAULT_INDEX: usize = 0;
pub(super) const DEFAULT_SEMITONES: i32 = 0;
pub(super) const DEFAULT_ROTATION: i32 = 0;

pub(super) fn ev_str<'a>(ev: &'a serde_json::Value, k: &str) -> Option<&'a str> {
    ev.get(k).and_then(serde_json::Value::as_str)
}

pub(super) fn ev_f64(ev: &serde_json::Value, k: &str) -> Option<f64> {
    ev.get(k).and_then(serde_json::Value::as_f64)
}

pub(super) fn ev_bool(ev: &serde_json::Value, k: &str) -> Option<bool> {
    ev.get(k).and_then(serde_json::Value::as_bool)
}

/// Converts a MIDI pitch integer (`0..=127`) to a canonical `Tona` note name (e.g. `60` -> `"C4"`).
#[must_use]
pub fn midi_pitch_to_note_name(pitch: i32) -> String {
    let clamped = pitch.clamp(0, 127);
    let octave = (clamped / 12) - 1;
    let pc = (clamped % 12) as usize;
    format!("{}{octave}", NOTE_NAMES_SHARP[pc])
}

/// Parses a `DrumStepState` from a string representation sent by the UI.
#[must_use]
pub fn parse_drum_step_state(raw: Option<&str>) -> DrumStepState {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("off" | "none" | "." | "_") => DrumStepState::Off,
        Some("accent" | "x_upper") => DrumStepState::Accent,
        Some("ghost" | "o") => DrumStepState::Ghost,
        Some("roll2" | "x*2") => DrumStepState::Roll2,
        Some("roll4" | "x*4") => DrumStepState::Roll4,
        _ => {
            if raw.is_some_and(|s| s.trim() == "X") {
                DrumStepState::Accent
            } else {
                DrumStepState::Hit
            }
        }
    }
}

/// Resolves a UI `track_id` (such as `"01_drums"`, `"track_1"`, or `"kick"`) to its `.tona` track identifier.
#[must_use]
pub fn resolve_script_track_ident(
    track_id: &str,
    lens: &TonaDocumentLens,
    tracks: &[TrackState],
) -> String {
    let trimmed = track_id.trim();
    if trimmed.is_empty() {
        return String::from("master");
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        match trimmed.parse::<u32>() {
            Ok(num_id) => {
                if let Some(track) = tracks.iter().find(|t| t.id.0 == num_id) {
                    return track.name.clone();
                }
            }
            Err(err) => {
                tracing::debug!("resolve_script_track_ident u32 overflow '{trimmed}': {err}");
            }
        }
    }
    if let Some(track) = tracks.iter().find(|t| t.name.eq_ignore_ascii_case(trimmed)) {
        return track.name.clone();
    }
    if !trimmed.starts_with(|c: char| c.is_ascii_digit())
        && lens
            .instruments
            .iter()
            .any(|i| i.instrument_id.eq_ignore_ascii_case(trimmed))
    {
        return String::from(trimmed);
    }
    let stripped = trimmed
        .trim_start_matches("track_")
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_')
        .to_ascii_lowercase();
    let candidate = if stripped.is_empty() {
        String::from(trimmed)
    } else {
        stripped
    };
    if let Some(inst) = lens
        .instruments
        .iter()
        .find(|i| i.instrument_id.eq_ignore_ascii_case(&candidate))
    {
        return inst.instrument_id.clone();
    }
    candidate
}

pub(super) fn resolve_first_or_named_track_ident(
    raw_tid: Option<&str>,
    lens: &TonaDocumentLens,
    tracks: &[TrackState],
) -> Option<String> {
    if let Some(tid) = raw_tid.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(resolve_script_track_ident(tid, lens, tracks));
    }
    if let Some(first_inst) = lens.instruments.first() {
        return Some(first_inst.instrument_id.clone());
    }
    tracks
        .iter()
        .find(|t| !t.name.eq_ignore_ascii_case("master"))
        .map(|t| t.name.clone())
}

pub(super) fn consolidate_selected_clips_in_source(
    source: &str,
    ident: &str,
    clip_ids: &[String],
    explicit_start_beat: Option<f64>,
    explicit_end_beat: Option<f64>,
    explicit_duration_beats: Option<f64>,
    lens: &TonaDocumentLens,
) -> Option<String> {
    let compile_res = tonalang::lens::compile_cached(source);
    let maybe_song_block = compile_res.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|s| match s {
            tonalang::types::ast::Statement::Song(sb) => Some(sb.clone()),
            _ => None,
        })
    });
    let derived_clips =
        tonalang::ffi_clip_derivation::extract_clips_from_source_for_track_with_song_block(
            ident,
            source,
            lens,
            compile_res.graph.as_ref(),
            maybe_song_block.as_ref(),
        );
    let matched: Vec<_> = if clip_ids.is_empty() {
        derived_clips.iter().collect()
    } else {
        let by_id: Vec<_> = derived_clips
            .iter()
            .filter(|c| {
                clip_ids.iter().any(|req_id| {
                    let clean_req = req_id.trim();
                    !clean_req.is_empty()
                        && (c.clip_id.eq_ignore_ascii_case(clean_req)
                            || c.label.eq_ignore_ascii_case(clean_req))
                })
            })
            .collect();
        if by_id.is_empty() {
            derived_clips.iter().collect()
        } else {
            by_id
        }
    };

    let derived_min_start = matched
        .iter()
        .map(|c| (c.start_bar - 1.0).max(0.0) * 4.0)
        .fold(f64::INFINITY, f64::min);
    let derived_max_end = matched
        .iter()
        .map(|c| ((c.start_bar - 1.0).max(0.0) + c.length_bars) * 4.0)
        .fold(f64::NEG_INFINITY, f64::max);

    let min_start_beat = explicit_start_beat.unwrap_or_else(|| {
        if derived_min_start.is_finite() {
            derived_min_start
        } else {
            0.0
        }
    });
    let max_end_beat = explicit_end_beat
        .or_else(|| explicit_duration_beats.map(|d| min_start_beat + d.max(0.25)))
        .unwrap_or_else(|| {
            if derived_max_end.is_finite() && derived_max_end > min_start_beat {
                derived_max_end
            } else {
                min_start_beat + 16.0
            }
        });

    let primary_cid = clip_ids
        .first()
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| matched.first().map(|c| c.clip_id.as_str()))
        .unwrap_or("consolidated");

    let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(source).max(0.25);
    let new_start_bar = 1.0 + (min_start_beat.max(0.0) / bpb);
    let new_length_bars = ((max_end_beat - min_start_beat) / bpb).max(0.25);

    let mut specs = Vec::with_capacity(matched.len().max(1));
    specs.push(tonalang::lens::workspace::BatchedClipMutationSpec::new(
        ident,
        primary_cid,
        SongClipMutation::Trim {
            new_start_bar,
            new_length_bars,
        },
    ));
    if matched.len() > 1 {
        for extra in matched.iter().skip(1) {
            if !extra.clip_id.eq_ignore_ascii_case(primary_cid) {
                specs.push(tonalang::lens::workspace::BatchedClipMutationSpec::new(
                    ident,
                    extra.clip_id.clone(),
                    SongClipMutation::Delete,
                ));
            }
        }
    }
    match tonalang::lens::workspace::apply_batched_song_clip_mutations_to_source(
        source, &specs, lens, true,
    ) {
        Ok(outcome) if outcome.applied_count > 0 => Some(outcome.new_source),
        Ok(_) => None,
        Err(err) => {
            tracing::debug!("batched consolidate song clips on '{ident}' failed: {err}");
            None
        }
    }
}

pub(super) fn normalize_curve_tag(curve: &str) -> &str {
    match curve.trim().trim_start_matches('#') {
        "sCurve" | "s_curve" | "scurve" | "s-curve" | "smooth" | "sineLfo" | "sine" => "smooth",
        "linear" | "lin" => "lin",
        "exponential" | "exp" => "exp",
        "holdStep" | "hold" | "instant" | "step" => "step",
        other => other,
    }
}

impl WasmStudioWorker {
    #[must_use]
    pub(super) fn resolve_track_ident(&self, track_id: &str, lens: &TonaDocumentLens) -> String {
        if track_id.trim().is_empty() {
            return String::new();
        }
        resolve_script_track_ident(track_id, lens, &self.core.state().tracks)
    }

    pub(crate) fn apply_mutated_code_verbatim_state_only(&mut self, new_source: String) {
        if self.core.state().code_text == new_source {
            let prev_files = self.core.state().workspace_files();
            self.core.state_mut().bump_revision();
            let mut next_files = tonalang::lens::workspace_files_from_source(&new_source);
            tonalang::lens::preserve_workspace_companion_files(&prev_files, &mut next_files);
            let changed = tonalang::lens::diff_workspace_files(&prev_files, &next_files);
            if !changed.is_empty() {
                self.core.state_mut().workspace_rev =
                    self.core.state().workspace_rev.saturating_add(1);
            }
            self.core.state_mut().workspace_files = next_files;
            self.core.state_mut().last_changed_files = changed;
        } else {
            let prev_code = self.core.state().code_text.clone();
            let is_initial = !self.core.can_undo() && prev_code.trim().is_empty();
            if let Err(err) = self.core.apply_code_edit_state_only(new_source.clone()) {
                tracing::warn!("apply_mutated_code_verbatim unexpected error: {err}");
            } else if !is_initial {
                self.selective_undo
                    .record_local_edit(&prev_code, &new_source);
            }
        }
    }

    /// Applies an authoritative remote collaborative edit (`is_remote: true`) without polluting
    /// the local user's undo history and rebases pending selective undo spans across it (`P0-3`).
    pub(crate) fn apply_remote_code_sync_verbatim(
        &mut self,
        new_source: String,
    ) -> (serde_json::Value, bool) {
        let prev_code = self.core.state().code_text.clone();
        if prev_code == new_source {
            self.selective_undo
                .observe_remote_edit(&prev_code, &new_source);
            self.build_document_updated_response(false)
        } else {
            self.core.apply_remote_code_sync(new_source.clone());
            self.selective_undo
                .observe_remote_edit(&prev_code, &new_source);
            self.sync_working_copy_to_jj_repo("Sync remote edit");
            self.build_document_updated_response(true)
        }
    }

    pub(crate) fn apply_mutated_code_state_only(&mut self, new_source: String) {
        let formatted = tonalang::format_script(&new_source);
        let canonical_source =
            if formatted == new_source || tonalang::parse_script(&formatted).is_err() {
                new_source
            } else {
                formatted
            };
        self.apply_mutated_code_verbatim_state_only(canonical_source);
    }

    pub(crate) fn sync_saved_code_into_workspace(&mut self, code: &str) {
        if self.core.state().code_text == code {
            return;
        }
        let prev_files = self.core.state().workspace_files();
        let mut next_files = tonalang::lens::workspace_files_from_source(code);
        tonalang::lens::preserve_workspace_companion_files(&prev_files, &mut next_files);
        let changed = tonalang::lens::diff_workspace_files(&prev_files, &next_files);
        if !changed.is_empty() {
            self.core.state_mut().workspace_rev = self.core.state().workspace_rev.saturating_add(1);
        }
        self.core.state_mut().code_text = String::from(code);
        self.core.state_mut().workspace_files = next_files;
        self.core.state_mut().last_changed_files = changed;
        self.bump_workspace_cache_epoch();
    }

    fn count_effective_compile_errors(
        &self,
        source: &str,
        ws_snapshot: &alloc::collections::BTreeMap<String, String>,
    ) -> (usize, Option<String>, bool) {
        let compile_res = if self.has_custom_host_resolution() {
            alloc::sync::Arc::new(self.compile_with_host_resolution(source))
        } else {
            tonalang::lens::compile_cached_arc_with_virtual_files(source, ws_snapshot)
        };
        let mut error_count = 0usize;
        let mut first_error = None;
        let mut saw_missing_sample = false;
        for diag in &compile_res.diagnostics {
            if diag.severity != tonalang::types::constants::SEVERITY_ERROR {
                continue;
            }
            if diag.code == Some(tonalang::types::DiagnosticCode::MissingSampleFile) {
                saw_missing_sample = true;
                continue;
            }
            error_count += 1;
            if first_error.is_none() {
                first_error = Some(alloc::format!(
                    "UI edit rejected (compile error at {}:{}): {}",
                    diag.line,
                    diag.column,
                    diag.message
                ));
            }
        }
        let structurally_valid = compile_res.graph.is_some()
            || (error_count == 0
                && saw_missing_sample
                && compile_res.ast.is_some()
                && tonalang::parse_script(source).is_ok());
        (error_count, first_error, structurally_valid)
    }

    pub(crate) fn validate_ui_mutated_candidate(&self, candidate: &str) -> Result<(), String> {
        let prev = self.core.state().code_text.as_str();
        if prev == candidate || prev.trim().is_empty() {
            return Ok(());
        }
        let prev_ws = self.core.state().workspace_files();
        let mut cand_ws = tonalang::lens::workspace_files_from_source(candidate);
        tonalang::lens::preserve_workspace_companion_files(&prev_ws, &mut cand_ws);
        let (prev_errors, _, prev_has_graph) = self.count_effective_compile_errors(prev, &prev_ws);
        let (cand_errors, cand_first_err, cand_has_graph) =
            self.count_effective_compile_errors(candidate, &cand_ws);
        if prev_errors == 0 && prev_has_graph {
            if let Some(msg) = cand_first_err {
                return Err(msg);
            }
            if !cand_has_graph {
                return Err(String::from(
                    "UI edit rejected: candidate script failed to compile a valid audio graph",
                ));
            }
        } else if cand_errors > prev_errors {
            return Err(cand_first_err.unwrap_or_else(|| {
                String::from("UI edit rejected: candidate script introduced new compile errors")
            }));
        }
        Ok(())
    }

    /// Applies a `.tona` script verbatim to [`StudioCore`] without auto-reformatting statement order,
    /// synchronizes state from the AST lens, bumps revision, and returns a `document_updated` payload.
    pub(crate) fn apply_mutated_code_verbatim(
        &mut self,
        new_source: String,
    ) -> (serde_json::Value, bool) {
        self.apply_mutated_code_verbatim_state_only(new_source);
        self.sync_working_copy_to_jj_repo("Edit working copy");
        self.build_document_updated_response(true)
    }

    /// Validates and applies a verbatim UI-generated `.tona` mutation, rejecting edits that
    /// introduce new compile errors or broken section references.
    pub(crate) fn apply_ui_mutated_code_verbatim(
        &mut self,
        new_source: String,
    ) -> (serde_json::Value, bool) {
        if let Err(err) = self.validate_ui_mutated_candidate(&new_source) {
            tracing::warn!(error = %err, "Rejected invalid verbatim UI script mutation");
            return (crate::wasm_dtos::error_response_val(err), false);
        }
        self.apply_mutated_code_verbatim(new_source)
    }

    /// Validates, formats, and applies a mutated `.tona` script to [`StudioCore`], synchronizes
    /// state from the AST lens, bumps revision, notifies the `AudioWorklet`, and returns a
    /// `document_updated` payload.
    pub(crate) fn apply_mutated_code(&mut self, new_source: String) -> (serde_json::Value, bool) {
        let formatted = tonalang::format_script(&new_source);
        let canonical_source =
            if formatted == new_source || tonalang::parse_script(&formatted).is_err() {
                new_source
            } else {
                formatted
            };
        if let Err(err) = self.validate_ui_mutated_candidate(&canonical_source) {
            tracing::warn!(error = %err, "Rejected invalid UI script mutation");
            return (crate::wasm_dtos::error_response_val(err), false);
        }
        self.apply_mutated_code_verbatim_state_only(canonical_source);
        self.sync_working_copy_to_jj_repo("Edit working copy");
        self.build_document_updated_response(true)
    }

    pub(crate) fn build_document_updated_response(
        &mut self,
        mutated: bool,
    ) -> (serde_json::Value, bool) {
        let new_source = self.core.state().code_text.clone();
        let ws_snapshot = self.core.state().workspace_files.clone();
        let (compile_res, lens_arc) = if self.has_custom_host_resolution() {
            let resolved = self.compile_with_host_resolution(&new_source);
            let lens =
                tonalang::lens::extract_document_lens_with_compile_result(&new_source, &resolved);
            (alloc::sync::Arc::new(resolved), alloc::sync::Arc::new(lens))
        } else {
            (
                tonalang::lens::compile_cached_arc_with_virtual_files(&new_source, &ws_snapshot),
                tonalang::lens::extract_document_lens_arc_with_virtual_files(
                    &new_source,
                    &ws_snapshot,
                ),
            )
        };
        let diagnostics: Vec<tonalang::types::Diagnostic> = if self.sample_bank.is_empty() {
            lens_arc.diagnostics.clone()
        } else {
            lens_arc
                .diagnostics
                .iter()
                .filter(|d| {
                    if d.code == Some(tonalang::types::DiagnosticCode::MissingSampleFile) {
                        let msg_lower = d.message.to_ascii_lowercase();
                        !self
                            .sample_bank
                            .keys()
                            .any(|k| msg_lower.contains(&k.to_ascii_lowercase()))
                    } else {
                        true
                    }
                })
                .cloned()
                .collect()
        };
        let lens: &TonaDocumentLens = &lens_arc;
        if !mutated && !new_source.trim().is_empty() {
            tona_studio_core::sync_state_with_document_lens(self.core.state_mut(), lens);
        }
        if (1.0..=999.0).contains(&lens.bpm) {
            self.core.state_mut().transport.bpm = lens.bpm;
        }
        let rev = self.core.state().revision.0;
        self.sync_script_to_audio_worklet();
        let maybe_song_block = compile_res.ast.as_ref().and_then(|prog| {
            prog.body.iter().find_map(|s| match s {
                tonalang::types::ast::Statement::Song(sb) => Some(sb),
                _ => None,
            })
        });
        let compiled_graph = compile_res.graph.as_ref();
        let mut track_names: Vec<String> = self
            .core
            .state()
            .tracks
            .iter()
            .filter(|t| !t.name.eq_ignore_ascii_case("master"))
            .map(|t| t.name.clone())
            .collect();
        for inst in &lens.instruments {
            if !track_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(&inst.instrument_id))
            {
                track_names.push(inst.instrument_id.clone());
            }
        }
        let arrangement_clips = fast_lens_json::build_arrangement_clips_map_cached(
            &track_names,
            &new_source,
            lens,
            compiled_graph,
            maybe_song_block,
            &self.sample_bank,
            self.sample_bank_generation,
        );
        let ws_ref = &self.core.state().workspace_files;
        let workspace_rev = self.core.state().workspace_rev;
        let changed_files = self.core.state().last_changed_files.clone();
        let (workspace_track_files, workspace_files_val, track_sources) =
            fast_lens_json::build_workspace_maps_cached(
                self.workspace_cache_epoch,
                &self.project_id,
                workspace_rev,
                ws_ref,
                &changed_files,
            );
        let empty_ws = alloc::collections::BTreeMap::new();
        let changed_slices = vec![
            String::from("code"),
            String::from("tracks"),
            String::from("clips"),
            String::from("workspace"),
        ];
        let mut studio_state_val =
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::DocumentStudioStateDto {
                source: &new_source,
                revision: rev,
                diagnostics: &diagnostics,
                workspace_files: &empty_ws,
                workspace_rev,
                changed_files: &changed_files,
                changed_slices: &changed_slices,
                metadata: crate::wasm_dtos::DocumentStudioMetadataDto {
                    arrangement_clips: serde_json::Value::Null,
                    workspace_track_files,
                },
                jj_fields: self.build_jj_studio_state_fields(),
            });
        if let Some(ss_obj) = studio_state_val.as_object_mut() {
            ss_obj.insert(String::from("workspace_files"), workspace_files_val.clone());
            if let Some(meta_obj) = ss_obj
                .get_mut("metadata")
                .and_then(serde_json::Value::as_object_mut)
            {
                let sample_cas_refs = self.opfs.active_sample_cas_refs_map();
                meta_obj.insert(
                    String::from("arrangement_clips"),
                    serde_json::Value::Object(arrangement_clips),
                );
                meta_obj.insert(
                    String::from("sample_cas_refs"),
                    crate::wasm_dtos::to_json_val(&sample_cas_refs),
                );
            }
        }
        let mut lens_val = fast_lens_json::serialize_lens_json_cached(&new_source, lens);
        if !self.sample_bank.is_empty()
            && let Some(l_obj) = lens_val.as_object_mut()
        {
            l_obj.insert(
                String::from("diagnostics"),
                crate::wasm_dtos::to_json_val(&diagnostics),
            );
        }
        let mut resp_val =
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::DocumentUpdatedResponseDto {
                status: "document_updated",
                code: &new_source,
                source: &new_source,
                revision: rev,
                lens: serde_json::Value::Null,
                diagnostics,
                track_sources: serde_json::Map::new(),
                workspace_files: empty_ws,
                workspace_rev,
                changed_files,
                changed_slices,
                studio_state: serde_json::Value::Null,
                telemetry: self.last_audio_telemetry.as_ref(),
            });
        if let Some(resp_obj) = resp_val.as_object_mut() {
            resp_obj.insert(String::from("lens"), lens_val);
            resp_obj.insert(
                String::from("track_sources"),
                serde_json::Value::Object(track_sources),
            );
            resp_obj.insert(String::from("workspace_files"), workspace_files_val);
            resp_obj.insert(String::from("studio_state"), studio_state_val);
        }
        (resp_val, mutated)
    }

    /// Executes an undo (`is_redo = false`) or redo (`is_redo = true`) step, keeping
    /// `self.jj_repo` synchronized and broadcasting updated transport (`bpm`, `loop`, `meter`)
    /// to both the `AudioWorklet` and the UI response.
    pub(crate) fn execute_undo_or_redo(&mut self, is_redo: bool) -> (serde_json::Value, bool) {
        let mutated = if self.selective_undo.has_remote_edits() {
            let current_code = self.core.state().code_text.clone();
            if let Some(next_code) = self
                .selective_undo
                .apply_selective_step(&current_code, is_redo)
            {
                self.core.apply_remote_code_sync(next_code);
                true
            } else {
                false
            }
        } else {
            let prev_code = self.core.state().code_text.clone();
            let did = if is_redo {
                self.core.redo().is_some()
            } else {
                self.core.undo().is_some()
            };
            if did && self.core.state().code_text != prev_code {
                self.selective_undo.mirror_solo_step(is_redo);
            }
            did
        };
        if mutated {
            let has_user_tracks = self
                .core
                .state()
                .tracks
                .iter()
                .any(|t| !t.name.eq_ignore_ascii_case("master"));
            if !has_user_tracks && !self.core.state().code_text.trim().is_empty() {
                let code_snap = self.core.state().code_text.clone();
                let ws_snap = self.core.state().workspace_files.clone();
                let lens_arc = tonalang::lens::extract_document_lens_arc_with_virtual_files(
                    &code_snap, &ws_snap,
                );
                tona_studio_core::sync_state_with_document_lens(self.core.state_mut(), &lens_arc);
            }
            let desc = if is_redo {
                "Redo working copy"
            } else {
                "Undo working copy"
            };
            self.sync_working_copy_to_jj_repo(desc);
        }
        let (mut resp, did_mutate) = self.build_document_updated_response(mutated);
        if mutated {
            self.sync_transport_to_audio_worklet();
            if let Some(obj) = resp.as_object_mut() {
                let tr = self.core.state().transport.clone();
                let (num, den) = tr.time_signature;
                let bpb = if num > 0 && den > 0 {
                    (f64::from(num) / f64::from(den) * 4.0).max(0.25)
                } else {
                    4.0
                };
                if let Some(serde_json::Value::Array(slices)) = obj.get_mut("changed_slices") {
                    slices.push(serde_json::Value::String(String::from("transport")));
                }
                obj.insert(String::from("bpm"), serde_json::Value::from(tr.bpm));
                obj.insert(
                    String::from("loop_start"),
                    serde_json::Value::from(tr.loop_region.0.0),
                );
                obj.insert(
                    String::from("loop_end"),
                    serde_json::Value::from(tr.loop_region.1.0),
                );
                obj.insert(
                    String::from("loop_enabled"),
                    serde_json::Value::Bool(tr.loop_enabled),
                );
                obj.insert(
                    String::from("meter"),
                    serde_json::Value::String(format!("{num}/{den}")),
                );
                obj.insert(String::from("beats_per_bar"), serde_json::Value::from(bpb));
            }
        }
        (resp, did_mutate)
    }

    pub(crate) fn apply_formatted_full_code_intent(&mut self, updated: String, context: &str) {
        let prev_code = self.core.state().code_text.clone();
        let formatted = tonalang::format_script(&updated);
        let canonical = if formatted == updated || tonalang::parse_script(&formatted).is_err() {
            updated
        } else {
            formatted
        };
        if let Err(err) =
            self.core
                .apply_intent(tona_studio_protocol::intent::StudioIntent::EditCodeText {
                    new_text: canonical.clone(),
                })
        {
            tracing::warn!("{context} EditCodeText warning: {err}");
        } else {
            self.selective_undo
                .record_local_edit(&prev_code, &canonical);
        }
    }

    pub(crate) fn apply_scene_follow_action_single_step(
        &mut self,
        code: &str,
        scene_idx: u32,
        mutated_code: Option<String>,
        action_str: &str,
        dur: f64,
    ) -> (serde_json::Value, bool) {
        if !code.trim().is_empty()
            && let Some(mutated) = mutated_code
        {
            self.apply_formatted_full_code_intent(mutated, "set_scene_follow_action");
            let scenes = &mut self.core.state_mut().scenes;
            while scenes.len() <= scene_idx as usize {
                let idx = scenes.len() as u32;
                scenes.push(tona_studio_core::SceneState {
                    index: idx,
                    follow_action: None,
                });
            }
            scenes[scene_idx as usize].follow_action = Some(tona_studio_core::FollowActionState {
                action: String::from(action_str),
                duration_beats: tona_studio_protocol::ids::Beat(dur),
            });
            self.sync_working_copy_to_jj_repo("Set scene follow action");
            return self.build_document_updated_response(true);
        }
        if let Err(err) = self.core.apply_intent(
            tona_studio_protocol::intent::StudioIntent::SetSceneFollowAction {
                scene_index: scene_idx,
                action: String::from(action_str),
                duration_beats: tona_studio_protocol::ids::Beat(dur),
            },
        ) {
            tracing::warn!("set_scene_follow_action apply_intent error: {err}");
        }
        self.build_document_updated_response(true)
    }

    pub(crate) fn apply_surgical_result(
        &mut self,
        res: Result<tonalang::lens::SurgicalEditResult, String>,
    ) -> (serde_json::Value, bool) {
        match res {
            Ok(edit) => self.apply_mutated_code(edit.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }
}
