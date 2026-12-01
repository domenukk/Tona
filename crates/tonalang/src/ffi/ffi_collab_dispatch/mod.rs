//! Collaborative session dispatch, extended studio commands, bounce-in-place, and surgical edits.

mod agent_and_proxy;
pub mod runtime_and_style;

pub use agent_and_proxy::{
    discover_models_from_proxy, extract_fallback_submission, handle_cancel_agent_prompt,
    handle_send_agent_prompt, resolve_llm_endpoint, resolve_llm_endpoint_with_ports,
};
pub use runtime_and_style::{
    execute_live_runtime_command, handle_configure_audio_device, handle_preview_style_mutation,
    handle_resolve_musical_conflict,
};

use super::{
    CollabClientMessage, StudioBridgeRequest, StudioBridgeResponse, StudioInnerState,
    snapshot_document_response,
};

const DEFAULT_OFFLINE_SAMPLE_RATE_HZ: f32 = 44_100.0;
const MIN_OFFLINE_DURATION_SECS: f32 = 0.05;
const DEFAULT_BOUNCE_DURATION_BEATS: f64 = 16.0;
const MIN_BOUNCE_SAMPLE_RATE_HZ: u32 = 8_000;
const MIN_BOUNCE_BPM: f64 = 20.0;

fn try_dispatch_collab_or_agent_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> core::ops::ControlFlow<StudioBridgeResponse, StudioBridgeRequest> {
    use core::ops::ControlFlow::{Break, Continue};
    match request {
        StudioBridgeRequest::CollabCreateOrJoin {
            session_hash,
            title,
            peer_id,
            display_name,
            color_hex,
        } => Break(crate::ffi_workspace_ext::handle_collab_create_or_join(
            guard,
            session_hash.as_deref(),
            title.as_deref(),
            peer_id,
            display_name,
            color_hex,
        )),
        StudioBridgeRequest::CollabSurgicalEdit { session_hash, op } => {
            if let Some(ref active) = guard.active_session_hash
                && crate::collab::normalize_session_hash(active)
                    != crate::collab::normalize_session_hash(&session_hash)
            {
                return Break(StudioBridgeResponse::Error {
                    message: String::from(
                        "Cross-session CollabSurgicalEdit rejected: session_hash does not match active session",
                    ),
                });
            }
            Break(crate::ffi_workspace_ext::handle_collab_surgical_edit(
                guard,
                &session_hash,
                op,
            ))
        }
        StudioBridgeRequest::CollabUpdateCursor {
            session_hash,
            peer_id,
            cursor_byte,
            active_section,
            active_instrument,
        } => Break(
            match guard.collab_manager.handle_client_message(
                &session_hash,
                CollabClientMessage::UpdateCursor {
                    peer_id,
                    cursor_byte,
                    active_section,
                    active_instrument,
                },
            ) {
                Ok(event) => StudioBridgeResponse::CollabEvent {
                    event: Box::new(event),
                },
                Err(message) => StudioBridgeResponse::Error { message },
            },
        ),
        StudioBridgeRequest::CollabCreateSnapshot {
            session_hash,
            peer_id,
            label,
        } => Break(crate::ffi_workspace_ext::handle_collab_create_snapshot(
            guard,
            &session_hash,
            peer_id,
            label,
        )),
        StudioBridgeRequest::CollabRestoreRevision {
            session_hash,
            peer_id,
            target_revision,
        } => {
            if let Some(ref active) = guard.active_session_hash
                && crate::collab::normalize_session_hash(active)
                    != crate::collab::normalize_session_hash(&session_hash)
            {
                return Break(StudioBridgeResponse::Error {
                    message: String::from(
                        "Cross-session CollabRestoreRevision rejected: session_hash does not match active session",
                    ),
                });
            }
            Break(crate::ffi_workspace_ext::handle_collab_restore_revision(
                guard,
                &session_hash,
                peer_id,
                target_revision,
            ))
        }
        StudioBridgeRequest::RunCoProducerAgent {
            prompt,
            mode,
            source,
            session_hash,
            endpoint_url,
            model,
            context_clip_id,
            request_id,
        } => {
            let replace_workspace_if_empty = source.as_deref().is_some_and(|s| s.trim().is_empty());
            let cfg = crate::agent_tools::CoProducerRunConfig {
                session_id: session_hash.or_else(|| guard.active_session_hash.clone()),
                endpoint_url,
                model,
                context_clip_id,
                task_mode: mode,
                request_id,
                replace_workspace_if_empty,
            };
            Break(handle_send_agent_prompt(guard, &prompt, source, &cfg))
        }
        StudioBridgeRequest::CancelCoProducerAgent {
            session_hash,
            request_id,
        } => Break(handle_cancel_agent_prompt(
            guard,
            session_hash.as_deref(),
            request_id.as_deref(),
        )),
        other => Continue(other),
    }
}

