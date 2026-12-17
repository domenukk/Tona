//! Arrangement clip editing, clipboard, automation lane, tempo node, and marker event handlers.

use alloc::{format, string::String, vec::Vec};

use tonalang::lens::workspace::SongClipMutation;

use super::{
    event_payloads::{
        AutomationPointEvent, BatchClipMutationsEvent, ClipMutationEvent, ClipPropertiesEvent,
        MarkerEvent, TempoNodeEvent, parse_event_payload,
    },
    normalize_curve_tag, resolve_first_or_named_track_ident, resolve_script_track_ident,
};
use crate::worker::WasmStudioWorker;

const DEFAULT_CLIP_MUTED: bool = true;

impl WasmStudioWorker {
    pub(super) fn execute_clips_and_automation_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> Option<(serde_json::Value, bool)> {
        match event_kind {
            "copy_selection" | "select_all" => Some(self.build_document_updated_response(false)),
            "consolidate_selection" | "consolidate_clips" => {
                Some(self.handle_consolidate_selection_event(event_kind, ev, code, lens))
            }
            "create_empty_lane_clip" => {
                let raw_tid = ev.get("track_id").and_then(serde_json::Value::as_str);
                let Some(ident) =
                    resolve_first_or_named_track_ident(raw_tid, lens, &self.core.state().tracks)
                else {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "No target track available for create_empty_lane_clip",
                        ),
                        false,
                    ));
                };
                let start_beat = ev
                    .get("start_beat")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let duration_beats = ev
                    .get("duration_beats")
                    .or_else(|| ev.get("length_beats"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(4.0);
                Some(
                    match tonalang::lens::workspace::create_empty_lane_clip_in_source(
                        code,
                        &ident,
                        start_beat,
                        duration_beats,
                        lens,
                    ) {
                        Ok((mutated, _)) => {
                            let silence_rel = tonalang::lens::workspace::SILENCE_CLIP_WAV_REL_PATH;
                            if mutated.contains(silence_rel)
                                && !self.sample_bank.contains_key(silence_rel)
                            {
                                let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(
                                    &mutated,
                                )
                                .max(0.25);
                                let raw_sr = self.core.state().preferences.device.sample_rate;
                                let sr = if raw_sr > 0 { raw_sr } else { 48_000 };
                                let wav_bytes =
                                    tonalang::lens::workspace::encode_silent_clip_wav_bytes(
                                        sr, lens.bpm, bpb,
                                    );
                                if let Err(err) =
                                    self.register_sample_wav_bytes(silence_rel, &wav_bytes, true)
                                {
                                    tracing::warn!(
                                        error = %err,
                                        "Failed registering silence_clip.wav in WASM sample_bank"
                                    );
                                }
                            }
                            self.apply_mutated_code(mutated)
                        }
                        Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                    },
                )
            }
            "cut_selection" | "delete_selection" | "paste_selection" => {
                Some(self.handle_multi_clip_selection_event(event_kind, ev, code, lens))
            }
            "batch_clip_mutations" => {
                let p: BatchClipMutationsEvent = parse_event_payload(ev, event_kind);
                let mut specs = Vec::with_capacity(p.mutations.len());
                for item in p.mutations {
                    if item.clip_id.trim().is_empty() {
                        continue;
                    }
                    let Some(ident) = resolve_first_or_named_track_ident(
                        Some(item.track_id.as_str()).filter(|s| !s.trim().is_empty()),
                        lens,
                        &self.core.state().tracks,
                    ) else {
                        continue;
                    };
                    let dest = item
                        .target_track_id
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(|t| resolve_script_track_ident(t, lens, &self.core.state().tracks));
                    let mutation = match item.kind.trim() {
                        "move" => SongClipMutation::Move {
                            new_start_bar: item.new_start_bar.unwrap_or(1.0),
                            target_track_id: dest,
                        },
                        "trim" => SongClipMutation::Trim {
                            new_start_bar: item.new_start_bar.unwrap_or(1.0),
                            new_length_bars: item.new_length_bars.unwrap_or(1.0),
                        },
                        "delete" => SongClipMutation::Delete,
                        "paste" => SongClipMutation::Paste {
                            new_start_bar: item.new_start_bar,
                            target_track_id: dest,
                        },
                        "duplicate" => SongClipMutation::Duplicate,
                        "split" => SongClipMutation::Split {
                            split_bar: item.split_bar.unwrap_or(2.0),
                        },
                        "mute" => SongClipMutation::Mute {
                            muted: item.muted.unwrap_or(DEFAULT_CLIP_MUTED),
                        },
                        _ => continue,
                    };
                    specs.push(tonalang::lens::workspace::BatchedClipMutationSpec::new(
                        ident,
                        item.clip_id,
                        mutation,
                    ));
                }
                if specs.is_empty() {
                    return Some(self.build_document_updated_response(false));
                }
                match tonalang::lens::workspace::apply_batched_song_clip_mutations_to_source(
                    code, &specs, lens, true,
                ) {
                    Ok(outcome) if outcome.applied_count > 0 => {
                        Some(self.apply_ui_mutated_code_verbatim(outcome.new_source))
                    }
                    Ok(_) => Some(self.build_document_updated_response(false)),
                    Err(err) => Some((crate::wasm_dtos::error_response_val(err), false)),
                }
            }
            "upsert_automation_point"
            | "update_clip_automation_point"
            | "add_automation_point"
            | "cycle_clip_automation_curve"
            | "set_automation_curve" => {
                let p: AutomationPointEvent = parse_event_payload(ev, event_kind);
                let ident = resolve_script_track_ident(
                    p.track_id.as_deref().unwrap_or("master"),
                    lens,
                    &self.core.state().tracks,
                );
                let raw_target = p.target.unwrap_or_else(|| format!("{ident}.gain"));
                let target = tonalang::lens::track_stems::canonical_automation_target(&raw_target);
                let curve_opt = p
                    .curve_to_next
                    .as_deref()
                    .or(p.curve_type.as_deref())
                    .or(p.curve.as_deref())
                    .map(normalize_curve_tag);
                let seg_idx = ev
                    .get("segment_index")
                    .or_else(|| ev.get("point_index"))
                    .and_then(serde_json::Value::as_u64)
                    .map(|v| v as usize);
                let has_pos_or_val = p.bar.is_some()
                    || p.position.is_some()
                    || p.beat.is_some()
                    || p.beat_offset.is_some()
                    || p.normalized_value.is_some()
                    || p.value.is_some();
                if event_kind == "set_automation_curve"
                    || (event_kind == "cycle_clip_automation_curve" && !has_pos_or_val)
                    || (seg_idx.is_some() && !has_pos_or_val)
                {
                    const FIRST_SEGMENT_INDEX: usize = 0;
                    let target_seg = match seg_idx {
                        Some(idx) => idx,
                        None => FIRST_SEGMENT_INDEX,
                    };
                    let mutated = tonalang::lens::track_stems::set_song_automation_curve_by_target(
                        code,
                        &target,
                        target_seg,
                        curve_opt.unwrap_or("#smooth"),
                    );
                    return Some(self.apply_mutated_code(mutated));
                }
                let bpb = tonalang::lens::track_stems::extract_meter_beats_per_bar(code);
                let clip_start = ev
                    .get("clip_start_beat")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let clip_dur = ev
                    .get("clip_duration_beats")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(bpb * 2.0);
                let beat = p
                    .beat
                    .or(p.position)
                    .or_else(|| p.bar.map(|b| (b.max(1.0) - 1.0) * bpb))
                    .or_else(|| {
                        p.beat_offset
                            .map(|bo| clip_start + bo.clamp(0.0, 1.0) * clip_dur)
                    })
                    .unwrap_or(0.0);
                let val = p.value.or(p.normalized_value).unwrap_or(0.5);
                let pt_idx = ev
                    .get("point_index")
                    .and_then(serde_json::Value::as_u64)
                    .map(|v| v as usize);
                let mutated = tonalang::lens::track_stems::upsert_song_automation_point_by_target(
                    code, &target, pt_idx, beat, val, curve_opt,
                );
                Some(self.apply_mutated_code(mutated))
            }
            "upsert_tempo_node" => {
                let p: TempoNodeEvent = parse_event_payload(ev, event_kind);
                let bpb = tonalang::lens::track_stems::extract_meter_beats_per_bar(code);
                let beat = ev
                    .get("beat")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or_else(|| (p.bar.unwrap_or(1.0).clamp(1.0, 256.0) - 1.0) * bpb);
                let bpm = p.bpm.unwrap_or(128.0).clamp(20.0, 300.0);
                let curve = p.curve_to_next.as_deref().map(normalize_curve_tag);
                let pt_idx = ev
                    .get("point_index")
                    .and_then(serde_json::Value::as_u64)
                    .map(|v| v as usize);
                let mutated = tonalang::lens::track_stems::upsert_song_automation_point_by_target(
                    code, "bpm", pt_idx, beat, bpm, curve,
                );
                Some(self.apply_mutated_code(mutated))
            }
            "set_tempo_node_curve" => {
                let seg_idx = ev
                    .get("segment_index")
                    .or_else(|| ev.get("point_index"))
                    .and_then(serde_json::Value::as_u64)
                    .map_or(0usize, |v| v as usize);
                let curve = ev
                    .get("curve_type")
                    .or_else(|| ev.get("curve_to_next"))
                    .and_then(serde_json::Value::as_str)
                    .map_or("#smooth", normalize_curve_tag);
                let mutated = tonalang::lens::track_stems::set_song_automation_curve_by_target(
                    code, "bpm", seg_idx, curve,
                );
                Some(self.apply_mutated_code(mutated))
            }
            "delete_tempo_node" => {
                let pt_idx = ev
                    .get("point_index")
                    .and_then(serde_json::Value::as_u64)
                    .map_or(0usize, |v| v as usize);
                let mutated = tonalang::lens::track_stems::delete_song_automation_point_by_target(
                    code, "bpm", pt_idx,
                );
                Some(self.apply_mutated_code(mutated))
            }
            "split_arrangement_clip"
            | "trim_arrangement_clip"
            | "resize_arrangement_clip"
            | "move_arrangement_clip"
            | "paste_arrangement_clip"
            | "set_clip_color"
            | "rename_arrangement_clip"
            | "rename_clip"
            | "slip_arrangement_clip"
            | "update_clip_fade"
            | "update_clip_gain_and_tension"
            | "set_clip_muted"
            | "duplicate_arrangement_clip" => {
                let p: ClipMutationEvent = parse_event_payload(ev, event_kind);
                let Some(ident) = resolve_first_or_named_track_ident(
                    p.track_id.as_deref(),
                    lens,
                    &self.core.state().tracks,
                ) else {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "No target track available for clip mutation",
                        ),
                        false,
                    ));
                };
                let clip_id = p
                    .clip_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("clip_1");
                let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(code).max(0.25);
                let split_bar = p
                    .split_bar
                    .or_else(|| {
                        p.playhead
                            .or(p.playhead_beat)
                            .map(|b| if b > 0.0 { 1.0 + (b / bpb) } else { 2.0 })
                    })
                    .unwrap_or(2.0);
                let resolved_dest = p
                    .target_track_id
                    .as_deref()
                    .map(|t| resolve_script_track_ident(t, lens, &self.core.state().tracks));
                let mutation = match event_kind {
                    "move_arrangement_clip" => SongClipMutation::Move {
                        new_start_bar: p.new_start_bar.unwrap_or(1.0),
                        target_track_id: resolved_dest,
                    },
                    "paste_arrangement_clip" => SongClipMutation::Paste {
                        new_start_bar: p.new_start_bar,
                        target_track_id: resolved_dest,
                    },
                    "set_clip_color" => SongClipMutation::Color {
                        color_tag: p
                            .color_hex
                            .or(p.color)
                            .or(p.color_tag)
                            .unwrap_or_else(|| String::from("#teal")),
                    },
                    "rename_arrangement_clip" | "rename_clip" => SongClipMutation::Rename {
                        new_name: p
                            .new_name
                            .or(p.name)
                            .unwrap_or_else(|| String::from(clip_id)),
                    },
                    "trim_arrangement_clip" | "resize_arrangement_clip" => SongClipMutation::Trim {
                        new_start_bar: p.new_start_bar.unwrap_or(1.0),
                        new_length_bars: p.new_length_bars.unwrap_or(2.0),
                    },
                    "slip_arrangement_clip" => SongClipMutation::Slip {
                        new_slip_offset_beats: p.new_slip_offset_beats.unwrap_or(0.0),
                    },
                    "update_clip_fade" => SongClipMutation::Fade {
                        fade_in_beats: p.fade_in_beats.unwrap_or(0.0),
                        fade_out_beats: p.fade_out_beats.unwrap_or(0.0),
                    },
                    "update_clip_gain_and_tension" => SongClipMutation::Gain {
                        gain_db: p.gain_db.unwrap_or(0.0),
                    },
                    "set_clip_muted" => SongClipMutation::Mute {
                        muted: p.muted.unwrap_or(DEFAULT_CLIP_MUTED),
                    },
                    "split_arrangement_clip" => SongClipMutation::Split { split_bar },
                    _ => SongClipMutation::Duplicate,
                };
                Some(
                    match tonalang::lens::workspace::apply_song_clip_mutation_to_source(
                        code, &ident, clip_id, &mutation, lens,
                    ) {
                        Ok((mutated, _)) => self.apply_mutated_code(mutated),
                        Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                    },
                )
            }
            "update_clip_properties" => {
                let p: ClipPropertiesEvent = parse_event_payload(ev, event_kind);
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
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "No target track available for update_clip_properties",
                        ),
                        false,
                    ));
                };
                let target = raw_tid_opt.unwrap_or(ident.as_str());
                let mutation = SongClipMutation::UpdateClipPropertiesExt(
                    tonalang::lens::workspace::ClipPropertiesPatch {
                        gain_db: p.gain_db,
                        fade_in_beats: p.fade_in_beats,
                        fade_out_beats: p.fade_out_beats,
                        fade_curve: p.fade_curve,
                        fade_in_curve: p.fade_in_curve,
                        fade_out_curve: p.fade_out_curve,
                        loop_enabled: p.loop_enabled,
                        loop_length_beats: p.loop_length_beats,
                        warp_enabled: p.warp_enabled,
                        source_bpm: p.source_bpm,
                        color_tag: p.color_tag.or(p.color_hex).or(p.color),
                        start_beat: p.start_beat,
                        clip_label: p.clip_label.or(p.label),
                        ..tonalang::lens::workspace::ClipPropertiesPatch::default()
                    },
                );
                Some(
                    match tonalang::lens::workspace::apply_song_clip_mutation_to_source(
                        code,
                        target,
                        p.clip_id.as_deref().unwrap_or("intro"),
                        &mutation,
                        lens,
                    ) {
                        Ok((mutated, _)) => self.apply_mutated_code(mutated),
                        Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                    },
                )
            }
            "upsert_marker" => {
                let p: MarkerEvent = parse_event_payload(ev, event_kind);
                let pos = p.position_beats.or(p.beat).or(p.position).unwrap_or(0.0);
                let label = p.label.as_deref().or(p.name.as_deref()).unwrap_or("Cue 1");
                Some(self.apply_mutated_code(
                    tonalang::lens::workspace::upsert_marker_with_previous_in_source(
                        code,
                        pos,
                        label,
                        p.old_position_beats,
                        p.old_label.as_deref(),
                    ),
                ))
            }
            "add_section" | "rename_section" | "delete_section" | "resize_section"
            | "duplicate_section" | "reorder_sections" => {
                Some(self.handle_section_domain_event(event_kind, ev, code, lens))
            }
            "delete_marker" => {
                let p: MarkerEvent = parse_event_payload(ev, event_kind);
                let pos = p.position_beats.or(p.beat).or(p.position);
                Some(
                    self.apply_mutated_code(tonalang::lens::workspace::delete_marker_in_source(
                        code,
                        pos,
                        p.label.as_deref().or(p.name.as_deref()),
                    )),
                )
            }
            "swap_track_instrument" => Some(self.handle_swap_track_instrument(ev, code, lens)),
            "duplicate_track" => Some(self.handle_full_fidelity_duplicate_track(ev, code, lens)),
            "reorder_track" => Some(self.handle_ergonomic_reorder_track(ev, code, lens)),
            "group_tracks_into_folder_bus" => {
                Some(self.handle_group_tracks_into_folder_bus(ev, code, lens))
            }
            "ungroup_folder_bus" => Some(self.handle_ungroup_folder_bus(ev, code, lens)),
            "remove_track_from_folder_bus" => {
                Some(self.handle_remove_track_from_folder_bus(ev, code, lens))
            }
            "set_tracks_color" => Some(self.handle_set_tracks_color(ev, code, lens)),
            "delete_tracks" => Some(self.handle_delete_tracks(ev, code, lens)),
            "unmute_all_tracks" => Some(self.handle_unmute_all_tracks(code)),
            "create_section_variation" => {
                Some(self.handle_create_section_variation(ev, code, lens))
            }
            "freeze_track" => Some(self.handle_freeze_track(ev, code, lens)),
            "unfreeze_track" => Some(self.handle_unfreeze_track(ev, code, lens)),
            "upsert_meter_change" => Some(self.handle_upsert_meter_change(ev, code, lens)),
            "delete_meter_change" => Some(self.handle_delete_meter_change(ev, code, lens)),
            _ => None,
        }
    }

    pub(super) fn infer_track_name_for_clip_ids(&self, clip_ids: &[String]) -> Option<String> {
        for track in &self.core.state().tracks {
            if track.name.eq_ignore_ascii_case("master") {
                continue;
            }
            let matched = track.clips.iter().any(|c| {
                clip_ids.iter().any(|req| {
                    let clean = req.trim();
                    !clean.is_empty()
                        && (c.name.eq_ignore_ascii_case(clean)
                            || format!("{}", c.id.0) == clean
                            || format!("clip_{}", c.id.0) == clean)
                })
            });
            if matched {
                return Some(track.name.clone());
            }
        }
        None
    }

    fn handle_swap_track_instrument(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let raw_tid = ev.get("track_id").and_then(serde_json::Value::as_str);
        let Some(ident) =
            resolve_first_or_named_track_ident(raw_tid, lens, &self.core.state().tracks)
        else {
            return (
                crate::wasm_dtos::error_response_val(
                    "No target track available for swap_track_instrument",
                ),
                false,
            );
        };
        let expr = ev
            .get("instrument_expr")
            .or_else(|| ev.get("module_type"))
            .or_else(|| ev.get("instrument"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("PolySynth(waveform: #saw)");
        let pin_fx = ev
            .get("pin_fx")
            .and_then(serde_json::Value::as_bool)
            .is_none_or(|flag| flag);
        let pin_mode = if pin_fx {
            tonalang::lens::arrangement_and_fx::chain_mutations::FxPinMode::PreserveFxChain
        } else {
            tonalang::lens::arrangement_and_fx::chain_mutations::FxPinMode::ReplaceFullChain
        };
        match tonalang::lens::arrangement_and_fx::chain_mutations::swap_track_instrument_with_pin_in_source(
            code, &ident, expr, pin_mode,
        ) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_full_fidelity_duplicate_track(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let raw_tid = ev.get("track_id").and_then(serde_json::Value::as_str);
        let Some(ident) =
            resolve_first_or_named_track_ident(raw_tid, lens, &self.core.state().tracks)
        else {
            return (
                crate::wasm_dtos::error_response_val(
                    "No target track available for duplicate_track",
                ),
                false,
            );
        };
        match tonalang::lens::arrangement_and_fx::chain_mutations::duplicate_track_in_source(
            code, &ident,
        ) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_ergonomic_reorder_track(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let raw_tid = ev.get("track_id").and_then(serde_json::Value::as_str);
        let Some(ident) =
            resolve_first_or_named_track_ident(raw_tid, lens, &self.core.state().tracks)
        else {
            return self.build_document_updated_response(false);
        };
        let explicit_idx = ev
            .get("new_index")
            .or_else(|| ev.get("to_index"))
            .and_then(serde_json::Value::as_u64)
            .map(|v| v as usize);
        let target_idx = explicit_idx.unwrap_or_else(|| {
            const DEFAULT_DIR: i64 = 0;
            const DEFAULT_TRACK_IDX: usize = 0;
            let dir = ev
                .get("direction")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(DEFAULT_DIR) as isize;
            let cur_idx = lens
                .instruments
                .iter()
                .position(|i| i.instrument_id.eq_ignore_ascii_case(&ident))
                .unwrap_or(DEFAULT_TRACK_IDX) as isize;
            (cur_idx + dir).max(0) as usize
        });
        match tonalang::lens::arrangement_and_fx::chain_mutations::reorder_track_in_source(
            code, &ident, target_idx,
        ) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_group_tracks_into_folder_bus(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let bus_name = ev
            .get("bus_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("group_bus");
        let mut children: Vec<String> = Vec::new();
        if let Some(arr) = ev.get("child_tracks").and_then(serde_json::Value::as_array) {
            for item in arr {
                if let Some(raw) = item.as_str() {
                    children.push(resolve_script_track_ident(
                        raw,
                        lens,
                        &self.core.state().tracks,
                    ));
                }
            }
        }
        if children.is_empty()
            && let Some(raw_tid) = ev.get("track_id").and_then(serde_json::Value::as_str)
        {
            children.push(resolve_script_track_ident(
                raw_tid,
                lens,
                &self.core.state().tracks,
            ));
        }
        let child_refs: Vec<&str> = children.iter().map(String::as_str).collect();
        match tonalang::lens::arrangement_and_fx::chain_mutations::group_tracks_into_folder_bus_in_source(
            code,
            bus_name,
            &child_refs,
        ) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_ungroup_folder_bus(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let raw = ev
            .get("bus_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        let resolved;
        let target = if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
            resolved = resolve_script_track_ident(raw, lens, &self.core.state().tracks);
            resolved.trim()
        } else {
            raw
        };
        match tonalang::lens::ungroup_folder_bus_in_source(code, target) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_remove_track_from_folder_bus(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let raw = ev
            .get("track_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        let resolved;
        let target = if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
            resolved = resolve_script_track_ident(raw, lens, &self.core.state().tracks);
            resolved.trim()
        } else {
            raw
        };
        match tonalang::lens::remove_track_from_folder_bus_in_source(code, target) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_unmute_all_tracks(&mut self, code: &str) -> (serde_json::Value, bool) {
        match tonalang::lens::unmute_all_tracks_in_source(code) {
            Ok(res) => {
                for track in &mut self.core.state_mut().tracks {
                    track.muted = false;
                }
                self.apply_mutated_code(res.new_source)
            }
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_set_tracks_color(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let color_hex = ev
            .get("color_hex")
            .or_else(|| ev.get("color"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        let mut targets: Vec<String> = Vec::new();
        if let Some(arr) = ev.get("track_ids").and_then(serde_json::Value::as_array) {
            for item in arr {
                if let Some(raw) = item.as_str() {
                    let ident = resolve_script_track_ident(raw, lens, &self.core.state().tracks);
                    if !ident.trim().is_empty() {
                        targets.push(ident);
                    }
                }
            }
        }
        let refs: Vec<&str> = targets.iter().map(String::as_str).collect();
        match tonalang::lens::set_tracks_color_in_source(code, &refs, color_hex) {
            Ok(res) => {
                for track in &mut self.core.state_mut().tracks {
                    if targets.iter().any(|t| t.eq_ignore_ascii_case(&track.name)) {
                        track.color_hex = String::from(color_hex);
                    }
                }
                self.apply_mutated_code(res.new_source)
            }
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_delete_tracks(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let mut targets: Vec<String> = Vec::new();
        if let Some(arr) = ev.get("track_ids").and_then(serde_json::Value::as_array) {
            for item in arr {
                if let Some(raw) = item.as_str() {
                    let ident = resolve_script_track_ident(raw, lens, &self.core.state().tracks);
                    if !ident.trim().is_empty() {
                        targets.push(ident);
                    }
                }
            }
        }
        let refs: Vec<&str> = targets.iter().map(String::as_str).collect();
        match tonalang::lens::delete_tracks_in_source(code, &refs) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_create_section_variation(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let idx_opt = if let Some(raw_idx) = ev.get("section_idx").filter(|v| !v.is_null()) {
            let Some(idx_u64) = raw_idx.as_u64() else {
                return (
                    crate::wasm_dtos::error_response_val(format!(
                        "Invalid section_idx '{raw_idx}' for create_section_variation"
                    )),
                    false,
                );
            };
            Some(idx_u64 as usize)
        } else if let Some(raw_name) = ev
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let needle = raw_name.trim_start_matches('#');
            let Some(found) = lens
                .sections
                .iter()
                .position(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(needle))
            else {
                return (
                    crate::wasm_dtos::error_response_val(format!("Section '#{needle}' not found")),
                    false,
                );
            };
            Some(found)
        } else {
            None
        };
        let new_name = ev.get("new_name").and_then(serde_json::Value::as_str);
        match tonalang::lens::create_section_variation_in_source(code, idx_opt, new_name) {
            Ok(res) => self.apply_mutated_code(res.new_source),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_freeze_track(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let raw_tid = ev.get("track_id").and_then(serde_json::Value::as_str);
        let Some(ident) =
            resolve_first_or_named_track_ident(raw_tid, lens, &self.core.state().tracks)
        else {
            return (
                crate::wasm_dtos::error_response_val("No target track available for freeze_track"),
                false,
            );
        };
        let wav_path = ev
            .get("freeze_wav_path")
            .or_else(|| ev.get("wav_path"))
            .and_then(serde_json::Value::as_str);
        let sr = self.core.state().preferences.device.sample_rate.max(8_000);
        let bank = self.hydrated_sample_bank_for_render(sr);
        match tonalang::evaluator::consolidate_and_freeze::freeze_track_with_rendered_stem(
            code, &ident, wav_path, sr, &bank,
        ) {
            Ok(rendered) => {
                if let Err(reg_err) =
                    self.register_sample_wav_bytes(&rendered.wav_path, &rendered.wav_bytes, true)
                {
                    return (crate::wasm_dtos::error_response_val(reg_err), false);
                }
                self.apply_ui_mutated_code_verbatim(rendered.new_source)
            }
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_unfreeze_track(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let raw_tid = ev.get("track_id").and_then(serde_json::Value::as_str);
        let Some(ident) =
            resolve_first_or_named_track_ident(raw_tid, lens, &self.core.state().tracks)
        else {
            return (
                crate::wasm_dtos::error_response_val(
                    "No target track available for unfreeze_track",
                ),
                false,
            );
        };
        match tonalang::lens::arrangement_and_fx::chain_mutations::track_ergonomics::unfreeze_track_with_retired_path(
            code, &ident,
        ) {
            Ok(outcome) => {
                let (mut resp, mutated) =
                    self.apply_ui_mutated_code_verbatim(outcome.edit.new_source);
                if mutated && let Some(retired) = outcome.retired_wav_path {
                    self.purge_retired_sample_asset(&retired);
                    if let Some(obj) = resp.as_object_mut() {
                        obj.insert(
                            String::from("retired_wav_path"),
                            serde_json::Value::from(retired),
                        );
                    }
                }
                (resp, mutated)
            }
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_upsert_meter_change(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let bar = ev
            .get("bar")
            .and_then(serde_json::Value::as_u64)
            .map_or(1u32, |v| (v as u32).max(1));
        let (num, den) = if let Some(sig) = ev
            .get("time_signature")
            .or_else(|| ev.get("meter"))
            .and_then(serde_json::Value::as_str)
            && let Some((n_s, d_s)) = sig.trim().split_once('/')
        {
            let parsed_n = match n_s.trim().parse::<u8>() {
                Ok(v) => v,
                Err(err) => {
                    tracing::debug!(sig, error = %err, "Invalid numerator in time_signature");
                    4
                }
            };
            let parsed_d = match d_s.trim().parse::<u8>() {
                Ok(v) => v,
                Err(err) => {
                    tracing::debug!(sig, error = %err, "Invalid denominator in time_signature");
                    4
                }
            };
            (parsed_n, parsed_d)
        } else {
            let n = ev
                .get("numerator")
                .and_then(serde_json::Value::as_u64)
                .map_or(4u8, |v| v.clamp(1, 32) as u8);
            let d = ev
                .get("denominator")
                .and_then(serde_json::Value::as_u64)
                .map_or(4u8, |v| v.clamp(1, 32) as u8);
            (n, d)
        };
        match tonalang::lens::workspace::upsert_song_meter_change_in_source(
            code, bar, num, den, lens,
        ) {
            Ok(mutated) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_delete_meter_change(
        &mut self,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let bar = ev
            .get("bar")
            .and_then(serde_json::Value::as_u64)
            .map_or(1u32, |v| (v as u32).max(1));
        match tonalang::lens::workspace::delete_song_meter_change_in_source(code, bar, lens) {
            Ok(mutated) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }
}
