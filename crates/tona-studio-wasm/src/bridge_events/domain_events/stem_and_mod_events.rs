use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::Serialize;
use tonalang::lens::modulators::{
    AdjacentClipCrossfadeSpec, WarpMarkerPointSpec, clip_warp_marker_state_key,
    extract_all_clip_warp_markers_ast, resolve_wire_warp_marker_point,
    set_adjacent_clip_crossfade_ast, upsert_clip_warp_markers_ast,
};

use super::{
    ev_bool, ev_f64, ev_str, resolve_first_or_named_track_ident, resolve_script_track_ident,
};
use crate::{bridge_commands::BridgeCommandRequest, worker::WasmStudioWorker};

#[derive(Serialize)]
struct ClipWarpMarkersBridgeReply {
    status: &'static str,
    clip_warp_markers: BTreeMap<String, Vec<WarpMarkerPointSpec>>,
}

const DEFAULT_AUTOMATION_LANE_PARAMS: [&str; 7] =
    ["cutoff", "res", "gain", "pan", "drive", "mix", "bpm"];

fn resolve_lane_automation_target(
    ident: &str,
    lane_id: u32,
    lens: &tonalang::lens::TonaDocumentLens,
) -> String {
    let trimmed = ident.trim();
    if trimmed.eq_ignore_ascii_case("tempo") || trimmed.eq_ignore_ascii_case("bpm") || lane_id == 6
    {
        return String::from("bpm");
    }
    let idx = lane_id as usize;
    let param = if let Some(&default_param) = DEFAULT_AUTOMATION_LANE_PARAMS.get(idx) {
        String::from(default_param)
    } else {
        let mut dynamic_params: Vec<String> = Vec::new();
        for val in &lens.in_code_values {
            if val.numeric_value.is_some()
                && val.owner_id.eq_ignore_ascii_case(trimmed)
                && !val.param_name.trim().is_empty()
            {
                let p = val.param_name.trim().to_ascii_lowercase();
                if !dynamic_params.contains(&p) {
                    dynamic_params.push(p);
                }
            }
        }
        let extra_idx = idx - DEFAULT_AUTOMATION_LANE_PARAMS.len();
        dynamic_params
            .get(extra_idx)
            .cloned()
            .unwrap_or_else(|| String::from("gain"))
    };
    if param == "bpm" || param == "tempo" {
        return String::from("bpm");
    }
    if trimmed.eq_ignore_ascii_case("master") {
        return if param == "gain" {
            String::from("master.gain")
        } else {
            String::from("bpm")
        };
    }
    alloc::format!("{trimmed}.{param}")
}