fn try_dispatch_media_or_route_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> core::ops::ControlFlow<StudioBridgeResponse, StudioBridgeRequest> {
    use core::ops::ControlFlow::{Break, Continue};
    match request {
        StudioBridgeRequest::MutateTrackStyle {
            track_id,
            humanize_pct,
            harmonic_tension_pct,
            strum_ms,
            euclidean_density,
            syncopation_pct,
        } => Break(crate::ffi_extended_commands::handle_mutate_track_style(
            guard,
            track_id,
            humanize_pct,
            harmonic_tension_pct,
            strum_ms,
            euclidean_density,
            syncopation_pct,
        )),
        StudioBridgeRequest::LoadCustomSampleWav {
            sample_name,
            wav_bytes,
        } => Break(crate::ffi_extended_commands::handle_load_custom_sample_wav(
            guard,
            sample_name,
            wav_bytes,
        )),
        StudioBridgeRequest::GetMipmapWaveformPyramid {
            track_id,
            duration_beats,
        } => Break(
            crate::ffi_extended_commands::handle_get_mipmap_waveform_pyramid(
                guard,
                track_id,
                duration_beats,
            ),
        ),
        StudioBridgeRequest::SetVideoSubsystemEnabled { enabled } => {
            Break(crate::ffi_extended_commands::handle_set_video_subsystem_enabled(guard, enabled))
        }
        StudioBridgeRequest::ExportSeekableTonaBundleV3 { .. } => {
            Break(crate::ffi_extended_commands::handle_export_seekable_tona_bundle_v3(guard))
        }
        StudioBridgeRequest::ImportSeekableTonaBundleV3 { bundle_bytes } => Break(
            crate::ffi_extended_commands::handle_import_seekable_tona_bundle_v3(
                guard,
                &bundle_bytes,
            ),
        ),
        StudioBridgeRequest::ExportProjectTreeZip { title, .. } => Break(
            crate::ffi_extended_commands::handle_export_project_tree_zip(guard, title.as_deref()),
        ),
        StudioBridgeRequest::ImportProjectTreeZip { zip_bytes } => {
            Break(crate::ffi_extended_commands::handle_import_project_tree_zip(guard, &zip_bytes))
        }
        StudioBridgeRequest::GetProjectTreeSnapshot { title } => Break(
            crate::ffi_extended_commands::handle_get_project_tree_snapshot(guard, title.as_deref()),
        ),
        StudioBridgeRequest::GetAudioRouteStatus => {
            Break(crate::ffi_extended_commands::build_audio_route_status_response(guard))
        }
        StudioBridgeRequest::SetCalibrationTestTone {
            enabled,
            frequency_hz,
            level_db,
            driver,
            output_device,
        } => Break(
            if frequency_hz.is_some()
                || level_db.is_some()
                || driver.is_some()
                || output_device.is_some()
            {
                crate::ffi_extended_commands::handle_play_test_tone(
                    guard,
                    Some(enabled),
                    frequency_hz,
                    level_db,
                    driver,
                    output_device,
                )
            } else {
                crate::ffi_extended_commands::handle_set_calibration_test_tone(guard, enabled)
            },
        ),
        other => Continue(other),
    }
}

