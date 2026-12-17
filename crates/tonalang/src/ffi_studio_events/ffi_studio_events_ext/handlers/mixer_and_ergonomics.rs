//! Native FFI handlers for `M39.5` extended mixer/device-ergonomics commands and
//! `M39.6` timeline & track-ergonomics domain events, sharing 100% Rust SSOT with WASM.

use crate::{
    ffi::{StudioBridgeResponse, StudioInnerState},
    ffi_studio_state::{
        PersistedUserDevicePreset, StudioDomainEvent, apply_new_source_and_persist,
        handle_delete_user_song_preset, handle_save_user_song_preset, load_user_device_presets,
        load_user_song_presets, persist_rendered_wav_into_state, persist_user_device_presets,
        purge_retired_wav_from_state,
    },
    ffi_workspace_ext::resolve_script_track_ident,
    lens::{
        arrangement_and_fx::chain_mutations::{
            FxPinMode, duplicate_track_in_source, group_tracks_into_folder_bus_in_source,
            reorder_track_in_source, swap_track_instrument_with_pin_in_source,
            track_ergonomics::{freeze_track_with_rendered_stem, unfreeze_track_with_retired_path},
        },
        devices::{
            UserMacroSpec, extract_user_macros_from_source, remove_user_macro_from_source,
            rename_user_macro_in_source, upsert_user_macro_in_source,
        },
        mix::{
            route_track_to_bus_in_source, set_track_phase_invert_in_source,
            set_track_send_pre_fader_in_source, set_track_stereo_width_in_source,
        },
        modulators::{
            AdjacentClipCrossfadeSpec, WarpMarkerPointSpec, resolve_wire_warp_marker_point,
            set_adjacent_clip_crossfade_ast, upsert_clip_warp_markers_ast,
        },
        workspace::{
            create_empty_lane_clip_in_source, delete_song_meter_change_in_source,
            upsert_song_meter_change_in_source,
        },
    },
};

fn resolve_target_track_ident(state: &StudioInnerState, raw_track_id: &str) -> Option<String> {
    let trimmed = raw_track_id.trim();
    if !trimmed.is_empty() {
        let resolved = resolve_script_track_ident(trimmed, &state.lens);
        if !resolved.trim().is_empty() {
            return Some(resolved);
        }
    }
    state
        .active_track_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| resolve_script_track_ident(s, &state.lens))
        .or_else(|| {
            state
                .lens
                .instruments
                .first()
                .map(|inst| inst.instrument_id.clone())
        })
}

