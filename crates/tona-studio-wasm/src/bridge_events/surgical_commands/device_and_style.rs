//! Device chain, spawning, consolidation, style mutation, and agent AST commands.

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::server::SaveStatus;
use tonalang::lens::{
    cleanup_removed_fx_declaration,
    devices::{
        UserMacroSpec, extract_user_macros_from_source, remove_user_macro_from_source,
        rename_user_macro_in_source, upsert_user_macro_in_source,
    },
    mix::{
        route_track_to_bus_in_source, set_track_phase_invert_in_source,
        set_track_send_pre_fader_in_source, set_track_stereo_width_in_source,
    },
    sanitize_inserted_fx_source,
};

use super::super::{
    DEFAULT_INDEX, DEFAULT_SEMITONES, consolidate_selected_clips_in_source, ev_str,
    resolve_first_or_named_track_ident,
};
use crate::{bridge_commands::BridgeCommandRequest, worker::WasmStudioWorker};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedUserDevicePreset {
    name: String,
    device_type: String,
    args: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    description: String,
}

#[derive(Debug, Serialize)]
struct UserDevicePresetsResponseDto<'a> {
    status: &'a str,
    presets: Vec<PersistedUserDevicePreset>,
    saved: bool,
}

#[derive(Debug, Serialize)]
struct WasmAgentConfigRequiredReplyDto<'a> {
    status: &'static str,
    agent_status: &'static str,
    config_required: bool,
    is_error: bool,
    mode: &'a str,
    model: &'static str,
    revision: u64,
    reply: &'static str,
    agent_reply: &'static str,
    text: &'static str,
    proposed_patches: &'static [()],
    tool_trace: &'static [()],
}

#[derive(Debug, Clone, Deserialize)]
struct UpsertUserMacroPayload {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    old_name: Option<String>,
    #[serde(default)]
    new_name: Option<String>,
    #[serde(default)]
    value: Option<f64>,
    #[serde(default)]
    mappings: Vec<UserMacroMappingPayload>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct DeviceCommandEventFallback {
    #[serde(
        default,
        deserialize_with = "crate::bridge_commands::deserialize_opt_string_or_int"
    )]
    track_id: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::bridge_commands::deserialize_opt_u32_or_str"
    )]
    device_id: Option<u32>,
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    slot_index: Option<usize>,
    #[serde(default)]
    device_type: Option<String>,
    #[serde(default)]
    preset_args: Option<String>,
    #[serde(default)]
    args: Option<String>,
    #[serde(default)]
    bypassed: Option<bool>,
}