fn try_dispatch_export_or_video_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> core::ops::ControlFlow<StudioBridgeResponse, StudioBridgeRequest> {
    use core::ops::ControlFlow::{Break, Continue};
    match request {
        StudioBridgeRequest::ExportAbletonAls { bpm } => Break(
            crate::ffi_extended_commands::handle_export_ableton_als(guard, bpm),
        ),
        StudioBridgeRequest::ExportMidiSmf { bpm } => Break(
            crate::ffi_extended_commands::handle_export_midi_smf(guard, bpm),
        ),
        StudioBridgeRequest::ExportFlacAudio(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_export_flac_audio(
                guard, &input,
            ),
        ),
        StudioBridgeRequest::ExportStemsZip(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_export_stems_zip(guard, &input),
        ),
        StudioBridgeRequest::RenderMasteredOfflineAudio(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_render_offline_audio_with_mastering(
                guard,
                crate::ffi_offline_render::OfflineRenderRequest {
                    duration_seconds: input.duration_seconds,
                    track_id: input.track_id.clone(),
                    bit_depth: input.bit_depth,
                    sample_rate: input.sample_rate,
                    start_beat: input.start_beat,
                    end_beat: input.end_beat,
                    section_name: input.section_name.clone(),
                },
                input.code.as_deref().or(input.source.as_deref()),
                input.dither.as_deref().or(input.dither_mode.as_deref()),
                input.normalize_mode.as_deref().or(input.normalize.as_deref()),
                input.mode.as_deref(),
                input.event.as_ref(),
            ),
        ),
        StudioBridgeRequest::ListProjects => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_list_projects(guard),
        ),
        StudioBridgeRequest::CreateProject(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_create_project(guard, &input),
        ),
        StudioBridgeRequest::SwitchProject(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_switch_project(guard, &input),
        ),
        StudioBridgeRequest::SaveProjectAs(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_save_project_as(guard, &input),
        ),
        StudioBridgeRequest::RenameProject(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_rename_project(guard, &input),
        ),
        StudioBridgeRequest::DeleteProject(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_delete_project(guard, &input),
        ),
        StudioBridgeRequest::ImportTonaFile(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_import_tona_file(
                guard, &input,
            ),
        ),
        StudioBridgeRequest::GetHoverInfo(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_get_hover_info(guard, &input),
        ),
        StudioBridgeRequest::GetDefinitionSpan(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_get_definition_span(
                guard, &input,
            ),
        ),
        StudioBridgeRequest::RebaseClientPendingEdits(input) => Break(
            crate::ffi_studio_events::ffi_studio_events_ext::handle_rebase_client_pending_edits(
                guard, &input,
            ),
        ),
        StudioBridgeRequest::ExportVideo {
            format,
            width,
            height,
            fps,
            preset,
            duration_seconds,
            start_beat,
            end_beat,
            section_name,
        } => Break(crate::ffi_video::handle_export_video(
            guard,
            crate::ffi_video::VideoExportParams {
                format,
                width,
                height,
                fps,
                preset,
                duration_seconds,
                start_beat,
                end_beat,
                section_name,
            },
        )),
        StudioBridgeRequest::RenderVideoStageFrame {
            width,
            height,
            preset,
            shader_params,
        } => Break(crate::ffi_video::handle_render_video_stage_frame(
            guard,
            width,
            height,
            preset,
            shader_params,
        )),
        StudioBridgeRequest::PreviewStyleMutation {
            track_id,
            track_file: _,
            humanize,
            harmonic_tension,
            strum_ms,
            euclidean_density,
            syncopation,
        } => Break(crate::ffi_studio_events::handle_preview_style_mutation(
            guard,
            track_id,
            humanize,
            harmonic_tension,
            strum_ms,
            euclidean_density,
            syncopation,
        )),
        other => Continue(other),
    }
}