fn validate_verbatim_candidate_source(
    state: &mut StudioInnerState,
    source: &str,
) -> Result<(), String> {
    crate::ffi_studio_events::hydrate_missing_cas_samples_into_runtime(state);
    let compiled = crate::ffi::compile_studio_source(state, source);
    if let Some(d) = compiled
        .diagnostics
        .iter()
        .find(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
    {
        return Err(format!(
            "Verbatim source rejected (compile {}:{}): {}",
            d.line, d.column, d.message
        ));
    }
    if compiled.graph.is_none() {
        return Err(String::from(
            "Verbatim source rejected: failed to produce a valid compiled graph",
        ));
    }
    Ok(())
}

fn apply_verbatim_validated_source(
    state: &mut StudioInnerState,
    updated_source: String,
    description: &str,
) -> StudioBridgeResponse {
    if state.workspace_files.is_empty() {
        state.workspace_files = crate::lens::workspace_files_from_source(&state.source);
    }
    if let Err(message) = validate_verbatim_candidate_source(state, &updated_source) {
        tracing::warn!("Rejecting invalid verbatim source mutation: {message}");
        return StudioBridgeResponse::Error { message };
    }
    match crate::workspace::lanes::explode_into_lane_files(&updated_source) {
        Ok(lane_ws) => {
            for lane in &lane_ws.lanes {
                state
                    .workspace
                    .track_sources
                    .insert(lane.track.clone(), lane.source.clone());
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Failed to explode mutated workspace into track_sources");
        }
    }
    apply_new_source_and_persist(state, updated_source, true, description)
}

fn parse_meter_pair(numerator: u8, denominator: u8, time_signature: Option<&str>) -> (u8, u8) {
    if let Some(sig) = time_signature
        && let Some((n_s, d_s)) = sig.trim().split_once('/')
    {
        let parsed_n = match n_s.trim().parse::<u8>() {
            Ok(v) => v,
            Err(err) => {
                tracing::debug!(sig, error = %err, "Invalid numerator in time_signature");
                numerator
            }
        };
        let parsed_d = match d_s.trim().parse::<u8>() {
            Ok(v) => v,
            Err(err) => {
                tracing::debug!(sig, error = %err, "Invalid denominator in time_signature");
                denominator
            }
        };
        return (parsed_n.clamp(1, 32), parsed_d.clamp(1, 32));
    }
    (numerator.clamp(1, 32), denominator.clamp(1, 32))
}

pub fn handle_consolidate_selection_m40(
    state: &mut StudioInnerState,
    track_id: Option<String>,
    clip_id: Option<String>,
    mut clip_ids: Vec<String>,
    start_beat: Option<f64>,
    duration_beats: Option<f64>,
) -> StudioBridgeResponse {
    if let Some(c) = clip_id.filter(|s| !s.trim().is_empty())
        && !clip_ids.iter().any(|existing| existing == &c)
    {
        clip_ids.insert(0, c);
    }
    let explicit_tid = track_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(req_tid) = explicit_tid {
        let resolved = resolve_script_track_ident(req_tid, &state.lens);
        if !state
            .lens
            .instruments
            .iter()
            .any(|i| i.instrument_id.eq_ignore_ascii_case(&resolved))
        {
            return StudioBridgeResponse::Error {
                message: format!("Track '{req_tid}' not found in script"),
            };
        }
    }
    let Some(ident) = resolve_target_track_ident(state, explicit_tid.unwrap_or("")) else {
        return StudioBridgeResponse::Error {
            message: String::from("No target track available for consolidate_selection"),
        };
    };
    let end_beat = start_beat.zip(duration_beats).map(|(s, d)| s + d);
    match crate::lens::workspace::consolidate_track_clips_in_source(
        &state.source,
        &ident,
        &clip_ids,
        start_beat,
        end_beat,
        &state.lens,
    ) {
        Ok(mutated) => apply_new_source_and_persist(
            state,
            mutated,
            true,
            &format!("Consolidate clips on {ident}"),
        ),
        Err(midi_err) => {
            crate::ffi_studio_events::hydrate_missing_cas_samples_into_runtime(state);
            let active_sr = (state.runtime.sample_rate.round() as u32).max(44_100);
            let search_dirs = [state.storage_dir.clone()];
            let rendered_res = crate::runtime::sampler_loader::with_session_sample_search_dirs(
                &search_dirs,
                || {
                    crate::evaluator::bounce::consolidate_audio_or_mixed_clips_with_samples(
                        &state.source,
                        &ident,
                        &clip_ids,
                        start_beat,
                        end_beat,
                        active_sr,
                        state.runtime.sample_bank.iter(),
                    )
                },
            );
            match rendered_res {
                Ok(rendered) => {
                    if let Err(io_err) = persist_rendered_wav_into_state(
                        state,
                        &rendered.cas_path,
                        &rendered.wav_path,
                        &rendered.sha256_hex,
                        &rendered.wav_bytes,
                    ) {
                        tracing::warn!(track = %ident, error = %io_err, "Consolidate WAV persistence failed");
                        return StudioBridgeResponse::Error { message: io_err };
                    }
                    apply_new_source_and_persist(
                        state,
                        rendered.new_source,
                        true,
                        &format!(
                            "Consolidate audio clips on {ident} -> {}",
                            rendered.wav_path
                        ),
                    )
                }
                Err(render_err) => {
                    tracing::warn!(
                        track = %ident,
                        midi_error = %midi_err,
                        render_error = %render_err,
                        "Consolidate failed; leaving source untouched"
                    );
                    StudioBridgeResponse::Error {
                        message: render_err,
                    }
                }
            }
        }
    }
}

pub fn handle_mixer_and_ergonomics_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> Option<StudioBridgeResponse> {
    match event {
        StudioDomainEvent::ConsolidateSelection {
            track_id,
            clip_id,
            clip_ids,
            start_beat,
            duration_beats,
        } => Some(handle_consolidate_selection_m40(
            state,
            track_id,
            clip_id,
            clip_ids,
            start_beat,
            duration_beats,
        )),
        StudioDomainEvent::RouteTrackToBus(
            crate::ffi_studio_state::domain_events::RouteTrackToBusEventPayload {
                track_id,
                new_name,
            },
        ) => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for route_track_to_bus"),
                });
            };
            match route_track_to_bus_in_source(&state.source, &ident, new_name.as_deref()) {
                Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    mutated,
                    &format!("Route track {ident} to bus"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackStereoWidth(
            crate::ffi_studio_state::domain_events::SetTrackStereoWidthEventPayload {
                track_id,
                width,
            },
        ) => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for set_track_stereo_width"),
                });
            };
            match set_track_stereo_width_in_source(&state.source, &ident, width) {
                Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    mutated,
                    &format!("Set track {ident} stereo width"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackPhaseInvert(
            crate::ffi_studio_state::domain_events::SetTrackPhaseInvertEventPayload {
                track_id,
                inverted,
                new_value,
            },
        ) => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for set_track_phase_invert"),
                });
            };
            let flag = inverted
                .or_else(|| new_value.map(|v| v >= 0.5))
                .is_some_and(|v| v);
            match set_track_phase_invert_in_source(&state.source, &ident, flag) {
                Ok(mutated) => Some(apply_verbatim_validated_source(
                    state,
                    mutated,
                    &format!("Set track {ident} phase invert"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackSendPreFader(
            crate::ffi_studio_state::domain_events::SetTrackSendPreFaderEventPayload {
                track_id,
                send_bus,
                pre_fader,
                new_value,
            },
        ) => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for set_track_send_pre_fader"),
                });
            };
            let bus = if send_bus.trim().is_empty() {
                "send_1"
            } else {
                send_bus.trim()
            };
            let flag = pre_fader
                .or_else(|| new_value.map(|v| v >= 0.5))
                .is_some_and(|v| v);
            match set_track_send_pre_fader_in_source(&state.source, &ident, bus, flag) {
                Ok(mutated) => Some(apply_verbatim_validated_source(
                    state,
                    mutated,
                    &format!("Set track {ident} send {bus} pre-fader"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::ListUserDevicePresets => {
            let presets = load_user_device_presets(state);
            Some(StudioBridgeResponse::UserDevicePresets {
                presets,
                saved: false,
            })
        }
        StudioDomainEvent::SaveUserDevicePreset(
            crate::ffi_studio_state::domain_events::SaveUserDevicePresetEventPayload {
                name,
                device_type,
                args,
            },
        ) => {
            let clean_name = name.trim();
            let clean_type = device_type.trim();
            if clean_name.is_empty() || clean_type.is_empty() {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("Preset name and device_type are required"),
                });
            }
            let mut presets = load_user_device_presets(state);
            presets.retain(|p| {
                !(p.name.eq_ignore_ascii_case(clean_name)
                    && p.device_type.eq_ignore_ascii_case(clean_type))
            });
            presets.insert(
                0,
                PersistedUserDevicePreset {
                    name: String::from(clean_name),
                    device_type: String::from(clean_type),
                    args: String::from(args.trim()),
                    category: String::from("User"),
                    description: String::from("User saved preset"),
                },
            );
            match persist_user_device_presets(state, &presets) {
                Ok(()) => Some(StudioBridgeResponse::UserDevicePresets {
                    presets,
                    saved: true,
                }),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::DeleteUserDevicePreset(
            crate::ffi_studio_state::domain_events::DeleteUserDevicePresetEventPayload {
                name,
                device_type,
            },
        ) => {
            let clean_name = name.trim();
            let clean_type = device_type.trim();
            if clean_name.is_empty() || clean_type.is_empty() {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("Preset name and device_type are required"),
                });
            }
            let mut presets = load_user_device_presets(state);
            presets.retain(|p| {
                !(p.name.eq_ignore_ascii_case(clean_name)
                    && p.device_type.eq_ignore_ascii_case(clean_type))
            });
            match persist_user_device_presets(state, &presets) {
                Ok(()) => Some(StudioBridgeResponse::UserDevicePresets {
                    presets,
                    saved: true,
                }),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::ListUserSongPresets => {
            let presets = load_user_song_presets(state);
            Some(StudioBridgeResponse::UserSongPresets {
                presets,
                saved: false,
            })
        }
        StudioDomainEvent::SaveUserSongPreset(payload) => {
            Some(handle_save_user_song_preset(state, payload))
        }
        StudioDomainEvent::DeleteUserSongPreset(payload) => {
            Some(handle_delete_user_song_preset(state, payload))
        }
        StudioDomainEvent::UpsertUserMacro(
            crate::ffi_studio_state::domain_events::UpsertUserMacroEventPayload {
                name,
                value,
                mappings,
            },
        ) => {
            let mut mapping_tuples: Vec<(String, String, String)> = mappings
                .into_iter()
                .map(|m| (m.target, m.min, m.max))
                .collect();
            if mapping_tuples.is_empty()
                && let Some(existing) = extract_user_macros_from_source(&state.source)
                    .into_iter()
                    .find(|m| m.name.eq_ignore_ascii_case(name.trim()))
            {
                mapping_tuples = existing.mappings;
            }
            match upsert_user_macro_in_source(
                &state.source,
                &UserMacroSpec {
                    name,
                    value,
                    mappings: mapping_tuples,
                },
            ) {
                Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    mutated,
                    "Upsert user macro",
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::RenameUserMacro(
            crate::ffi_studio_state::domain_events::RenameUserMacroEventPayload {
                old_name,
                new_name,
            },
        ) => match rename_user_macro_in_source(&state.source, &old_name, &new_name) {
            Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                state,
                mutated,
                &format!("Rename user macro {old_name} to {new_name}"),
            )),
            Err(message) => Some(StudioBridgeResponse::Error { message }),
        },
        StudioDomainEvent::RemoveUserMacro(
            crate::ffi_studio_state::domain_events::RemoveUserMacroEventPayload { name },
        ) => match remove_user_macro_from_source(&state.source, &name) {
            Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                state,
                mutated,
                &format!("Remove user macro {name}"),
            )),
            Err(message) => Some(StudioBridgeResponse::Error { message }),
        },
        StudioDomainEvent::CreateEmptyLaneClip {
            track_id,
            start_beat,
            duration_beats,
        } => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for create_empty_lane_clip"),
                });
            };
            match create_empty_lane_clip_in_source(
                &state.source,
                &ident,
                start_beat,
                duration_beats,
                &state.lens,
            ) {
                Ok((mutated, clip_name)) => {
                    let silence_rel = crate::lens::workspace::SILENCE_CLIP_WAV_REL_PATH;
                    if mutated.contains(silence_rel)
                        && !state.runtime.sample_bank.contains_key(silence_rel)
                    {
                        let bpb = crate::lens::workspace::extract_source_beats_per_bar(&mutated)
                            .max(0.25);
                        let wav_bytes = crate::lens::workspace::encode_silent_clip_wav_bytes(
                            (state.runtime.sample_rate as u32).max(44_100),
                            state.lens.bpm,
                            bpb,
                        );
                        let sha = crate::workspace::compute_sha256_bytes_hex(&wav_bytes);
                        let cas_rel = format!(".tona/samples/sha256/{}/{sha}.wav", &sha[..2]);
                        if let Err(err) = crate::ffi_studio_events::write_wav_to_cas_and_alias(
                            &state.storage_dir,
                            &cas_rel,
                            silence_rel,
                            &wav_bytes,
                        ) {
                            tracing::warn!(error = %err, "Failed writing silence_clip.wav to storage_dir");
                        }
                        match crate::ffi_offline_render::decode_wav_bytes_to_sample_buffer(
                            &wav_bytes,
                        ) {
                            Ok(decoded_buf) => {
                                crate::evaluator::bounce::insert_sample_with_aliases(
                                    &mut |k, b| {
                                        state.runtime.sample_bank.insert(k, b);
                                    },
                                    silence_rel,
                                    &decoded_buf,
                                );
                            }
                            Err(err) => {
                                tracing::warn!(
                                    error = %err,
                                    "Failed decoding synthesized silence_clip.wav"
                                );
                            }
                        }
                        state
                            .metadata
                            .sample_cas_refs
                            .insert(String::from(silence_rel), sha);
                    }
                    Some(super::apply_lane_workspace_mutation_and_persist(
                        state,
                        mutated,
                        &format!("Create empty-lane clip {clip_name} on {ident}"),
                    ))
                }
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SwapTrackInstrument(
            crate::ffi_studio_state::domain_events::SwapTrackInstrumentEventPayload {
                track_id,
                instrument_expr,
                pin_fx,
            },
        ) => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for swap_track_instrument"),
                });
            };
            let expr = if instrument_expr.trim().is_empty() {
                "PolySynth(waveform: #saw)"
            } else {
                instrument_expr.trim()
            };
            let pin_mode = if pin_fx {
                FxPinMode::PreserveFxChain
            } else {
                FxPinMode::ReplaceFullChain
            };
            match swap_track_instrument_with_pin_in_source(&state.source, &ident, expr, pin_mode) {
                Ok(res) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    res.new_source,
                    &format!("Swap instrument on {ident}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::DuplicateTrack { track_id } => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for duplicate_track"),
                });
            };
            match duplicate_track_in_source(&state.source, &ident) {
                Ok(res) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    res.new_source,
                    &format!("Duplicate track {ident}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::ReorderTrack {
            track_id,
            new_index,
            direction,
        } => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for reorder_track"),
                });
            };
            let target_idx = if let Some(dir) = direction {
                let cur_idx = state
                    .lens
                    .instruments
                    .iter()
                    .position(|i| i.instrument_id.eq_ignore_ascii_case(&ident))
                    .map_or(0, |i| i as isize);
                (cur_idx + dir as isize).max(0) as usize
            } else {
                new_index
            };
            match reorder_track_in_source(&state.source, &ident, target_idx) {
                Ok(res) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    res.new_source,
                    &format!("Reorder track {ident}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::GroupTracksIntoFolderBus(
            crate::ffi_studio_state::domain_events::GroupTracksIntoFolderBusEventPayload {
                bus_name,
                child_tracks,
                track_id,
            },
        ) => {
            let clean_bus = if bus_name.trim().is_empty() {
                "group_bus"
            } else {
                bus_name.trim()
            };
            let mut children: Vec<String> = child_tracks
                .iter()
                .map(|c| resolve_script_track_ident(c, &state.lens))
                .filter(|c| !c.trim().is_empty())
                .collect();
            if children.is_empty()
                && let Some(raw_tid) = track_id.as_deref()
            {
                let resolved = resolve_script_track_ident(raw_tid, &state.lens);
                if !resolved.trim().is_empty() {
                    children.push(resolved);
                }
            }
            let child_refs: Vec<&str> = children.iter().map(String::as_str).collect();
            match group_tracks_into_folder_bus_in_source(&state.source, clean_bus, &child_refs) {
                Ok(res) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    res.new_source,
                    &format!("Group tracks into folder bus {clean_bus}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::UngroupFolderBus(
            crate::ffi_studio_state::domain_events::UngroupFolderBusEventPayload { bus_id },
        ) => {
            let trimmed = bus_id.trim();
            let resolved;
            let target = if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) {
                resolved = resolve_script_track_ident(trimmed, &state.lens);
                resolved.trim()
            } else {
                trimmed
            };
            match crate::lens::ungroup_folder_bus_in_source(&state.source, target) {
                Ok(res) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    res.new_source,
                    &format!("Ungroup folder bus {target}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::RemoveTrackFromFolderBus(
            crate::ffi_studio_state::domain_events::RemoveTrackFromFolderBusEventPayload {
                track_id,
            },
        ) => {
            let trimmed = track_id.trim();
            let resolved;
            let target = if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) {
                resolved = resolve_script_track_ident(trimmed, &state.lens);
                resolved.trim()
            } else {
                trimmed
            };
            match crate::lens::remove_track_from_folder_bus_in_source(&state.source, target) {
                Ok(res) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    res.new_source,
                    &format!("Remove track {target} from folder bus"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTracksColor(
            crate::ffi_studio_state::domain_events::SetTracksColorEventPayload {
                track_ids,
                color_hex,
            },
        ) => {
            let resolved: Vec<String> = track_ids
                .iter()
                .map(|raw| resolve_script_track_ident(raw, &state.lens))
                .filter(|s| !s.trim().is_empty())
                .collect();
            let refs: Vec<&str> = resolved.iter().map(String::as_str).collect();
            match crate::lens::set_tracks_color_in_source(&state.source, &refs, &color_hex) {
                Ok(res) => {
                    for ident in &resolved {
                        let strip = crate::ffi_studio_events::ensure_track_mix_strip_mut(
                            &mut state.metadata,
                            ident,
                        );
                        strip.color_hex.clone_from(&color_hex);
                    }
                    Some(super::apply_lane_workspace_mutation_and_persist(
                        state,
                        res.new_source,
                        "Set color on selected tracks",
                    ))
                }
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::DeleteTracks(
            crate::ffi_studio_state::domain_events::DeleteTracksEventPayload { track_ids },
        ) => {
            let resolved: Vec<String> = track_ids
                .iter()
                .map(|raw| resolve_script_track_ident(raw, &state.lens))
                .filter(|s| !s.trim().is_empty())
                .collect();
            let refs: Vec<&str> = resolved.iter().map(String::as_str).collect();
            match crate::lens::delete_tracks_in_source(&state.source, &refs) {
                Ok(res) => {
                    state
                        .metadata
                        .track_mix_states
                        .retain(|s| !resolved.iter().any(|r| r.eq_ignore_ascii_case(&s.track_id)));
                    Some(super::apply_lane_workspace_mutation_and_persist(
                        state,
                        res.new_source,
                        "Delete selected tracks",
                    ))
                }
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::UnmuteAllTracks => {
            match crate::lens::unmute_all_tracks_in_source(&state.source) {
                Ok(res) => {
                    for strip in &mut state.metadata.track_mix_states {
                        strip.muted = false;
                    }
                    Some(super::apply_lane_workspace_mutation_and_persist(
                        state,
                        res.new_source,
                        "Unmute all tracks",
                    ))
                }
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::CreateSectionVariation(
            crate::ffi_studio_state::domain_events::CreateSectionVariationEventPayload {
                section_idx,
                name,
                new_name,
            },
        ) => {
            let idx_opt = if let Some(idx) = section_idx {
                Some(idx)
            } else if let Some(raw_name) = name.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                let needle = raw_name.trim_start_matches('#');
                let Some(found) = state
                    .lens
                    .sections
                    .iter()
                    .position(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(needle))
                else {
                    return Some(StudioBridgeResponse::Error {
                        message: format!("Section '#{needle}' not found"),
                    });
                };
                Some(found)
            } else {
                None
            };
            match crate::lens::create_section_variation_in_source(
                &state.source,
                idx_opt,
                new_name.as_deref(),
            ) {
                Ok(res) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    res.new_source,
                    "Create section variation",
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::FreezeTrack(
            crate::ffi_studio_state::domain_events::FreezeTrackEventPayload {
                track_id,
                freeze_wav_path,
            },
        ) => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for freeze_track"),
                });
            };
            crate::ffi_studio_events::hydrate_missing_cas_samples_into_runtime(state);
            let active_sr = (state.runtime.sample_rate.round() as u32).max(44_100);
            let search_dirs = [state.storage_dir.clone()];
            let frozen_res = crate::runtime::sampler_loader::with_session_sample_search_dirs(
                &search_dirs,
                || {
                    freeze_track_with_rendered_stem(
                        &state.source,
                        &ident,
                        freeze_wav_path.as_deref(),
                        active_sr,
                        state.runtime.sample_bank.iter(),
                    )
                },
            );
            match frozen_res {
                Ok(rendered) => {
                    if let Err(io_err) = persist_rendered_wav_into_state(
                        state,
                        &rendered.cas_path,
                        &rendered.wav_path,
                        &rendered.sha256_hex,
                        &rendered.wav_bytes,
                    ) {
                        tracing::warn!(track = %ident, error = %io_err, "Freeze stem persistence failed");
                        return Some(StudioBridgeResponse::Error { message: io_err });
                    }
                    let resp = apply_verbatim_validated_source(
                        state,
                        rendered.new_source,
                        &format!("Freeze track {ident}"),
                    );
                    if matches!(resp, StudioBridgeResponse::Error { .. }) {
                        purge_retired_wav_from_state(state, &rendered.wav_path);
                    }
                    Some(resp)
                }
                Err(message) => {
                    tracing::warn!(track = %ident, error = %message, "Freeze track failed; source untouched");
                    Some(StudioBridgeResponse::Error { message })
                }
            }
        }
        StudioDomainEvent::UnfreezeTrack(
            crate::ffi_studio_state::domain_events::UnfreezeTrackEventPayload { track_id },
        ) => {
            let Some(ident) = resolve_target_track_ident(state, &track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for unfreeze_track"),
                });
            };
            match unfreeze_track_with_retired_path(&state.source, &ident) {
                Ok(outcome) => {
                    let resp = apply_verbatim_validated_source(
                        state,
                        outcome.edit.new_source,
                        &format!("Unfreeze track {ident}"),
                    );
                    if !matches!(resp, StudioBridgeResponse::Error { .. })
                        && let Some(ref retired_wav) = outcome.retired_wav_path
                    {
                        let custom_path =
                            !crate::evaluator::bounce::is_internal_freeze_sample_path(retired_wav);
                        purge_retired_wav_from_state(state, retired_wav);
                        if custom_path {
                            let recompiled =
                                crate::ffi::compile_studio_source(state, &state.source);
                            if let Some(graph) = recompiled.graph {
                                let search_dirs = [state.storage_dir.clone()];
                                crate::runtime::sampler_loader::with_session_sample_search_dirs(
                                    &search_dirs,
                                    || state.runtime.load_graph(graph, false),
                                );
                            }
                        }
                        crate::ffi_studio_state::persist_studio_state_to_disk(state);
                        return Some(
                            crate::ffi_studio_state::snapshot_document_and_studio_response(state),
                        );
                    }
                    Some(resp)
                }
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::UpsertMeterChange(
            crate::ffi_studio_state::domain_events::UpsertMeterChangeEventPayload {
                bar,
                numerator,
                denominator,
                time_signature,
            },
        ) => {
            let (num, den) = parse_meter_pair(numerator, denominator, time_signature.as_deref());
            match upsert_song_meter_change_in_source(
                &state.source,
                bar.max(1),
                num,
                den,
                &state.lens,
            ) {
                Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    mutated,
                    &format!("Upsert meter {num}/{den} at bar {}", bar.max(1)),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::DeleteMeterChange(
            crate::ffi_studio_state::domain_events::DeleteMeterChangeEventPayload { bar },
        ) => match delete_song_meter_change_in_source(&state.source, bar.max(1), &state.lens) {
            Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                state,
                mutated,
                &format!("Delete meter change at bar {}", bar.max(1)),
            )),
            Err(message) => Some(StudioBridgeResponse::Error { message }),
        },
        StudioDomainEvent::AddWarpMarker(input)
        | StudioDomainEvent::MoveWarpMarker(input)
        | StudioDomainEvent::RemoveWarpMarker(input) => {
            let Some(ident) = resolve_target_track_ident(state, &input.track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for warp marker mutation"),
                });
            };
            let bpm = state.lens.bpm.max(20.0);
            let specs: Vec<WarpMarkerPointSpec> = input
                .warp_markers
                .iter()
                .map(|m| {
                    resolve_wire_warp_marker_point(
                        m.source_beat,
                        m.sample_frame,
                        m.beat,
                        bpm,
                        48_000.0,
                    )
                })
                .collect();
            match upsert_clip_warp_markers_ast(
                &state.source,
                &ident,
                &input.clip_id,
                input.clip_start_beat,
                input.clip_duration_beats,
                &specs,
            ) {
                Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    mutated,
                    &format!("Update warp markers on {ident}"),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetClipCrossfade(input) => {
            let Some(ident) = resolve_target_track_ident(state, &input.track_id) else {
                return Some(StudioBridgeResponse::Error {
                    message: String::from("No target track available for set_clip_crossfade"),
                });
            };
            let spec = AdjacentClipCrossfadeSpec {
                track_id: &ident,
                outgoing_clip_id: &input.outgoing_clip_id,
                outgoing_start_beat: input.outgoing_start_beat,
                outgoing_fade_in_beats: input.outgoing_fade_in_beats,
                incoming_clip_id: &input.incoming_clip_id,
                incoming_start_beat: input.incoming_start_beat,
                incoming_fade_out_beats: input.incoming_fade_out_beats,
                crossfade_beats: input.crossfade_beats,
                curve_tag: input.curve.as_deref(),
            };
            match set_adjacent_clip_crossfade_ast(&state.source, &state.lens, &spec) {
                Ok(mutated) => Some(super::apply_lane_workspace_mutation_and_persist(
                    state,
                    mutated,
                    &format!(
                        "Set clip crossfade {:.2} beats on {ident}",
                        input.crossfade_beats
                    ),
                )),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::GetClipWarpMarkers => {
            Some(crate::ffi_studio_state::snapshot_document_and_studio_response(state))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};

    use crate::{
        ffi::StudioBridgeResponse,
        ffi_extended_commands::handle_load_custom_sample_wav,
        ffi_studio_state::{
            StudioDomainEvent, build_studio_inner_state, handle_dispatch_studio_event,
        },
    };

    #[test]
    fn unfreeze_purges_all_freeze_aliases_and_preserves_same_basename_user_sample() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut st = build_studio_inner_state(48_000.0, dir.path().to_path_buf());
        let synth_src = r#"bpm: 120
lead = Saw(cutoff: 1600hz)
#v 1bar {
    lead [C4 E4 G4 B4]
}
song {
    #v
}
"#;
        let loaded = super::apply_verbatim_validated_source(&mut st, synth_src.into(), "init");
        assert!(!matches!(loaded, StudioBridgeResponse::Error { .. }));
        assert!(st.runtime.sample_bank.is_empty());

        let frz = handle_dispatch_studio_event(
            &mut st,
            StudioDomainEvent::FreezeTrack(
                crate::ffi_studio_state::domain_events::FreezeTrackEventPayload {
                    track_id: "lead".into(),
                    freeze_wav_path: None,
                },
            ),
        );
        assert!(!matches!(frz, StudioBridgeResponse::Error { .. }));
        assert!(st.runtime.sample_bank.contains_key("audio/freeze/lead.wav"));
        assert!(st.runtime.sample_bank.contains_key("audio/freeze/lead"));
        assert!(!st.runtime.sample_bank.contains_key("lead.wav"));
        assert!(!st.runtime.sample_bank.contains_key("lead"));

        let unfrz = handle_dispatch_studio_event(
            &mut st,
            StudioDomainEvent::UnfreezeTrack(
                crate::ffi_studio_state::domain_events::UnfreezeTrackEventPayload {
                    track_id: "lead".into(),
                },
            ),
        );
        assert!(!matches!(unfrz, StudioBridgeResponse::Error { .. }));
        assert!(!st.runtime.sample_bank.contains_key("audio/freeze/lead"));
        assert!(!st.runtime.sample_bank.contains_key("audio/freeze/lead.wav"));
        assert!(
            st.runtime.sample_bank.is_empty(),
            "Synth unfreeze leaked aliases: {:?}",
            st.runtime.sample_bank.keys().collect::<Vec<_>>()
        );

        // Same-basename user sample: `vox = Sample("samples/vox.wav")` vs `audio/freeze/vox.wav`
        let vox_dir = tempfile::tempdir().expect("vox tempdir");
        let mut vst = build_studio_inner_state(48_000.0, vox_dir.path().to_path_buf());
        let orig_pcm: Vec<f32> = (0..4800)
            .map(|i| ((i as f32) * core::f32::consts::TAU * 330.0 / 48_000.0).sin() * 0.42)
            .collect();
        let (wav_bytes, _) = encode_wav_bytes(&orig_pcm, 1, 48_000, WavEncodingFormat::Float32);
        let reg = handle_load_custom_sample_wav(&mut vst, "samples/vox.wav".into(), wav_bytes);
        assert!(!matches!(reg, StudioBridgeResponse::Error { .. }));
        let expected_pcm = vst.runtime.sample_bank["samples/vox.wav"].data.clone();
        assert_eq!(expected_pcm, orig_pcm);
        assert_eq!(vst.runtime.sample_bank["vox.wav"].data, orig_pcm);

        let vox_src = r#"bpm: 120
vox = Sample("samples/vox.wav").lpf(cutoff: 900hz)
#a 1bar {
    vox [C4 _ C4 _]
}
song {
    #a
}
"#;
        let vload = super::apply_verbatim_validated_source(&mut vst, vox_src.into(), "init vox");
        assert!(!matches!(vload, StudioBridgeResponse::Error { .. }));

        for custom_path in [None, Some(String::from("custom_freeze/vox.wav"))] {
            let expected_retired = custom_path
                .as_deref()
                .unwrap_or("audio/freeze/vox.wav")
                .to_string();
            let expected_stem = expected_retired
                .strip_suffix(".wav")
                .expect("wav suffix")
                .to_string();
            let vf = handle_dispatch_studio_event(
                &mut vst,
                StudioDomainEvent::FreezeTrack(
                    crate::ffi_studio_state::domain_events::FreezeTrackEventPayload {
                        track_id: "vox".into(),
                        freeze_wav_path: custom_path,
                    },
                ),
            );
            assert!(!matches!(vf, StudioBridgeResponse::Error { .. }), "{vf:?}");
            assert!(vst.runtime.sample_bank.contains_key(&expected_retired));
            if expected_retired.starts_with("audio/freeze/") {
                assert_eq!(vst.runtime.sample_bank["samples/vox.wav"].data, orig_pcm);
                assert_eq!(vst.runtime.sample_bank["vox.wav"].data, orig_pcm);
                assert_eq!(vst.runtime.sample_bank["vox"].data, orig_pcm);
            }

            let vu = handle_dispatch_studio_event(
                &mut vst,
                StudioDomainEvent::UnfreezeTrack(
                    crate::ffi_studio_state::domain_events::UnfreezeTrackEventPayload {
                        track_id: "vox".into(),
                    },
                ),
            );
            assert!(!matches!(vu, StudioBridgeResponse::Error { .. }), "{vu:?}");
            assert!(!vst.runtime.sample_bank.contains_key(&expected_retired));
            assert!(!vst.runtime.sample_bank.contains_key(&expected_stem));
            assert_eq!(vst.runtime.sample_bank["samples/vox.wav"].data, orig_pcm);
            assert_eq!(vst.runtime.sample_bank["vox.wav"].data, orig_pcm);
            assert_eq!(vst.runtime.sample_bank["vox"].data, orig_pcm);
        }
    }
}
