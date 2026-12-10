//! Surgical `Tona` AST command dispatcher for tags, piano-roll, drums, and sections.

mod device_and_style;
mod song_presets;

use alloc::{format, string::String, vec::Vec};

use tonalang::lens::DrumStepState;

use super::{
    DEFAULT_INDEX, DEFAULT_ROTATION, DEFAULT_SEMITONES, midi_pitch_to_note_name,
    parse_drum_step_state,
};
use crate::{bridge_commands::BridgeCommandRequest, worker::WasmStudioWorker};

impl WasmStudioWorker {
    /// Executes surgical `Tona` AST commands (`select_in_code_tag`, `update_piano_roll_step`,
    /// `set_drum_step`, `set_drum_euclidean`, `insert_effect`, `spawn_instrument`, etc.).
    pub(crate) fn execute_surgical_ast_command(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let code_snapshot = self.core.state().code_text.clone();
        match req.cmd.as_str() {
            "select_in_code_tag" | "select_in_code_tag_at_line" => {
                self.execute_select_in_code_tag(&code_snapshot, req)
            }
            "update_piano_roll_step" => self.execute_update_piano_roll_step(&code_snapshot, req),
            "append_piano_roll_step" => self.execute_append_piano_roll_step(&code_snapshot, req),
            "transpose_sequence" => {
                let seq_index = req
                    .seq_index
                    .or(req.pattern_index)
                    .or(req.track_index)
                    .unwrap_or(DEFAULT_INDEX);
                let res = tonalang::lens::transpose_melodic_sequence(
                    &code_snapshot,
                    seq_index,
                    req.semitones.unwrap_or(DEFAULT_SEMITONES),
                );
                self.apply_surgical_result(res)
            }
            "set_drum_step" => {
                let pattern_index = req
                    .pattern_index
                    .or(req.track_index)
                    .or(req.seq_index)
                    .unwrap_or(DEFAULT_INDEX);
                let state = parse_drum_step_state(req.state.as_deref());
                let velocity = req.velocity.unwrap_or(if state == DrumStepState::Off {
                    0.0
                } else {
                    0.85
                });
                let res = tonalang::lens::set_drum_step_cell(
                    &code_snapshot,
                    pattern_index,
                    req.step_index.unwrap_or(DEFAULT_INDEX),
                    state,
                    velocity,
                );
                self.apply_surgical_result(res)
            }
            "set_drum_step_modifiers" => {
                let pattern_index = req
                    .pattern_index
                    .or(req.track_index)
                    .or(req.seq_index)
                    .unwrap_or(DEFAULT_INDEX);
                let state_opt = req.state.as_deref().map(|s| parse_drum_step_state(Some(s)));
                let res = tonalang::lens::drums::set_drum_step_modifiers(
                    &code_snapshot,
                    pattern_index,
                    req.step_index.unwrap_or(DEFAULT_INDEX),
                    state_opt,
                    req.velocity,
                    req.probability.or(req.chance),
                    req.ratchet,
                );
                self.apply_surgical_result(res)
            }
            "set_drum_euclidean" => {
                let pattern_index = req
                    .pattern_index
                    .or(req.track_index)
                    .or(req.seq_index)
                    .unwrap_or(DEFAULT_INDEX);
                let steps = req.steps.unwrap_or(16).max(1);
                let rotation = req
                    .rotation
                    .unwrap_or(DEFAULT_ROTATION)
                    .rem_euclid(i32::try_from(steps).unwrap_or(16))
                    .unsigned_abs() as usize;
                let res = tonalang::lens::drums::set_drum_euclidean_with_rotation(
                    &code_snapshot,
                    pattern_index,
                    req.hits.unwrap_or(4),
                    steps,
                    rotation,
                );
                self.apply_surgical_result(res)
            }
            "convert_drum_euclidean_to_steps" => {
                let pattern_index = req
                    .pattern_index
                    .or(req.track_index)
                    .or(req.seq_index)
                    .unwrap_or(DEFAULT_INDEX);
                self.apply_surgical_result(tonalang::lens::drums::convert_drum_euclidean_to_steps(
                    &code_snapshot,
                    pattern_index,
                ))
            }
            "add_drum_voice" => {
                let voice_name = req
                    .voice_name
                    .as_deref()
                    .or(req.var_name.as_deref())
                    .unwrap_or("perc");
                let doc_lens = tonalang::lens::extract_document_lens(&code_snapshot);
                let sec_idx = req.section_index.or(req.section_idx);
                let sec_name =
                    sec_idx.and_then(|idx| doc_lens.sections.get(idx).map(|s| s.name.as_str()));
                self.apply_surgical_result(tonalang::lens::drums::add_drum_voice(
                    &code_snapshot,
                    sec_name,
                    voice_name,
                ))
            }
            "add_section" => {
                let name = req
                    .section_name
                    .as_deref()
                    .or(req.new_name.as_deref())
                    .or(req.var_name.as_deref())
                    .unwrap_or("section");
                let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(&code_snapshot)
                    .max(0.25);
                let length_bars = req
                    .length_bars
                    .or_else(|| req.new_duration_beats.map(|b| (b / bpb).max(0.25)))
                    .or_else(|| req.duration_beats.map(|b| (f64::from(b) / bpb).max(0.25)))
                    .unwrap_or(4.0);
                self.apply_surgical_result(tonalang::lens::add_section_in_script(
                    &code_snapshot,
                    name,
                    length_bars,
                ))
            }
            "rename_section" => {
                let query = req
                    .old_name
                    .clone()
                    .or_else(|| req.section_name.clone())
                    .or_else(|| {
                        req.section_idx
                            .or(req.section_index)
                            .map(|i| format!("{i}"))
                    })
                    .unwrap_or_else(|| String::from("0"));
                let new_name = req.new_name.as_deref().unwrap_or("section");
                self.apply_surgical_result(tonalang::lens::rename_section_in_script(
                    &code_snapshot,
                    &query,
                    new_name,
                ))
            }
            "delete_section" => {
                let query = req
                    .section_name
                    .clone()
                    .or_else(|| req.var_name.clone())
                    .or_else(|| {
                        req.section_idx
                            .or(req.section_index)
                            .map(|i| format!("{i}"))
                    })
                    .unwrap_or_else(|| String::from("0"));
                self.apply_surgical_result(tonalang::lens::delete_section_in_script(
                    &code_snapshot,
                    &query,
                ))
            }
            "reorder_sections" => self.apply_surgical_result(tonalang::lens::reorder_sections(
                &code_snapshot,
                req.from_idx.or(req.from_index).unwrap_or(DEFAULT_INDEX),
                req.to_idx.or(req.to_index).unwrap_or(DEFAULT_INDEX),
            )),
            "resize_section" => {
                let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(&code_snapshot)
                    .max(0.25);
                let new_duration_beats = req
                    .new_duration_beats
                    .or_else(|| req.duration_beats.map(f64::from))
                    .or_else(|| req.length_bars.map(|bars| bars * bpb))
                    .or(req.new_value)
                    .unwrap_or(4.0 * bpb);
                let doc_lens = tonalang::lens::extract_document_lens(&code_snapshot);
                let resolved_idx =
                    req.section_idx
                        .or(req.section_index)
                        .or_else(|| {
                            let name = req.section_name.as_deref()?.trim().trim_start_matches('#');
                            doc_lens.sections.iter().position(|s| {
                                s.name.trim_start_matches('#').eq_ignore_ascii_case(name)
                            })
                        })
                        .unwrap_or(DEFAULT_INDEX);
                self.apply_surgical_result(tonalang::lens::resize_section_beats(
                    &code_snapshot,
                    resolved_idx,
                    new_duration_beats,
                ))
            }
            "duplicate_section" => {
                let doc_lens = tonalang::lens::extract_document_lens(&code_snapshot);
                let resolved_idx =
                    req.section_idx
                        .or(req.section_index)
                        .or_else(|| {
                            let name = req.section_name.as_deref()?.trim().trim_start_matches('#');
                            doc_lens.sections.iter().position(|s| {
                                s.name.trim_start_matches('#').eq_ignore_ascii_case(name)
                            })
                        })
                        .unwrap_or(DEFAULT_INDEX);
                let default_copy = doc_lens.sections.get(resolved_idx).map_or_else(
                    || String::from("section_copy"),
                    |s| format!("{}_copy", s.name),
                );
                self.apply_surgical_result(tonalang::lens::duplicate_section(
                    &code_snapshot,
                    resolved_idx,
                    req.new_name.as_deref().unwrap_or(&default_copy),
                ))
            }
            "fix_progression_loops" => self.apply_surgical_result(
                tonalang::lens::fix_progression_loops_in_source(&code_snapshot),
            ),
            "set_melodic_bar_count" => {
                let seq_index = req
                    .seq_index
                    .or(req.pattern_index)
                    .or(req.track_index)
                    .unwrap_or(DEFAULT_INDEX);
                let target_bars = req
                    .length_bars
                    .map_or(1, |v| (v.round().max(1.0) as usize).clamp(1, 8));
                self.apply_surgical_result(tonalang::lens::set_melodic_sequence_bar_count(
                    &code_snapshot,
                    seq_index,
                    target_bars,
                ))
            }
            "save_user_song_preset" | "delete_user_song_preset" | "list_user_song_presets" => {
                self.handle_user_song_preset_command(req.cmd.as_str(), req)
            }
            other => self.execute_device_and_style_ast_command(other, &code_snapshot, req),
        }
    }