fn try_dispatch_conflict_or_import_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> core::ops::ControlFlow<StudioBridgeResponse, StudioBridgeRequest> {
    use core::ops::ControlFlow::{Break, Continue};
    match request {
        StudioBridgeRequest::ResolveMusicalConflict {
            conflict_id,
            file_path,
            track_id,
            kept_side,
            chosen_side_index,
            expression,
        } => Break(crate::ffi_studio_events::handle_resolve_musical_conflict(
            guard,
            conflict_id,
            file_path,
            track_id,
            kept_side,
            chosen_side_index,
            expression,
        )),
        StudioBridgeRequest::JjCheckoutRevision { target_rev } => {
            Break(crate::ffi_studio_state::handle_dispatch_studio_event(
                guard,
                crate::ffi_studio_state::StudioDomainEvent::JjCheckoutRevision {
                    target_rev: target_rev.unwrap_or_else(String::new),
                },
            ))
        }
        StudioBridgeRequest::GetMusicalConflicts => Break(snapshot_document_response(guard)),
        StudioBridgeRequest::ImportMidiBytes {
            midi_bytes,
            append,
            mode,
        } => Break(crate::ffi_extended_commands::handle_import_midi_bytes(
            guard,
            &midi_bytes,
            append,
            mode.as_deref(),
        )),
        StudioBridgeRequest::ImportAlsXml { als_xml, als_bytes } => Break(
            crate::ffi_offline_render::handle_import_als_xml(guard, als_xml, als_bytes),
        ),
        StudioBridgeRequest::RenderOfflineAudio {
            duration_seconds,
            track_id,
            bit_depth,
            sample_rate,
            start_beat,
            end_beat,
            section_name,
        } => Break(crate::ffi_offline_render::handle_render_offline_audio(
            guard,
            crate::ffi_offline_render::OfflineRenderRequest {
                duration_seconds,
                track_id,
                bit_depth,
                sample_rate,
                start_beat,
                end_beat,
                section_name,
            },
        )),
        other => Continue(other),
    }
}

fn dispatch_workspace_or_vst_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> StudioBridgeResponse {
    match request {
        StudioBridgeRequest::ApplySurgicalEdit {
            start_byte,
            end_byte,
            replacement_text,
            relative_path,
        } => crate::ffi_studio_events::handle_apply_surgical_edit(
            guard,
            start_byte,
            end_byte,
            replacement_text,
            relative_path,
        ),
        StudioBridgeRequest::SetSpatialHeadTracking {
            yaw_rad,
            pitch_rad,
            roll_rad,
            output_mode,
        } => crate::ffi_extended_commands::handle_set_spatial_head_tracking(
            guard,
            yaw_rad,
            pitch_rad,
            roll_rad,
            output_mode,
        ),
        StudioBridgeRequest::GetRemoteVstSessionSnapshot { track_id } => {
            crate::ffi_extended_commands::handle_get_remote_vst_session_snapshot(guard, &track_id)
        }
        StudioBridgeRequest::DispatchRemoteVstEvent {
            track_id,
            event_kind,
            index_or_note,
            value,
            active,
            advance_micros,
        } => crate::ffi_extended_commands::handle_dispatch_remote_vst_event(
            guard,
            &track_id,
            &event_kind,
            index_or_note,
            value,
            active,
            advance_micros,
        ),
        StudioBridgeRequest::FocusWorkspaceFile {
            track_file,
            main_source,
        } => handle_focus_workspace_file(guard, track_file, main_source),
        StudioBridgeRequest::ApplyWorkspaceFileEdit {
            relative_path,
            content,
            start_byte,
            end_byte,
            replacement_text,
            main_source,
        } => {
            if let Some(explicit_main) = main_source.filter(|s| !s.trim().is_empty()) {
                guard.source = explicit_main;
                guard.workspace.master_source.clone_from(&guard.source);
            }
            crate::ffi_studio_state::handle_dispatch_studio_event(
                guard,
                crate::ffi_studio_state::StudioDomainEvent::ApplyWorkspaceFileEdit {
                    relative_path,
                    content,
                    start_byte,
                    end_byte,
                    replacement_text,
                },
            )
        }
        other => crate::ffi_extended_commands::execute_surgical_lens_command(guard, other),
    }
}

fn handle_focus_workspace_file(
    guard: &mut StudioInnerState,
    track_file: String,
    main_source: Option<String>,
) -> StudioBridgeResponse {
    let base = main_source.as_deref().unwrap_or(&guard.source);
    let lane_code = crate::lens::extract_lane_source_from_main(&track_file, base);
    let stem_key = track_file
        .trim()
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona")
        .to_string();
    if !stem_key.is_empty() && stem_key != "main" {
        guard.workspace.track_sources.insert(stem_key, lane_code);
    }
    guard.active_track_file = track_file;
    crate::ffi_studio_state::persist_session_env_sidecar(guard);
    crate::ffi_workspace_ext::snapshot_workspace_response(guard)
}