fn parse_device_event_fallback(req: &BridgeCommandRequest) -> DeviceCommandEventFallback {
    let Some(ev) = req.event.as_ref() else {
        return DeviceCommandEventFallback::default();
    };
    match serde_json::from_value::<DeviceCommandEventFallback>(ev.clone()) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::debug!("DeviceCommandEventFallback parse skipped: {err}");
            DeviceCommandEventFallback::default()
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct UserMacroMappingPayload {
    target: String,
    min: String,
    max: String,
}

impl WasmStudioWorker {
    pub(crate) fn execute_device_and_style_ast_command(
        &mut self,
        cmd: &str,
        code_snapshot: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        match cmd {
            "insert_effect" | "insert_effect_at_slot" => {
                const APPEND_DEVICE_SLOT_INDEX: usize = 1024;
                let lens = tonalang::lens::extract_document_lens(code_snapshot);
                let Some(instrument_id) = resolve_first_or_named_track_ident(
                    req.instrument_id.as_deref().or(req.target_id.as_deref()),
                    &lens,
                    &self.core.state().tracks,
                ) else {
                    return (
                        crate::wasm_dtos::error_response_val(
                            "No target track available for insert_effect",
                        ),
                        false,
                    );
                };
                let effect_module = req
                    .effect_module
                    .as_deref()
                    .or(req.module_type.as_deref())
                    .or(req.effect_id.as_deref())
                    .unwrap_or("Reverb");
                let has_explicit_slot =
                    req.slot_index.is_some() || req.cmd == "insert_effect_at_slot";
                let slot_index = req.slot_index.unwrap_or(APPEND_DEVICE_SLOT_INDEX);
                let canonical_fx_call = format!(
                    ".{}()",
                    tona_studio_core::intents::devices::canonical_fx_method_for_device_type(
                        effect_module
                    )
                );
                let res = if has_explicit_slot && slot_index < APPEND_DEVICE_SLOT_INDEX {
                    tonalang::lens::insert_device_in_chain(
                        code_snapshot,
                        &instrument_id,
                        &canonical_fx_call,
                        slot_index,
                    )
                    .or_else(|_err| {
                        tonalang::lens::insert_effect_into_chain(
                            code_snapshot,
                            &instrument_id,
                            effect_module,
                        )
                    })
                } else {
                    tonalang::lens::insert_effect_into_chain(
                        code_snapshot,
                        &instrument_id,
                        effect_module,
                    )
                    .or_else(|_err| {
                        tonalang::lens::insert_device_in_chain(
                            code_snapshot,
                            &instrument_id,
                            &canonical_fx_call,
                            slot_index,
                        )
                    })
                };
                match res {
                    Ok(edit) => {
                        let candidate = sanitize_inserted_fx_source(
                            code_snapshot,
                            &instrument_id,
                            effect_module,
                            edit,
                        );
                        self.apply_mutated_code(candidate)
                    }
                    Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                }
            }
            "remove_effect" => {
                let lens = tonalang::lens::extract_document_lens(code_snapshot);
                let Some(instrument_id) = resolve_first_or_named_track_ident(
                    req.instrument_id.as_deref().or(req.target_id.as_deref()),
                    &lens,
                    &self.core.state().tracks,
                ) else {
                    return (
                        crate::wasm_dtos::error_response_val(
                            "No target track available for remove_effect",
                        ),
                        false,
                    );
                };
                if req.slot_index == Some(0) {
                    return (
                        crate::wasm_dtos::error_response_val(
                            "Cannot remove the instrument generator at slot 0",
                        ),
                        false,
                    );
                }
                let effect_id = req
                    .effect_id
                    .as_deref()
                    .or(req.effect_module.as_deref())
                    .unwrap_or("");
                let res = if let Some(slot_one_based) = req.slot_index {
                    let fx_idx = slot_one_based.saturating_sub(1);
                    tonalang::lens::remove_device_from_chain(code_snapshot, &instrument_id, fx_idx)
                        .or_else(|_slot_err| {
                            tonalang::lens::remove_effect_from_chain(
                                code_snapshot,
                                &instrument_id,
                                effect_id,
                            )
                        })
                } else {
                    tonalang::lens::remove_effect_from_chain(
                        code_snapshot,
                        &instrument_id,
                        effect_id,
                    )
                    .or_else(|_err| {
                        tonalang::lens::remove_device_from_chain(
                            code_snapshot,
                            &instrument_id,
                            effect_id,
                        )
                    })
                    .or_else(|err| {
                        if effect_id.trim().is_empty() {
                            Err(err)
                        } else {
                            let canon =
                                tona_studio_core::intents::devices::canonical_fx_method_for_device_type(
                                    effect_id,
                                );
                            tonalang::lens::remove_device_from_chain(
                                code_snapshot,
                                &instrument_id,
                                canon.as_str(),
                            )
                        }
                    })
                };
                match res {
                    Ok(edit) => self.apply_mutated_code(cleanup_removed_fx_declaration(
                        edit.new_source,
                        effect_id,
                    )),
                    Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                }
            }
            "apply_device_preset" => {
                let fb = parse_device_event_fallback(req);
                let lens = tonalang::lens::extract_document_lens(code_snapshot);
                let raw_track = req
                    .track_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        req.instrument_id
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                    })
                    .or_else(|| req.track_id.as_deref().filter(|s| !s.trim().is_empty()))
                    .or_else(|| req.target_id.as_deref().filter(|s| !s.trim().is_empty()))
                    .or_else(|| fb.track_name.as_deref().filter(|s| !s.trim().is_empty()))
                    .or_else(|| fb.track_id.as_deref().filter(|s| !s.trim().is_empty()));
                let Some(instrument_id) =
                    resolve_first_or_named_track_ident(raw_track, &lens, &self.core.state().tracks)
                else {
                    return (
                        crate::wasm_dtos::error_response_val(
                            "No target track available for apply_device_preset",
                        ),
                        false,
                    );
                };
                let slot_index = req.slot_index.or(fb.slot_index).unwrap_or(DEFAULT_INDEX);
                let device_type = req
                    .device_type
                    .as_deref()
                    .or(req.module_type.as_deref())
                    .or(req.effect_module.as_deref())
                    .or(req.effect_id.as_deref())
                    .or(fb.device_type.as_deref())
                    .unwrap_or("");
                let preset_args = req
                    .preset_args
                    .as_deref()
                    .or(req.args.as_deref())
                    .or(req.args_code.as_deref())
                    .or(req.preset.as_deref())
                    .or(fb.preset_args.as_deref())
                    .or(fb.args.as_deref())
                    .unwrap_or("");
                let res = tonalang::lens::apply_device_preset_at_studio_slot(
                    code_snapshot,
                    &instrument_id,
                    slot_index,
                    device_type,
                    preset_args,
                );
                self.apply_surgical_result(res)
            }
            "toggle_device_bypass" => {
                const DEFAULT_BYPASSED: bool = true;
                let fb = parse_device_event_fallback(req);
                let bypassed = req.bypassed.or(fb.bypassed).unwrap_or(DEFAULT_BYPASSED);
                let device_id = req.device_id.or(fb.device_id);
                let inferred_track_from_dev = device_id.and_then(|did| {
                    let target = tona_studio_protocol::ids::DeviceId(did);
                    self.core
                        .state()
                        .tracks
                        .iter()
                        .find(|t| t.devices.iter().any(|d| d.id == target))
                        .map(|t| t.name.clone())
                        .or_else(|| (did >= 100).then(|| format!("{}", did / 100)))
                });
                let raw_track = req
                    .track_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        req.instrument_id
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                    })
                    .or_else(|| req.track_id.as_deref().filter(|s| !s.trim().is_empty()))
                    .or_else(|| req.target_id.as_deref().filter(|s| !s.trim().is_empty()))
                    .or_else(|| fb.track_name.as_deref().filter(|s| !s.trim().is_empty()))
                    .or_else(|| fb.track_id.as_deref().filter(|s| !s.trim().is_empty()))
                    .or(inferred_track_from_dev.as_deref());
                if code_snapshot.trim().is_empty()
                    && let Some(did) = device_id
                    && let Some((tid, cur_bypassed)) =
                        self.core.state().tracks.iter().find_map(|t| {
                            t.devices
                                .iter()
                                .find(|d| d.id == tona_studio_protocol::ids::DeviceId(did))
                                .map(|d| (t.id, d.bypassed))
                        })
                {
                    if cur_bypassed != bypassed
                        && let Err(err) = self.core.apply_intent(
                            tona_studio_protocol::intent::StudioIntent::ToggleDeviceBypass {
                                track_id: tid,
                                device_id: tona_studio_protocol::ids::DeviceId(did),
                            },
                        )
                    {
                        return (crate::wasm_dtos::error_response_val(err.to_string()), false);
                    }
                    self.sync_working_copy_to_jj_repo("Toggle device bypass");
                    return self.build_document_updated_response(cur_bypassed != bypassed);
                }
                let lens = tonalang::lens::extract_document_lens(code_snapshot);
                let Some(instrument_id) =
                    resolve_first_or_named_track_ident(raw_track, &lens, &self.core.state().tracks)
                else {
                    return (
                        crate::wasm_dtos::error_response_val(
                            "No target track available for toggle_device_bypass",
                        ),
                        false,
                    );
                };
                let explicit_slot = req.slot_index.or(fb.slot_index).or_else(|| {
                    let did = device_id?;
                    let target = tona_studio_protocol::ids::DeviceId(did);
                    self.core
                        .state()
                        .tracks
                        .iter()
                        .find(|t| t.name.eq_ignore_ascii_case(&instrument_id))
                        .and_then(|t| t.devices.iter().position(|d| d.id == target))
                        .or_else(|| Some(((did % 100).saturating_sub(1)) as usize))
                });
                let device_hint = req
                    .device_type
                    .as_deref()
                    .or(req.effect_id.as_deref())
                    .or(req.effect_module.as_deref())
                    .or(fb.device_type.as_deref());
                let res = if let Some(slot_idx) = explicit_slot {
                    tonalang::lens::toggle_device_bypass_at_studio_slot(
                        code_snapshot,
                        &instrument_id,
                        slot_idx,
                        device_hint,
                        bypassed,
                    )
                } else if let Some(effect_id) = device_hint.filter(|s| !s.trim().is_empty()) {
                    tonalang::lens::toggle_device_bypass(
                        code_snapshot,
                        &instrument_id,
                        effect_id,
                        bypassed,
                    )
                } else {
                    tonalang::lens::toggle_device_bypass_at_studio_slot(
                        code_snapshot,
                        &instrument_id,
                        0,
                        None,
                        bypassed,
                    )
                };
                self.apply_surgical_result(res)
            }
            "reorder_device_in_chain" | "reorder_device" => {
                let lens = tonalang::lens::extract_document_lens(code_snapshot);
                let Some(instrument_id) = resolve_first_or_named_track_ident(
                    req.instrument_id.as_deref().or(req.target_id.as_deref()),
                    &lens,
                    &self.core.state().tracks,
                ) else {
                    return (
                        crate::wasm_dtos::error_response_val(
                            "No target track available for reorder_device",
                        ),
                        false,
                    );
                };
                let from_index = req.from_index.or(req.from_idx).unwrap_or(DEFAULT_INDEX);
                let to_index = req
                    .to_index
                    .or(req.to_idx)
                    .or(req.slot_index)
                    .unwrap_or(DEFAULT_INDEX);
                self.apply_surgical_result(tonalang::lens::reorder_device_in_chain(
                    code_snapshot,
                    &instrument_id,
                    from_index,
                    to_index,
                ))
            }
            "save_user_device_preset"
            | "delete_user_device_preset"
            | "list_user_device_presets" => self.handle_user_device_preset_command(cmd, req),
            "upsert_user_macro" | "rename_user_macro" | "remove_user_macro" => {
                self.handle_user_macro_command(cmd, code_snapshot, req)
            }
            "route_track_to_bus"
            | "set_track_stereo_width"
            | "set_track_phase_invert"
            | "set_track_send_pre_fader" => {
                self.handle_extended_mixer_routing_command(cmd, code_snapshot, req)
            }
            "spawn_instrument" => self.execute_spawn_instrument_command(req),
            "spawn_sample_chop" => {
                let var_name = req
                    .var_name
                    .as_deref()
                    .or(req.instrument_id.as_deref())
                    .or(req.new_name.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("chop_1");
                let file_name = req
                    .sample_path
                    .as_deref()
                    .or(req.sample_name.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("drum_break_120bpm.wav");
                let slice_count = req.slice_count.filter(|&n| n > 0).unwrap_or(16);
                let mutated = tonalang::lens::track_stems::spawn_sample_chop_in_source(
                    code_snapshot,
                    &tonalang::lens::track_stems::SampleChopSpawnParams {
                        instrument_id: var_name,
                        file_name,
                        slice_count,
                        start_ratio: 0.0,
                        end_ratio: 1.0,
                        pitch_semitones: 0.0,
                        cutoff_hz: 5200.0,
                        resonance_q: 0.35,
                        filter_mode: "lpf",
                    },
                );
                self.apply_mutated_code(mutated)
            }
            "audition_sample_slice" => {
                let inst_or_sample = req
                    .sample_name
                    .as_deref()
                    .or(req.sample_path.as_deref())
                    .or(req.instrument_id.as_deref())
                    .unwrap_or("chop_1");
                let slice_index = req.slice_index.unwrap_or(DEFAULT_INDEX);
                let slice_count = req.slice_count.unwrap_or(16).max(1);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletPlaySampleSliceCmd {
                    msg_type: "play_sample_slice",
                    sample_name: inst_or_sample,
                    slice_index: slice_index as u64,
                    slice_count: slice_count as u64,
                    start_ratio: 0.0,
                    end_ratio: 1.0,
                    duration_sec: f64::from(req.duration_seconds.unwrap_or(0.25)),
                    pitch_semitones: f64::from(req.semitones.unwrap_or(DEFAULT_SEMITONES)),
                    cutoff_hz: 6500.0,
                    resonance_q: 1.5,
                    velocity: f64::from(req.velocity.unwrap_or(0.9)),
                    repeat_count: 1,
                    is_reversed: false,
                    filter_type: "lowpass",
                });
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::AuditionSliceOkDto {
                        status: "ok",
                        instrument_id: inst_or_sample,
                        slice_index,
                    }),
                    false,
                )
            }
            "consolidate_clips" => {
                let lens = tonalang::lens::extract_document_lens(code_snapshot);
                let Some(ident) = resolve_first_or_named_track_ident(
                    req.track_id.as_deref().or(req.instrument_id.as_deref()),
                    &lens,
                    &self.core.state().tracks,
                ) else {
                    return self.build_document_updated_response(false);
                };
                let clip_ids = req.clip_ids.as_deref().unwrap_or(&[]);
                let explicit_dur = req
                    .new_duration_beats
                    .or_else(|| req.duration_beats.map(f64::from));
                let end_beat = req
                    .end_beat
                    .or_else(|| req.start_beat.zip(explicit_dur).map(|(s, d)| s + d));
                match tonalang::lens::workspace::consolidate_track_clips_in_source(
                    code_snapshot,
                    &ident,
                    clip_ids,
                    req.start_beat,
                    end_beat,
                    &lens,
                ) {
                    Ok(mutated) => self.apply_mutated_code(mutated),
                    Err(midi_err) => {
                        let render_sr = req
                            .sample_rate
                            .unwrap_or_else(|| self.core.state().preferences.device.sample_rate)
                            .max(8_000);
                        let bank = self.hydrated_sample_bank_for_render(render_sr);
                        match tonalang::evaluator::consolidate_and_freeze::consolidate_audio_or_mixed_clips_with_samples(
                            code_snapshot,
                            &ident,
                            clip_ids,
                            req.start_beat,
                            end_beat,
                            render_sr,
                            &bank,
                        ) {
                            Ok(rendered) => {
                                if let Err(reg_err) = self.register_sample_wav_bytes(
                                    &rendered.wav_path,
                                    &rendered.wav_bytes,
                                    true,
                                ) {
                                    tracing::warn!(
                                        track = %ident,
                                        path = %rendered.wav_path,
                                        error = %reg_err,
                                        "consolidate_clips CAS registration failed"
                                    );
                                    return (crate::wasm_dtos::error_response_val(reg_err), false);
                                }
                                self.apply_mutated_code(rendered.new_source)
                            }
                            Err(render_err) => {
                                tracing::debug!(
                                    track = %ident,
                                    midi_error = %midi_err,
                                    render_error = %render_err,
                                    "consolidate_clips surgical command fallback"
                                );
                                if midi_err.contains("distinct or non-contiguous audio clips") {
                                    (crate::wasm_dtos::error_response_val(render_err), false)
                                } else if let Some(mutated) = consolidate_selected_clips_in_source(
                                    code_snapshot,
                                    &ident,
                                    clip_ids,
                                    req.start_beat,
                                    req.end_beat,
                                    explicit_dur,
                                    &lens,
                                ) {
                                    self.apply_mutated_code(mutated)
                                } else {
                                    self.build_document_updated_response(false)
                                }
                            }
                        }
                    }
                }
            }
            "jj_undo" | "undo" => self.execute_undo_or_redo(false),
            "redo" | "jj_redo" => self.execute_undo_or_redo(true),
            "set_scale" => {
                let ev_root = req.event.as_ref().and_then(|e| ev_str(e, "root"));
                let ev_scale = req.event.as_ref().and_then(|e| ev_str(e, "scale"));
                let root = ev_root
                    .or(req.note_name.as_deref())
                    .or(req.var_name.as_deref())
                    .or(req.target_id.as_deref())
                    .unwrap_or("C");
                let scale = ev_scale
                    .or(req.new_tag.as_deref())
                    .or(req.state.as_deref())
                    .or(req.unit.as_deref())
                    .unwrap_or("minor");
                let mutated = tonalang::lens::update_scale_in_source(code_snapshot, root, scale);
                self.apply_mutated_code(mutated)
            }
            "bake_punch_in_fx" => {
                let target_id = req
                    .target_id
                    .as_deref()
                    .or(req.instrument_id.as_deref())
                    .unwrap_or("master");
                let res = tonalang::lens::bake_punch_in_fx(
                    code_snapshot,
                    target_id,
                    req.fx_method.as_deref().unwrap_or("stutter"),
                    req.args_code.as_deref().unwrap_or(""),
                    req.section_idx.or(req.section_index),
                );
                self.apply_surgical_result(res)
            }
            "mutate_track_style" | "preview_style_mutation" => {
                let mutation = tonalang::StyleMutation {
                    humanize_pct: req.humanize_pct.unwrap_or(0.15).clamp(0.0, 1.0),
                    harmonic_tension_pct: req.harmonic_tension_pct.unwrap_or(0.30).clamp(0.0, 1.0),
                    strum_ms: req.strum_ms.unwrap_or(10.0).clamp(0.0, 50.0),
                    euclidean_density: req.euclidean_density.unwrap_or(5).clamp(1, 16),
                    syncopation_pct: req.syncopation_pct.unwrap_or(0.25).clamp(0.0, 1.0),
                };
                match tonalang::AgentBootstrapper::new()
                    .mutate_track_style(code_snapshot, &mutation)
                {
                    Ok(mutated) => {
                        if req.cmd == "preview_style_mutation" {
                            (
                                crate::wasm_dtos::to_json_val(
                                    &crate::wasm_dtos::PreviewStyleMutationDto {
                                        status: "document_updated",
                                        code: mutated.clone(),
                                        source: mutated,
                                        revision: self.core.state().revision.0,
                                    },
                                ),
                                false,
                            )
                        } else {
                            self.apply_mutated_code(mutated)
                        }
                    }
                    Err(message) => (crate::wasm_dtos::error_response_val(message), false),
                }
            }
            "bounce_in_place" | "bounce_clip_in_place" => {
                let mut bounce_req = req.clone();
                bounce_req.event = Some(crate::wasm_dtos::to_json_val(
                    &crate::wasm_dtos::BounceInPlaceEventDto {
                        event_kind: "bounce_in_place",
                        track_id: req.track_id.as_deref().or(req.instrument_id.as_deref()),
                        start_beat: req.start_beat,
                        duration_beats: req.duration_beats,
                    },
                ));
                self.execute_dispatch_studio_event(&bounce_req)
            }
            "run_co_producer_agent" | "submit_agent_prompt" | "send_agent_prompt" => {
                self.handle_wasm_agent_prompt(req.event.as_ref(), req)
            }
            other => {
                if let Some(res) =
                    self.execute_extended_studio_action(other, req.event.as_ref(), req)
                {
                    res
                } else if let Some(res) = self.execute_export_or_import_command(req) {
                    res
                } else {
                    (
                        crate::wasm_dtos::error_response_val(format!(
                            "Unknown studio bridge command: {other}"
                        )),
                        false,
                    )
                }
            }
        }
    }

    pub(crate) fn handle_wasm_agent_prompt(
        &self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let prompt = req
            .prompt
            .as_deref()
            .or_else(|| ev.and_then(|e| ev_str(e, "prompt").or_else(|| ev_str(e, "text"))))
            .unwrap_or("")
            .trim();
        let mode = req
            .mode
            .as_deref()
            .or_else(|| ev.and_then(|e| ev_str(e, "mode")))
            .unwrap_or("Compose");
        if !prompt.is_empty() && req.cmd == "run_co_producer_agent" {
            let guidance = Self::AGENT_CONFIG_REQUIRED_GUIDANCE;
            return (
                crate::wasm_dtos::to_json_val(&WasmAgentConfigRequiredReplyDto {
                    status: "config_required",
                    agent_status: "config_required",
                    config_required: true,
                    is_error: false,
                    mode,
                    model: "unconfigured",
                    revision: self.core.state().revision.0,
                    reply: guidance,
                    agent_reply: guidance,
                    text: guidance,
                    proposed_patches: &[],
                    tool_trace: &[],
                }),
                false,
            );
        }
        let err_msg = if prompt.is_empty() {
            "Diagnostic error: Agent prompt cannot be empty."
        } else {
            "LLM endpoint unreachable in offline WASM worker"
        };
        (
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::AgentErrorReplyDto {
                status: "error",
                is_error: true,
                agent_status: "error",
                mode,
                revision: self.core.state().revision.0,
                error: err_msg,
                message: err_msg,
                reply: err_msg,
            }),
            false,
        )
    }

    fn handle_user_device_preset_command(
        &mut self,
        cmd: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let existing_json = self.load_user_device_presets_json();
        let mut presets: Vec<PersistedUserDevicePreset> = match serde_json::from_str(&existing_json)
        {
            Ok(list) => list,
            Err(err) => {
                tracing::warn!("Failed parsing stored user_device_presets: {err}");
                Vec::new()
            }
        };
        if cmd == "list_user_device_presets" {
            return (
                crate::wasm_dtos::to_json_val(&UserDevicePresetsResponseDto {
                    status: "ok",
                    presets,
                    saved: false,
                }),
                false,
            );
        }
        let preset_name = req
            .preset
            .as_deref()
            .or(req.new_name.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "name")))
            .unwrap_or("")
            .trim();
        let device_type = req
            .module_type
            .as_deref()
            .or(req.effect_module.as_deref())
            .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "device_type")))
            .unwrap_or("")
            .trim();
        if preset_name.is_empty() || device_type.is_empty() {
            return (
                crate::wasm_dtos::error_response_val("Preset name and device_type are required"),
                false,
            );
        }
        if cmd == "save_user_device_preset" {
            let args = req
                .args_code
                .as_deref()
                .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "args")))
                .unwrap_or("")
                .trim();
            let entry = PersistedUserDevicePreset {
                name: String::from(preset_name),
                device_type: String::from(device_type),
                args: String::from(args),
                category: String::from("User"),
                description: String::from("User saved preset"),
            };
            if let Some(existing) = presets.iter_mut().find(|p| {
                p.name.eq_ignore_ascii_case(preset_name)
                    && p.device_type.eq_ignore_ascii_case(device_type)
            }) {
                *existing = entry;
            } else {
                presets.push(entry);
            }
        } else {
            presets.retain(|p| {
                !(p.name.eq_ignore_ascii_case(preset_name)
                    && p.device_type.eq_ignore_ascii_case(device_type))
            });
        }
        let serialized = match serde_json::to_string(&presets) {
            Ok(s) => s,
            Err(err) => {
                return (
                    crate::wasm_dtos::error_response_val(format!(
                        "Failed to serialize user device presets: {err}"
                    )),
                    false,
                );
            }
        };
        match self.persist_user_device_presets_json(&serialized) {
            SaveStatus::Error { message } => (crate::wasm_dtos::error_response_val(message), false),
            _ => (
                crate::wasm_dtos::to_json_val(&UserDevicePresetsResponseDto {
                    status: "ok",
                    presets,
                    saved: true,
                }),
                true,
            ),
        }
    }

    fn handle_user_macro_command(
        &mut self,
        cmd: &str,
        code_snapshot: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let payload: UpsertUserMacroPayload = match req.event.as_ref() {
            Some(ev) => match serde_json::from_value(ev.clone()) {
                Ok(p) => p,
                Err(err) => {
                    return (
                        crate::wasm_dtos::error_response_val(format!(
                            "Invalid macro payload: {err}"
                        )),
                        false,
                    );
                }
            },
            None => UpsertUserMacroPayload {
                name: req.var_name.clone().or_else(|| req.new_name.clone()),
                old_name: req.var_name.clone(),
                new_name: req.new_name.clone(),
                value: req.new_value,
                mappings: Vec::new(),
            },
        };
        let res = match cmd {
            "upsert_user_macro" => {
                let name = String::from(
                    payload
                        .name
                        .as_deref()
                        .or(req.var_name.as_deref())
                        .unwrap_or(""),
                );
                let mut mappings: Vec<(String, String, String)> = payload
                    .mappings
                    .into_iter()
                    .map(|m| (m.target, m.min, m.max))
                    .collect();
                if mappings.is_empty()
                    && let Some(existing) = extract_user_macros_from_source(code_snapshot)
                        .into_iter()
                        .find(|m| m.name.eq_ignore_ascii_case(name.trim()))
                {
                    mappings = existing.mappings;
                }
                upsert_user_macro_in_source(
                    code_snapshot,
                    &UserMacroSpec {
                        name,
                        value: payload.value.or(req.new_value).unwrap_or(0.5),
                        mappings,
                    },
                )
            }
            "rename_user_macro" => {
                let old_name = payload
                    .old_name
                    .as_deref()
                    .or(payload.name.as_deref())
                    .or(req.var_name.as_deref())
                    .unwrap_or("");
                let new_name = payload
                    .new_name
                    .as_deref()
                    .or(req.new_name.as_deref())
                    .unwrap_or("");
                rename_user_macro_in_source(code_snapshot, old_name, new_name)
            }
            _ => {
                let name = payload
                    .name
                    .as_deref()
                    .or(req.var_name.as_deref())
                    .unwrap_or("");
                remove_user_macro_from_source(code_snapshot, name)
            }
        };
        match res {
            Ok(mutated) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }

    fn handle_extended_mixer_routing_command(
        &mut self,
        cmd: &str,
        code_snapshot: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let lens = tonalang::lens::extract_document_lens(code_snapshot);
        let Some(track_ident) = resolve_first_or_named_track_ident(
            req.track_id
                .as_deref()
                .or(req.instrument_id.as_deref())
                .or(req.target_id.as_deref()),
            &lens,
            &self.core.state().tracks,
        ) else {
            return (
                crate::wasm_dtos::error_response_val("No target track available for mixer routing"),
                false,
            );
        };
        let res = match cmd {
            "route_track_to_bus" => {
                let bus = req
                    .new_name
                    .as_deref()
                    .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "bus")))
                    .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "output_bus")));
                route_track_to_bus_in_source(code_snapshot, &track_ident, bus)
            }
            "set_track_stereo_width" => {
                let width = req
                    .new_value
                    .or_else(|| {
                        req.event
                            .as_ref()
                            .and_then(|e| e.get("width").and_then(serde_json::Value::as_f64))
                    })
                    .unwrap_or(1.0);
                set_track_stereo_width_in_source(code_snapshot, &track_ident, width)
            }
            "set_track_phase_invert" => {
                let inverted = req
                    .event
                    .as_ref()
                    .and_then(|e| e.get("inverted").and_then(serde_json::Value::as_bool))
                    .or_else(|| req.new_value.map(|v| v >= 0.5))
                    .is_some_and(|flag| flag);
                set_track_phase_invert_in_source(code_snapshot, &track_ident, inverted)
            }
            _ => {
                let send_bus = req
                    .target_id
                    .as_deref()
                    .or_else(|| req.event.as_ref().and_then(|e| ev_str(e, "send_bus")))
                    .unwrap_or("send_1");
                let pre_fader = req
                    .event
                    .as_ref()
                    .and_then(|e| e.get("pre_fader").and_then(serde_json::Value::as_bool))
                    .or_else(|| req.new_value.map(|v| v >= 0.5))
                    .is_some_and(|flag| flag);
                set_track_send_pre_fader_in_source(code_snapshot, &track_ident, send_bus, pre_fader)
            }
        };
        match res {
            Ok(mutated) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }
}