    fn execute_select_in_code_tag(
        &mut self,
        code_snapshot: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let Some(new_tag) = req.new_tag.as_deref().filter(|s| !s.trim().is_empty()) else {
            return (
                crate::wasm_dtos::error_response_val("Invalid select_in_code_tag parameters"),
                false,
            );
        };
        if let (Some(s), Some(e)) = (req.start_byte, req.end_byte)
            && e > s
        {
            let res = tonalang::lens::apply_tag_selection(code_snapshot, s, e, new_tag);
            return self.apply_surgical_result(res);
        }
        let clean_new = new_tag.trim().trim_start_matches('#');
        let lens = tonalang::lens::extract_document_lens(code_snapshot);
        let tag_vals: Vec<_> = lens
            .in_code_values
            .iter()
            .filter(|v| {
                v.kind == tonalang::lens::InCodeTokenKind::SymbolTag || v.raw_text.starts_with('#')
            })
            .collect();
        let matched = if let Some(l) = req.line.filter(|&l| l > 0) {
            tag_vals
                .iter()
                .find(|v| v.span.line == l || v.span.line == l + 1)
                .copied()
        } else {
            tag_vals
                .iter()
                .find(|v| {
                    v.allowed_tags
                        .iter()
                        .any(|t| t.trim_start_matches('#').eq_ignore_ascii_case(clean_new))
                })
                .or_else(|| tag_vals.first())
                .copied()
        };
        if let Some(target) = matched {
            let res = tonalang::lens::apply_tag_selection(
                code_snapshot,
                target.span.start_byte,
                target.span.end_byte,
                new_tag,
            );
            self.apply_surgical_result(res)
        } else if let Some(hash_idx) = code_snapshot.find('#') {
            let mut end = hash_idx + 1;
            let bytes = code_snapshot.as_bytes();
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let res = tonalang::lens::apply_tag_selection(code_snapshot, hash_idx, end, new_tag);
            self.apply_surgical_result(res)
        } else {
            (
                crate::wasm_dtos::error_response_val("Invalid select_in_code_tag parameters"),
                false,
            )
        }
    }