pub fn execute_collab_or_extended_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> StudioBridgeResponse {
    use core::ops::ControlFlow::{Break, Continue};
    let request = match try_dispatch_collab_or_agent_command(guard, request) {
        Break(resp) => return resp,
        Continue(rem) => rem,
    };
    let request = match try_dispatch_media_or_route_command(guard, request) {
        Break(resp) => return resp,
        Continue(rem) => rem,
    };
    let request = match try_dispatch_export_or_video_command(guard, request) {
        Break(resp) => return resp,
        Continue(rem) => rem,
    };
    let request = match try_dispatch_conflict_or_import_command(guard, request) {
        Break(resp) => return resp,
        Continue(rem) => rem,
    };
    dispatch_workspace_or_vst_command(guard, request)
}

/// Renders `code_override` (or `state.source`) offline seeded with the live session's `sample_bank`.
///
/// # Errors
///
/// Returns compile diagnostics if `Tona` compilation fails.
pub fn render_with_studio_samples(
    state: &StudioInnerState,
    code_override: Option<&str>,
    duration_secs: f32,
) -> Result<(crate::types::CompiledGraph, Vec<f32>, Vec<f32>), Vec<crate::types::Diagnostic>> {
    let search_dirs = [
        state.storage_dir.clone(),
        state.storage_dir.join("samples").join("uploads"),
    ];
    crate::runtime::sampler_loader::with_session_sample_search_dirs(&search_dirs, || {
        let code = code_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(state.source.as_str());
        let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
        let compile_res = crate::evaluator::bounce::compile_source_with_sample_keys(
            code,
            Some(&state.storage_dir),
            &sample_keys,
        );
        let Some(graph) = compile_res.graph else {
            return Err(compile_res.diagnostics);
        };
        let mut runtime = crate::runtime::AudioRuntime::new(DEFAULT_OFFLINE_SAMPLE_RATE_HZ);
        for (k, v) in &state.runtime.sample_bank {
            crate::evaluator::bounce::insert_sample_with_aliases(
                &mut |alias, buf| {
                    runtime.sample_bank.insert(alias, buf);
                },
                k,
                v,
            );
        }
        runtime.load_graph(graph.clone(), false);
        let (left, right) = runtime.render_offline(duration_secs.max(MIN_OFFLINE_DURATION_SECS));
        Ok((graph, left, right))
    })
}

pub fn handle_bounce_in_place(
    state: &mut StudioInnerState,
    track_id: String,
    start_beat: f64,
    duration_beats: f64,
) -> StudioBridgeResponse {
    use crate::ffi_studio_events::write_wav_to_cas_and_alias;
    let dur = if duration_beats > 0.0 {
        duration_beats
    } else {
        DEFAULT_BOUNCE_DURATION_BEATS
    };
    let params = crate::evaluator::BounceInPlaceParams {
        track_id: track_id.clone(),
        start_beat,
        duration_beats: dur,
        sample_rate: (state.runtime.sample_rate as u32).max(MIN_BOUNCE_SAMPLE_RATE_HZ),
        bpm: state.lens.bpm.max(MIN_BOUNCE_BPM),
        ..Default::default()
    };
    match crate::evaluator::bounce_clip_in_place_with_samples(
        &state.source,
        &params,
        &state.runtime.sample_bank,
    ) {
        Ok(res) => {
            if let Err(e) = write_wav_to_cas_and_alias(
                &state.storage_dir,
                &res.cas_path,
                &res.clip_rel_path,
                &res.wav_bytes,
            ) {
                return StudioBridgeResponse::Error {
                    message: format!("Failed to persist bounced WAV {}: {e}", res.clip_rel_path),
                };
            }
            match crate::ffi_offline_render::decode_wav_bytes_to_sample_buffer(&res.wav_bytes) {
                Ok(decoded_buf) => {
                    crate::evaluator::bounce::insert_sample_with_aliases(
                        &mut |alias, buf| {
                            state.runtime.sample_bank.insert(alias, buf);
                        },
                        &res.clip_rel_path,
                        &decoded_buf,
                    );
                }
                Err(decode_err) => {
                    tracing::warn!(
                        clip = %res.clip_rel_path,
                        error = %decode_err,
                        "Failed to decode bounced WAV into live sample_bank"
                    );
                }
            }
            state
                .metadata
                .sample_cas_refs
                .insert(res.clip_rel_path.clone(), res.cas_path.clone());
            crate::ffi_workspace_ext::apply_validated_source_for_state(
                state,
                res.updated_script,
                true,
                "Bounce in place",
            )
        }
        Err(err) => {
            tracing::warn!(
                track_id = %track_id,
                error = %err,
                "Bounce in place failed; leaving source untouched with zero silent WAV artifacts"
            );
            StudioBridgeResponse::Error {
                message: format!("Failed to bounce track '{track_id}' in place: {err}"),
            }
        }
    }
}