impl WasmStudioWorker {
    pub(super) fn execute_stem_and_mod_studio_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
        _req: &BridgeCommandRequest,
    ) -> Option<(serde_json::Value, bool)> {
        let resolved_tid = || {
            resolve_first_or_named_track_ident(
                ev_str(ev, "track_id"),
                lens,
                &self.core.state().tracks,
            )
        };
        match event_kind {
            "set_master_limiter" => Some(
                self.apply_mutated_code(tonalang::lens::workspace::set_master_limiter_in_source(
                    code,
                    ev_f64(ev, "ceiling_db")
                        .or_else(|| ev_f64(ev, "ceiling"))
                        .or_else(|| ev_f64(ev, "value"))
                        .unwrap_or(-1.0),
                )),
            ),
            "set_sampler_bounds" => Some(self.apply_mutated_code(
                tonalang::lens::workspace::set_sampler_bounds_in_source(
                    code,
                    ev_str(ev, "instrument_id").unwrap_or("chop_1"),
                    ev_f64(ev, "loop_start").unwrap_or(0.0),
                    ev_f64(ev, "loop_end").unwrap_or(1.0),
                    ev_f64(ev, "fade_in").unwrap_or(0.0),
                    ev_f64(ev, "fade_out").unwrap_or(0.0),
                ),
            )),
            "set_video_shader_param" => {
                const DEFAULT_U64_INDEX: u64 = 0;
                let idx = ev
                    .get("param_index")
                    .or_else(|| ev.get("index"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(DEFAULT_U64_INDEX) as usize;
                Some(self.apply_mutated_code(
                    tonalang::lens::workspace::set_video_shader_param_in_source(
                        code,
                        ev_str(ev, "theme"),
                        idx,
                        ev_f64(ev, "value").unwrap_or(0.5),
                    ),
                ))
            }
            "set_track_adsr" => {
                let tid = resolved_tid()?;
                let a = ev
                    .get("attack_ms")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(10) as u32;
                let d = ev
                    .get("decay_ms")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(200) as u32;
                let s = ev_f64(ev, "sustain").unwrap_or(0.7);
                let r = ev
                    .get("release_ms")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(300) as u32;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_adsr_in_source(code, &tid, a, d, s, r),
                ))
            }
            "set_track_eq_low_shelf" => {
                let tid = resolved_tid()?;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_eq_low_shelf_in_source(
                        code,
                        &tid,
                        ev_f64(ev, "freq_hz").unwrap_or(200.0),
                        ev_f64(ev, "gain_db").unwrap_or(0.0),
                    ),
                ))
            }
            "set_track_filter_cutoff_resonance" => {
                let tid = resolved_tid()?;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_filter_cutoff_resonance_in_source(
                        code,
                        &tid,
                        ev_f64(ev, "cutoff_hz").unwrap_or(1200.0),
                        ev_f64(ev, "resonance").unwrap_or(0.35),
                    ),
                ))
            }
            "set_track_wavetable_2d" => {
                let tid = resolved_tid()?;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_wavetable_2d_in_source(
                        code,
                        &tid,
                        ev_f64(ev, "morph").unwrap_or(0.5),
                        ev_f64(ev, "drive").unwrap_or(0.2),
                    ),
                ))
            }
            "set_track_drive" => {
                let tid = resolved_tid()?;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_drive_in_source(
                        code,
                        &tid,
                        ev_f64(ev, "drive").unwrap_or(0.2),
                    ),
                ))
            }
            "set_track_reverb_2d" => {
                let tid = resolved_tid()?;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_reverb_2d_in_source(
                        code,
                        &tid,
                        ev_f64(ev, "mix").unwrap_or(0.25),
                        ev_f64(ev, "decay_sec").unwrap_or(1.8),
                    ),
                ))
            }
            "set_track_sample_reverse" => {
                const DEFAULT_SAMPLE_REVERSED: bool = true;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_sample_reverse_in_source(
                        code,
                        ev_str(ev, "track_id").unwrap_or("chop_1"),
                        ev_bool(ev, "reversed").unwrap_or(DEFAULT_SAMPLE_REVERSED),
                    ),
                ))
            }
            "set_track_macro_rack_mode" => {
                let tid = resolved_tid()?;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_macro_rack_mode_in_source(
                        code,
                        &tid,
                        ev_str(ev, "mode").unwrap_or("parallel"),
                    ),
                ))
            }
            "commit_touch_automation_envelope" => {
                let explicit_target = ev_str(ev, "target").filter(|s| !s.trim().is_empty());
                let p_name = ev_str(ev, "param_name").unwrap_or("cutoff");
                let target_owned = if let Some(t) = explicit_target {
                    tonalang::lens::track_stems::canonical_automation_target(t)
                } else if p_name.eq_ignore_ascii_case("bpm") || p_name.eq_ignore_ascii_case("tempo")
                {
                    String::from("bpm")
                } else {
                    let tid = resolved_tid()?;
                    alloc::format!("{tid}.{p_name}")
                };
                let specs: Vec<tonalang::lens::track_stems::SongAutomationPointSpec> = ev
                    .get("points")
                    .and_then(serde_json::Value::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let pair = item.as_array()?;
                                Some(tonalang::lens::track_stems::SongAutomationPointSpec {
                                    beat: pair.first()?.as_f64()?,
                                    value: pair.get(1)?.as_f64()?,
                                    curve_tag: pair
                                        .get(2)
                                        .and_then(serde_json::Value::as_str)
                                        .map(String::from),
                                })
                            })
                            .collect()
                    });
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::commit_touch_automation_envelope_with_curves_in_source(
                        code,
                        &target_owned,
                        &specs,
                    ),
                ))
            }
            "set_piano_roll_step_lock" => {
                const DEFAULT_U64_INDEX: u64 = 0;
                let seq_idx = ev
                    .get("seq_index")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(DEFAULT_U64_INDEX) as usize;
                let step_idx = ev
                    .get("step_index")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(DEFAULT_U64_INDEX) as usize;
                let param = ev_str(ev, "param_name").unwrap_or("cutoff");
                let val = ev_f64(ev, "value").unwrap_or(1200.0);
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_piano_roll_step_lock_in_source(
                        code, seq_idx, step_idx, param, val,
                    ),
                ))
            }
            "set_track_waveform" => {
                let tid = resolved_tid()?;
                let wave = ev_str(ev, "waveform").unwrap_or("#saw");
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::set_track_waveform_in_source(code, &tid, wave),
                ))
            }
            "slice_sample_to_drum_pattern" => {
                let svar = ev_str(ev, "sample_var").unwrap_or("chop");
                let count = ev
                    .get("slice_count")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(8) as usize;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::slice_sample_to_drum_pattern_in_source(
                        code, svar, count,
                    ),
                ))
            }
            "commit_xy_morph_pad" => {
                let tid = resolved_tid()?;
                let (x, y) = (
                    ev_f64(ev, "x").unwrap_or(0.5),
                    ev_f64(ev, "y").unwrap_or(0.5),
                );
                let ret = ev
                    .get("return_ms")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(100) as u32;
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::commit_xy_morph_pad_in_source(
                        code, &tid, x, y, ret,
                    ),
                ))
            }
            "update_video_out_stage" => {
                let updated = tonalang::lens::track_stems::update_video_out_stage_in_source(
                    code,
                    &tonalang::lens::track_stems::VideoOutStageUpdate {
                        var_name: ev_str(ev, "var_name").unwrap_or("stage"),
                        scene: ev_str(ev, "scene").unwrap_or("cyberpunk_tunnel"),
                        spectrum_mode: ev_str(ev, "spectrum_mode").unwrap_or("circular"),
                        scope_mode: ev_str(ev, "scope_mode").unwrap_or("lissajous"),
                        color_theme: ev_str(ev, "color_theme").unwrap_or("neon_cyan"),
                        mirror_mode: ev_str(ev, "mirror_mode").unwrap_or("kaleidoscope_4x"),
                        bloom: ev_f64(ev, "bloom").unwrap_or(0.5),
                        strobe: ev_f64(ev, "strobe").unwrap_or(0.0),
                    },
                );
                Some(self.apply_mutated_code(updated))
            }
            "capture_retroactive_midi" => {
                let tid = resolved_tid()?;
                let notes: Vec<(String, f64)> = ev
                    .get("notes")
                    .and_then(serde_json::Value::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let pair = item.as_array()?;
                                Some((
                                    String::from(pair.first()?.as_str()?),
                                    pair.get(1)?.as_f64()?,
                                ))
                            })
                            .collect()
                    });
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::capture_retroactive_midi_in_source(
                        code, &tid, &notes,
                    ),
                ))
            }
            "spawn_sample_chop" => {
                let inst_id = ev_str(ev, "instrument_id")
                    .or_else(|| ev_str(ev, "var_name"))
                    .unwrap_or("amen_chop");
                let file_name = ev_str(ev, "file_name")
                    .or_else(|| ev_str(ev, "sample_path"))
                    .unwrap_or("drum_break_120bpm.wav");
                let slice_count = ev
                    .get("slice_count")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(16) as usize;
                let resonance_q = ev_f64(ev, "resonance_q")
                    .or_else(|| ev_f64(ev, "resonance"))
                    .unwrap_or(0.35);
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::spawn_sample_chop_in_source(
                        code,
                        &tonalang::lens::track_stems::SampleChopSpawnParams {
                            instrument_id: inst_id,
                            file_name,
                            slice_count,
                            start_ratio: ev_f64(ev, "start_ratio").unwrap_or(0.0),
                            end_ratio: ev_f64(ev, "end_ratio").unwrap_or(1.0),
                            pitch_semitones: ev_f64(ev, "pitch_semitones").unwrap_or(0.0),
                            cutoff_hz: ev_f64(ev, "cutoff_hz").unwrap_or(5200.0),
                            resonance_q,
                            filter_mode: ev_str(ev, "filter_mode").unwrap_or("lpf"),
                        },
                    ),
                ))
            }
            "replace_sample_chop_steps" => {
                let inst_id = ev_str(ev, "instrument_id").unwrap_or("amen_chop");
                let step_tokens: Vec<String> = ev
                    .get("step_tokens")
                    .and_then(serde_json::Value::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    });
                Some(self.apply_mutated_code(
                    tonalang::lens::track_stems::replace_sample_chop_steps_in_source(
                        code,
                        inst_id,
                        &step_tokens,
                    ),
                ))
            }
            "update_sample_chop_params" => {
                let step_tokens: Vec<String> = ev
                    .get("step_tokens")
                    .and_then(serde_json::Value::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    });
                Some(
                    self.apply_mutated_code(
                        tonalang::lens::track_stems::update_sample_chop_parameters_in_source(
                            code,
                            &tonalang::lens::track_stems::SampleChopParamsUpdate {
                                instrument_id: ev_str(ev, "instrument_id").unwrap_or("amen_chop"),
                                sample_path: ev_str(ev, "sample_path").unwrap_or(""),
                                slice_count: ev
                                    .get("slice_count")
                                    .and_then(serde_json::Value::as_u64)
                                    .unwrap_or(16)
                                    as usize,
                                start_ratio: ev_f64(ev, "start_ratio").unwrap_or(0.0),
                                end_ratio: ev_f64(ev, "end_ratio").unwrap_or(1.0),
                                pitch_semitones: ev_f64(ev, "pitch_semitones").unwrap_or(0.0),
                                cutoff_hz: ev_f64(ev, "cutoff_hz").unwrap_or(5200.0),
                                resonance_q: ev_f64(ev, "resonance_q")
                                    .or_else(|| ev_f64(ev, "resonance"))
                                    .unwrap_or(0.35),
                                filter_mode: ev_str(ev, "filter_mode").unwrap_or(""),
                                fade_in_ratio: ev_f64(ev, "fade_in_ratio").unwrap_or(0.0),
                                fade_out_ratio: ev_f64(ev, "fade_out_ratio").unwrap_or(0.0),
                                update_bounds_comment: ev_bool(ev, "has_fade_bounds")
                                    .is_some_and(|flag| flag),
                                wrapped_step_tokens: &step_tokens,
                            },
                        ),
                    ),
                )
            }
            "apply_surgical_edit" => {
                let start = ev
                    .get("start_byte")
                    .and_then(serde_json::Value::as_u64)
                    .map(|n| n as usize);
                let end = ev
                    .get("end_byte")
                    .and_then(serde_json::Value::as_u64)
                    .map(|n| n as usize);
                if let (Some(s), Some(e), Some(r)) = (start, end, ev_str(ev, "replacement_text"))
                    && s <= e
                    && e <= code.len()
                    && code.is_char_boundary(s)
                    && code.is_char_boundary(e)
                {
                    let mut mutated = String::from(code);
                    mutated.replace_range(s..e, r);
                    Some(self.apply_mutated_code(mutated))
                } else {
                    Some((
                        crate::wasm_dtos::error_response_val("Invalid surgical edit byte range"),
                        false,
                    ))
                }
            }
            "apply_completion_item" => {
                const DEFAULT_U64_INDEX: u64 = 0;
                let cursor_byte = ev
                    .get("cursor_byte")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(DEFAULT_U64_INDEX) as usize;
                let (start, end, replacement_text, _) =
                    tonalang::lens::track_stems::resolve_completion_edit(
                        code,
                        cursor_byte,
                        ev_str(ev, "label").unwrap_or(""),
                        ev_str(ev, "kind").unwrap_or(""),
                    );
                let mut mutated = String::from(code);
                if start <= end
                    && end <= mutated.len()
                    && mutated.is_char_boundary(start)
                    && mutated.is_char_boundary(end)
                {
                    mutated.replace_range(start..end, &replacement_text);
                }
                Some(self.apply_mutated_code(mutated))
            }
            "assign_modulator" | "set_mod_depth" | "remove_modulator" => {
                let raw_tid = match ev.get("track_id") {
                    Some(serde_json::Value::String(s)) => s.clone(),
                    Some(serde_json::Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                let trimmed_tid = raw_tid.trim();
                let numeric_idx1 =
                    if !trimmed_tid.is_empty() && trimmed_tid.bytes().all(|b| b.is_ascii_digit()) {
                        match trimmed_tid.parse::<usize>() {
                            Ok(idx1) => Some(idx1),
                            Err(err) => {
                                tracing::debug!(
                                    "modulator track_id usize overflow '{trimmed_tid}': {err}"
                                );
                                None
                            }
                        }
                    } else {
                        None
                    };
                let ident = if let Some(idx1) = numeric_idx1
                    && idx1 >= 1
                    && let Some(inst) = lens.instruments.get(idx1 - 1)
                {
                    inst.instrument_id.clone()
                } else if !raw_tid.is_empty() {
                    resolve_script_track_ident(&raw_tid, lens, &self.core.state().tracks)
                } else if let Some(inst) = lens.instruments.first() {
                    inst.instrument_id.clone()
                } else {
                    String::from("track")
                };
                let param = ev_str(ev, "param_name").unwrap_or("cutoff");
                let depth = ev_f64(ev, "depth").unwrap_or(0.5);
                let mod_type = ev_str(ev, "modulator_type").unwrap_or("Lfo");
                let rate_hz = ev_f64(ev, "rate_hz").unwrap_or(2.0);
                let rate_expr = ev_str(ev, "rate_expr");
                let shape = ev_str(ev, "shape");
                let sidechain_source = ev_str(ev, "sidechain_source");
                let mutated = match event_kind {
                    "remove_modulator" => {
                        tonalang::lens::remove_modulator_lfo_from_source(code, &ident, Some(param))
                    }
                    "set_mod_depth" => tonalang::lens::update_modulator_depth_in_source(
                        code,
                        &ident,
                        Some(param),
                        depth,
                    ),
                    _ => tonalang::lens::track_stems::upsert_modulator_in_source(
                        code,
                        &tonalang::lens::track_stems::ModulatorUpsertSpec {
                            ident: &ident,
                            param,
                            modulator_type: mod_type,
                            rate_expr,
                            rate_hz,
                            shape,
                            depth,
                            sidechain_source,
                        },
                    ),
                };
                Some(self.apply_mutated_code(mutated))
            }
            "delete_automation_point" => {
                const DEFAULT_U64_INDEX: u64 = 0;
                let raw_tid = match ev.get("track_id") {
                    Some(serde_json::Value::String(s)) => s.clone(),
                    Some(serde_json::Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                let trimmed_tid = raw_tid.trim();
                let parsed_u32 =
                    if !trimmed_tid.is_empty() && trimmed_tid.bytes().all(|b| b.is_ascii_digit()) {
                        match trimmed_tid.parse::<u32>() {
                            Ok(id) => Some(id),
                            Err(err) => {
                                tracing::debug!(
                                    "automation track_id u32 overflow '{trimmed_tid}': {err}"
                                );
                                None
                            }
                        }
                    } else {
                        None
                    };
                let ident = if let Some(idx1) = parsed_u32
                    && idx1 >= 1
                    && let Some(inst) = lens.instruments.get((idx1 - 1) as usize)
                {
                    inst.instrument_id.clone()
                } else if !raw_tid.is_empty() {
                    resolve_script_track_ident(&raw_tid, lens, &self.core.state().tracks)
                } else if let Some(inst) = lens.instruments.first() {
                    inst.instrument_id.clone()
                } else {
                    self.core
                        .state()
                        .tracks
                        .iter()
                        .find(|t| !t.name.eq_ignore_ascii_case("master"))?
                        .name
                        .clone()
                };
                let tid = parsed_u32
                    .or_else(|| {
                        self.core
                            .state()
                            .tracks
                            .iter()
                            .find(|t| t.name.eq_ignore_ascii_case(&ident))
                            .map(|t| t.id.0)
                    })
                    .unwrap_or(1);
                let lane_id = ev
                    .get("lane_id")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(DEFAULT_U64_INDEX) as u32;
                let pt_idx = ev
                    .get("point_index")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(DEFAULT_U64_INDEX) as u32;
                let explicit_target = ev_str(ev, "target").filter(|s| !s.trim().is_empty());
                let explicit_param = ev_str(ev, "param_name").filter(|s| !s.trim().is_empty());
                let explicit_lane_id = ev
                    .get("lane_id")
                    .and_then(serde_json::Value::as_u64)
                    .map(|v| v as u32);
                let resolved_target = if let Some(t) = explicit_target {
                    Some(tonalang::lens::track_stems::canonical_automation_target(t))
                } else if let Some(p) = explicit_param {
                    let raw = if p.eq_ignore_ascii_case("bpm") || p.eq_ignore_ascii_case("tempo") {
                        String::from("bpm")
                    } else {
                        alloc::format!("{ident}.{p}")
                    };
                    Some(tonalang::lens::track_stems::canonical_automation_target(
                        &raw,
                    ))
                } else {
                    explicit_lane_id.map(|lid| resolve_lane_automation_target(&ident, lid, lens))
                };
                let mutated = if let Some(ref target_path) = resolved_target {
                    tonalang::lens::track_stems::delete_song_automation_point_by_target(
                        code,
                        target_path,
                        pt_idx as usize,
                    )
                } else {
                    tonalang::lens::delete_song_automation_point_in_source(
                        code,
                        &ident,
                        pt_idx as usize,
                    )
                };
                if mutated == code {
                    if let Err(err) = self.core.apply_intent(
                        tona_studio_protocol::intent::StudioIntent::DeleteAutomationPoint {
                            track_id: tona_studio_protocol::ids::TrackId(tid),
                            lane_id,
                            point_index: pt_idx,
                        },
                    ) {
                        tracing::warn!(
                            "execute_stem_and_mod_studio_event DeleteAutomationPoint error: {err}"
                        );
                    }
                } else {
                    if let Err(err) = self.validate_ui_mutated_candidate(&mutated) {
                        tracing::warn!(
                            error = %err,
                            "Rejected invalid delete_automation_point mutation"
                        );
                        return Some((crate::wasm_dtos::error_response_val(err), false));
                    }
                    let prev_lanes = self
                        .core
                        .state()
                        .find_track(tona_studio_protocol::ids::TrackId(tid))
                        .map(|t| t.automation_lanes.clone());
                    self.apply_mutated_code_state_only(mutated);
                    if let Some(track) = self
                        .core
                        .state_mut()
                        .find_track_mut(tona_studio_protocol::ids::TrackId(tid))
                        && let Some(lane) = track
                            .automation_lanes
                            .iter_mut()
                            .find(|l| l.lane_id == lane_id)
                        && (pt_idx as usize) < lane.points.len()
                    {
                        lane.points.remove(pt_idx as usize);
                        self.core.state_mut().slice_versions.bump_devices();
                        if let Some(prev) = prev_lanes {
                            self.core.attach_track_automation_lanes_undo(
                                tona_studio_protocol::ids::TrackId(tid),
                                prev,
                            );
                        }
                    }
                    self.sync_working_copy_to_jj_repo("Edit working copy");
                }
                Some(self.build_document_updated_response(true))
            }
            "add_warp_marker" | "move_warp_marker" | "remove_warp_marker" => {
                let tid = resolved_tid()?;
                let clip_id = ev_str(ev, "clip_id").unwrap_or("");
                let bpm = lens.bpm.max(20.0);
                let sample_rate_hz = ev_f64(ev, "sample_rate")
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or_else(|| {
                        let raw_sr = self.core.state().preferences.device.sample_rate;
                        if raw_sr > 0 {
                            f64::from(raw_sr)
                        } else {
                            48_000.0
                        }
                    });
                let specs: Vec<WarpMarkerPointSpec> = ev
                    .get("warp_markers")
                    .and_then(serde_json::Value::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let tgt = item
                                    .get("beat")
                                    .or_else(|| item.get("target_beat"))
                                    .and_then(serde_json::Value::as_f64)?;
                                let src =
                                    item.get("source_beat").and_then(serde_json::Value::as_f64);
                                let sf =
                                    item.get("sample_frame").and_then(serde_json::Value::as_i64);
                                let item_sr = item
                                    .get("sample_rate")
                                    .and_then(serde_json::Value::as_f64)
                                    .filter(|v| v.is_finite() && *v > 0.0)
                                    .unwrap_or(sample_rate_hz);
                                Some(resolve_wire_warp_marker_point(src, sf, tgt, bpm, item_sr))
                            })
                            .collect()
                    });
                match upsert_clip_warp_markers_ast(
                    code,
                    &tid,
                    clip_id,
                    ev_f64(ev, "clip_start_beat"),
                    ev_f64(ev, "clip_duration_beats"),
                    &specs,
                ) {
                    Ok(mutated) => Some(self.apply_mutated_code(mutated)),
                    Err(msg) => Some((crate::wasm_dtos::error_response_val(msg), false)),
                }
            }
            "set_clip_crossfade" => {
                let tid = resolved_tid()?;
                let spec = AdjacentClipCrossfadeSpec {
                    track_id: &tid,
                    outgoing_clip_id: ev_str(ev, "outgoing_clip_id").unwrap_or(""),
                    outgoing_start_beat: ev_f64(ev, "outgoing_start_beat"),
                    outgoing_fade_in_beats: ev_f64(ev, "outgoing_fade_in_beats").unwrap_or(0.0),
                    incoming_clip_id: ev_str(ev, "incoming_clip_id").unwrap_or(""),
                    incoming_start_beat: ev_f64(ev, "incoming_start_beat"),
                    incoming_fade_out_beats: ev_f64(ev, "incoming_fade_out_beats").unwrap_or(0.0),
                    crossfade_beats: ev_f64(ev, "crossfade_beats").unwrap_or(0.0),
                    curve_tag: ev_str(ev, "curve"),
                };
                match set_adjacent_clip_crossfade_ast(code, lens, &spec) {
                    Ok(mutated) => Some(self.apply_mutated_code(mutated)),
                    Err(msg) => Some((crate::wasm_dtos::error_response_val(msg), false)),
                }
            }
            "apply_device_preset" | "toggle_device_bypass" => {
                let mut delegated = match serde_json::from_value::<BridgeCommandRequest>(ev.clone())
                {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        tracing::debug!(
                            "Delegating {event_kind} event via fallback BridgeCommandRequest: {err}"
                        );
                        BridgeCommandRequest::default()
                    }
                };
                delegated.cmd = String::from(event_kind);
                if delegated.event.is_none() {
                    delegated.event = Some(ev.clone());
                }
                let code_snapshot = String::from(code);
                Some(self.execute_device_and_style_ast_command(
                    event_kind,
                    &code_snapshot,
                    &delegated,
                ))
            }
            "get_clip_warp_markers" => {
                let mut clip_warp_markers = BTreeMap::new();
                for entry in extract_all_clip_warp_markers_ast(code) {
                    let key = clip_warp_marker_state_key(&entry.track_id, entry.start_beat);
                    clip_warp_markers.insert(key, entry.markers);
                }
                let reply = ClipWarpMarkersBridgeReply {
                    status: "clip_warp_markers",
                    clip_warp_markers,
                };
                let val = serde_json::to_value(&reply).unwrap_or_else(|err| {
                    crate::wasm_dtos::error_response_val(alloc::format!(
                        "Failed serializing clip warp markers: {err}"
                    ))
                });
                Some((val, false))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_modulator_automation_and_scene_follow_action_source_sync() {
        let mut worker = WasmStudioWorker::new();
        let init_code = r#"bpm: 128
lead = PolySynth(waveform: #saw)
#intro 4bars {
    lead [C4 _ Eb4 _]
}
song {
    lead.gain 1: 0.25 5: 0.85
}
"#;
        worker.apply_mutated_code_verbatim(String::from(init_code));

        // 1. assign_modulator + set_mod_depth + remove_modulator
        let (_, m1) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "assign_modulator",
                    "track_id": "lead",
                    "param_name": "cutoff",
                    "modulator_type": "LFO",
                    "rate_hz": 4.0,
                    "depth": 0.4,
                })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(m1);
        assert!(
            worker
                .core
                .state()
                .code_text
                .contains("Lfo(rate: 4hz) * 0.4 -> lead.cutoff"),
            "expected LFO cable on cutoff, got:\n{}",
            worker.core.state().code_text
        );

        let (_, m2) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "set_mod_depth",
                    "track_id": "lead",
                    "param_name": "cutoff",
                    "depth": 0.75,
                })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(m2);
        assert!(
            worker
                .core
                .state()
                .code_text
                .contains("Lfo(rate: 4hz) * 0.75 -> lead.cutoff"),
            "expected updated LFO depth on cutoff, got:\n{}",
            worker.core.state().code_text
        );

        let (_, m3) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "remove_modulator",
                    "track_id": "lead",
                    "param_name": "cutoff",
                })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(m3);
        assert!(!worker.core.state().code_text.contains("-> lead.cutoff"));

        // 2. delete_automation_point with explicit target mutates exact song { ... } lane
        let (_, m4) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "delete_automation_point",
                    "track_id": "lead",
                    "target": "lead.gain",
                    "lane_id": 1,
                    "point_index": 0,
                })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(m4);
        assert!(!worker.core.state().code_text.contains("0.25"));
        assert!(worker.core.state().code_text.contains("0.85"));

        // 3. set_scene_follow_action mutates live { ... } in .tona source
        let (_, m5) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "set_scene_follow_action",
                    "scene_index": 0,
                    "action": "then stop",
                })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(m5);
        assert!(worker.core.state().code_text.contains("live {"));
        assert!(worker.core.state().code_text.contains("then stop"));
    }

    #[test]
    fn test_delete_automation_point_resolves_lane_id_without_target() {
        let mut worker = WasmStudioWorker::new();
        let init_code = r#"bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#intro 4bars {
    lead [C4 _ Eb4 _]
}
song {
    lead.cutoff 1: 400hz 5: 1600hz
    lead.gain 1: 0.25 5: 0.85
}
"#;
        worker.apply_mutated_code_verbatim(String::from(init_code));

        // lane_id 2 resolves to `lead.gain` (NOT the first `lead.*` row `lead.cutoff`).
        let (_, mutated) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "delete_automation_point",
                    "track_id": "lead",
                    "lane_id": 2,
                    "point_index": 0,
                })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(mutated);
        let after = &worker.core.state().code_text;
        assert!(
            after.contains("400hz") && (after.contains("1600hz") || after.contains("1.6khz")),
            "lead.cutoff lane must remain untouched when deleting lane_id=2 (gain), got:\n{after}"
        );
        assert!(
            !after.contains("0.25") && after.contains("0.85"),
            "lead.gain point 0 (0.25) must be deleted while 0.85 remains, got:\n{after}"
        );
    }

    #[test]
    fn ui_mutation_guard_rejects_broken_unknown_section_candidate_while_load_script_allows_typing()
    {
        let mut worker = WasmStudioWorker::new();
        let valid = tonalang::DEFAULT_INITIAL_SCRIPT;
        let (_, init_mutated) = worker.apply_mutated_code_verbatim(String::from(valid));
        assert!(init_mutated);

        let broken_missing_sections = r#"bpm: 128
kick = Drum(#kick)
sub = PolySynth(waveform: #sine)

song {
    #intro
    #drop
}
"#;
        let (resp_fmt, mutated_fmt) =
            worker.apply_mutated_code(String::from(broken_missing_sections));
        assert!(
            !mutated_fmt,
            "apply_mutated_code must reject UI mutation introducing Unknown section errors"
        );
        assert_eq!(resp_fmt["status"], "error");
        assert!(
            worker.core.state().code_text.contains("#vhs_intro 2bars")
                && worker.core.state().code_text.contains("#pump_groove 8bars"),
            "previous valid starter script must remain intact"
        );

        let (resp_verb, mutated_verb) =
            worker.apply_ui_mutated_code_verbatim(String::from(broken_missing_sections));
        assert!(
            !mutated_verb,
            "apply_ui_mutated_code_verbatim must reject UI mutation introducing Unknown section errors"
        );
        assert_eq!(resp_verb["status"], "error");
        assert!(worker.core.state().code_text.contains("#vhs_intro 2bars"));

        // Direct verbatim code typing (`load_script`) remains permissive so live diagnostics show.
        let (_, typed_mutated) =
            worker.apply_mutated_code_verbatim(String::from(broken_missing_sections));
        assert!(typed_mutated);
        assert!(!worker.core.state().code_text.contains("#vhs_intro 2bars"));

        // When starting from an already-broken script, UI mutations that add *more* errors are rejected.
        let even_more_broken = r#"bpm: 128
kick = Drum(#kick)
sub = PolySynth(waveform: #sine)

song {
    #intro
    #drop
    #missing_extra
}
"#;
        let (resp_more, mutated_more) = worker.apply_mutated_code(String::from(even_more_broken));
        assert!(
            !mutated_more,
            "UI mutation increasing compile error count on broken script must be rejected"
        );
        assert_eq!(resp_more["status"], "error");
    }

    #[test]
    fn crossfade_roundtrips_cleanly_through_wasm_undo_and_redo() {
        let mut worker = WasmStudioWorker::new();
        let two_section_script = "\
bpm: 124
root: C3
scale: #minor

hat = Drum(#hat_closed)

#intro 4bars {
    hat [x _ x _  x _ x _  x _ x _  x _ x _]
}

#drop 4bars {
    hat [x x x x  x x x x  x x x x  x x x x]
}

song {
    #intro
    #drop
}
";
        worker.apply_mutated_code_verbatim(String::from(two_section_script));
        let (_, applied) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "set_clip_crossfade",
                    "track_id": "hat",
                    "outgoing_clip_id": "hat_intro",
                    "outgoing_start_beat": 0.0,
                    "outgoing_fade_in_beats": 0.0,
                    "incoming_clip_id": "hat_drop",
                    "incoming_start_beat": 16.0,
                    "incoming_fade_out_beats": 0.0,
                    "crossfade_beats": 0.75,
                    "curve": "#equal_power",
                })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(applied);
        assert!(
            worker
                .core
                .state()
                .code_text
                .contains("crossfade: #equal_power")
        );

        let (_, undone) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({ "event_kind": "jj_undo" })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(undone);
        assert!(
            !worker
                .core
                .state()
                .code_text
                .contains("crossfade: #equal_power")
        );
        assert!(worker.core.state().code_text.contains("#intro 4bars"));

        let (_, redone) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({ "event_kind": "jj_redo" })),
                ..BridgeCommandRequest::default()
            },
            "proj",
        );
        assert!(redone);
        assert!(
            worker
                .core
                .state()
                .code_text
                .contains("crossfade: #equal_power")
        );
        assert!(worker.core.state().code_text.contains("0.75beats"));
    }
}