    fn execute_update_piano_roll_step(
        &mut self,
        code_snapshot: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let seq_index = req
            .seq_index
            .or(req.pattern_index)
            .or(req.track_index)
            .unwrap_or(DEFAULT_INDEX);
        let step_index = req.step_index.unwrap_or(DEFAULT_INDEX);
        let note_names = if let Some(ref names) = req.note_names
            && !names.is_empty()
        {
            names.clone()
        } else if let (Some(from_n), Some(to_n)) =
            (req.from_note.as_deref(), req.to_note.as_deref())
            && !from_n.trim().is_empty()
            && !to_n.trim().is_empty()
        {
            alloc::vec![format!("{}->{}", from_n.trim(), to_n.trim())]
        } else if let Some(ref name) = req.note_name {
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed == "." || trimmed == "_" {
                Vec::new()
            } else {
                alloc::vec![String::from(trimmed)]
            }
        } else if let Some(pitch) = req.pitch {
            if pitch < 0 {
                Vec::new()
            } else {
                alloc::vec![midi_pitch_to_note_name(pitch)]
            }
        } else {
            Vec::new()
        };
        let velocity = req.velocity.unwrap_or(0.8);
        let duration_steps = req
            .duration_steps
            .or_else(|| req.duration_beats.map(|b| (b * 4.0).max(0.125)))
            .unwrap_or(1.0);
        let probability = req.probability.or(req.chance).unwrap_or(1.0);
        let res = tonalang::lens::update_piano_roll_step(
            code_snapshot,
            seq_index,
            step_index,
            note_names,
            velocity,
            duration_steps,
            probability,
        );
        self.apply_surgical_result(res)
    }

    fn execute_append_piano_roll_step(
        &mut self,
        code_snapshot: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let seq_index = req
            .seq_index
            .or(req.pattern_index)
            .or(req.track_index)
            .unwrap_or(DEFAULT_INDEX);
        let note_name = req
            .note_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .or_else(|| {
                req.root_note
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|rn| {
                        format!(
                            "{}{}",
                            rn.trim(),
                            req.chord_quality.as_deref().unwrap_or("").trim()
                        )
                    })
            })
            .or_else(|| {
                req.pitch.map(|p| {
                    if p < 0 {
                        String::from("_")
                    } else {
                        midi_pitch_to_note_name(p)
                    }
                })
            })
            .unwrap_or_else(|| String::from("C4"));
        let res = tonalang::lens::append_piano_roll_step(
            code_snapshot,
            seq_index,
            &note_name,
            req.velocity.unwrap_or(0.8),
        );
        self.apply_surgical_result(res)
    }
}