#[must_use]
pub fn resolve_char_boundary_spans(source: &str, start: usize, end: usize) -> (usize, usize) {
    let clamped_start = crate::lens::floor_utf8_boundary(source, start);
    let clamped_end = crate::lens::ceil_utf8_boundary(source, end).max(clamped_start);
    (clamped_start, clamped_end)
}

pub fn handle_apply_surgical_edit(
    state: &mut StudioInnerState,
    start_byte: usize,
    end_byte: usize,
    replacement_text: String,
    relative_path: Option<String>,
) -> StudioBridgeResponse {
    if let Some(path) = relative_path.filter(|p| !p.trim().is_empty() && p != "main.tona") {
        let lane_file_src = state.workspace_files.get(&path).map_or("", String::as_str);
        if let Some(err_msg) = check_local_source_hard_role_locks(
            lane_file_src,
            &state.source,
            &path,
            start_byte,
            end_byte,
            &replacement_text,
        ) {
            return StudioBridgeResponse::Error { message: err_msg };
        }
        return crate::ffi_workspace_ext::handle_apply_workspace_surgical_edit(
            state,
            path,
            start_byte,
            end_byte,
            replacement_text,
        );
    }
    let (s_byte, e_byte) = resolve_char_boundary_spans(&state.source, start_byte, end_byte);
    if s_byte > e_byte || e_byte > state.source.len() {
        return StudioBridgeResponse::Error {
            message: format!(
                "Invalid surgical edit byte range [{start_byte}..{end_byte}] for source of length {}",
                state.source.len()
            ),
        };
    }
    if let Some(err_msg) = check_local_source_hard_role_locks(
        &state.source,
        &state.source,
        "main.tona",
        s_byte,
        e_byte,
        &replacement_text,
    ) {
        return StudioBridgeResponse::Error { message: err_msg };
    }
    let mut new_source = String::with_capacity(
        state.source.len().saturating_sub(e_byte - s_byte) + replacement_text.len(),
    );
    new_source.push_str(&state.source[..s_byte]);
    new_source.push_str(&replacement_text);
    new_source.push_str(&state.source[e_byte..]);
    crate::ffi_studio_state::apply_new_source_and_persist(
        state,
        new_source,
        true,
        "Apply surgical edit",
    )
}

fn check_local_source_hard_role_locks(
    old_file_source: &str,
    session_source: &str,
    rel_path: &str,
    start_byte: usize,
    end_byte: usize,
    replacement_text: &str,
) -> Option<String> {
    use crate::lens::workspace::{parse_track_role_locks, track_role_lock_for};
    let file_locks = parse_track_role_locks(old_file_source);
    let session_locks = parse_track_role_locks(session_source);
    if file_locks.is_empty() && session_locks.is_empty() {
        return None;
    }
    let mut touched =
        crate::collab::infer_track_ids_for_span(old_file_source, start_byte, end_byte);
    if let Some(lane) = crate::collab::infer_lane_from_relative_path(rel_path)
        && !touched.iter().any(|t| t.eq_ignore_ascii_case(&lane))
    {
        touched.push(lane);
    }
    let only_role_lock_edit = crate::collab::is_updating_or_clearing_role_lock_source(
        old_file_source,
        start_byte,
        end_byte,
        replacement_text,
    );
    for tid in &touched {
        if let Some(role) = track_role_lock_for(&file_locks, tid)
            .or_else(|| track_role_lock_for(&session_locks, tid))
            && role.trim().eq_ignore_ascii_case("locked")
            && !only_role_lock_edit
        {
            return Some(format!("Track '{tid}' is locked ('locked')"));
        }
    }
    None
}
