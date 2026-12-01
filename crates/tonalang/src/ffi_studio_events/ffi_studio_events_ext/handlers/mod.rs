mod in_code_and_comp;
mod live_and_sequencer;
mod mixer_and_ergonomics;
mod modulators_and_tempo;
mod projects_and_exports;

pub use in_code_and_comp::*;
pub use live_and_sequencer::handle_live_and_sequencer_event;
pub use mixer_and_ergonomics::handle_mixer_and_ergonomics_event;
pub use projects_and_exports::{
    handle_create_project, handle_delete_project, handle_export_flac_audio,
    handle_export_stems_zip, handle_get_definition_span, handle_get_hover_info,
    handle_import_tona_file, handle_list_projects, handle_projects_exports_and_ide_event,
    handle_rebase_client_pending_edits, handle_rename_project,
    handle_render_offline_audio_with_mastering, handle_save_project_as, handle_switch_project,
    load_active_project_id_from_disk,
};

use crate::{
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    ffi_studio_state::{
        StudioDomainEvent, TouchAutomationPointInput, apply_new_source_and_persist,
        apply_ui_intent_source_and_persist,
    },
    ffi_workspace_ext::resolve_script_track_ident,
    lens::spawn_instrument_in_script,
};

pub fn single_lane_for_domain_event(
    state: &StudioInnerState,
    event: &StudioDomainEvent,
) -> Option<String> {
    let raw = match event {
        StudioDomainEvent::SetTrackMix { track_id, .. }
        | StudioDomainEvent::SetTrackMixDb { track_id, .. }
        | StudioDomainEvent::SetTrackColor { track_id, .. }
        | StudioDomainEvent::SetTrackVolume { track_id, .. }
        | StudioDomainEvent::SetTrackPan { track_id, .. }
        | StudioDomainEvent::SetTrackSend { track_id, .. }
        | StudioDomainEvent::SetTrackOutputBus { track_id, .. }
        | StudioDomainEvent::ToggleTrackMute { track_id, .. }
        | StudioDomainEvent::SplitArrangementClip { track_id, .. }
        | StudioDomainEvent::TrimArrangementClip { track_id, .. }
        | StudioDomainEvent::SlipArrangementClip { track_id, .. }
        | StudioDomainEvent::UpdateClipFade { track_id, .. }
        | StudioDomainEvent::UpdateClipGainAndTension { track_id, .. }
        | StudioDomainEvent::SetClipMuted { track_id, .. }
        | StudioDomainEvent::DuplicateArrangementClip { track_id, .. }
        | StudioDomainEvent::UpdateClipAutomationPoint { track_id, .. }
        | StudioDomainEvent::CycleClipAutomationCurve { track_id, .. }
        | StudioDomainEvent::SetClipColor(
            crate::ffi_studio_events::ffi_studio_events_ext::SetClipColorInput { track_id, .. },
        )
        | StudioDomainEvent::RenameArrangementClip(
            crate::ffi_studio_events::ffi_studio_events_ext::RenameArrangementClipInput {
                track_id,
                ..
            },
        ) => Some(track_id.as_str()),
        StudioDomainEvent::UpsertAutomationPoint(p) => p
            .track_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                p.target
                    .as_deref()
                    .and_then(|t| t.split_once('.').map(|(trk, _)| trk))
            }),
        StudioDomainEvent::PasteArrangementClip(
            crate::ffi_studio_events::ffi_studio_events_ext::PasteArrangementClipInput {
                track_id,
                target_track_id,
                ..
            },
        ) if target_track_id
            .as_deref()
            .is_none_or(|t| t.trim().is_empty() || t == track_id) =>
        {
            Some(track_id.as_str())
        }
        StudioDomainEvent::MoveArrangementClip {
            track_id,
            target_track_id,
            ..
        } if target_track_id
            .as_deref()
            .is_none_or(|t| t.trim().is_empty() || t == track_id) =>
        {
            Some(track_id.as_str())
        }
        _ => None,
    }?;
    let ident = resolve_script_track_ident(raw, &state.lens);
    (!ident.is_empty() && !ident.eq_ignore_ascii_case("master")).then_some(ident)
}

pub fn reconcile_event_workspace_files(
    state: &mut StudioInnerState,
    before_files: &std::collections::BTreeMap<String, String>,
    single_lane: Option<&str>,
) {
    let mut after_files = crate::lens::workspace_files_from_source(&state.source);
    if let Some(raw_lane) = single_lane
        && !raw_lane.eq_ignore_ascii_case("master")
    {
        let slug = crate::lens::workspace::sanitize_track_ident(raw_lane);
        let raw_path = format!("tracks/{}.tona", raw_lane.trim());
        let slug_path = format!("tracks/{slug}.tona");
        if let Some(target_key) = before_files
            .keys()
            .find(|k| k.eq_ignore_ascii_case(&raw_path) || k.eq_ignore_ascii_case(&slug_path))
            .cloned()
        {
            let prev_lane = before_files
                .get(&target_key)
                .cloned()
                .unwrap_or_else(String::new);
            let cand_lane = after_files
                .get(&target_key)
                .cloned()
                .unwrap_or_else(|| prev_lane.clone());
            let mut isolated = before_files.clone();
            isolated.insert(target_key, cand_lane);
            if let Some(main_src) = after_files.get("main.tona").cloned() {
                isolated.insert(String::from("main.tona"), main_src);
            }
            after_files = isolated;
        }
    }
    let changed = crate::lens::diff_workspace_files(before_files, &after_files);
    if !changed.is_empty() {
        state.workspace_rev = state.workspace_rev.saturating_add(1);
        state.last_changed_files = changed;
    }
    state.workspace_files = after_files;
}

pub(super) fn apply_lane_workspace_mutation_and_persist(
    state: &mut StudioInnerState,
    updated_source: String,
    description: &str,
) -> StudioBridgeResponse {
    if state.workspace_files.is_empty() {
        state.workspace_files = crate::lens::workspace_files_from_source(&state.source);
    }
    let formatted = crate::formatter::format_script(&updated_source);
    let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    if let Err(message) = crate::ffi_workspace_ext::validate_ui_intent_candidate_source_with_samples(
        &formatted,
        Some(&state.storage_dir),
        &sample_keys,
    ) {
        tracing::warn!("Rejecting invalid lane workspace mutation: {message}");
        return StudioBridgeResponse::Error { message };
    }
    let effective_source = formatted;
    match crate::workspace::lanes::explode_into_lane_files(&effective_source) {
        Ok(lane_ws) => {
            for lane in &lane_ws.lanes {
                state
                    .workspace
                    .track_sources
                    .insert(lane.track.clone(), lane.source.clone());
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Failed to explode mutated lane workspace into track_sources");
        }
    }
    apply_new_source_and_persist(state, effective_source, true, description)
}

pub fn handle_track_and_clip_extended_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> Option<StudioBridgeResponse> {
    use crate::lens::{
        track_stems::{
            SampleChopParamsUpdate, SampleChopSpawnParams, SongAutomationPointSpec,
            VideoOutStagePartialUpdate, canonical_automation_target,
            capture_retroactive_midi_in_source, commit_touch_automation_envelope_in_source,
            commit_touch_automation_envelope_with_curves_in_source, commit_xy_morph_pad_in_source,
            replace_sample_chop_steps_in_source, set_piano_roll_step_lock_in_source,
            set_track_adsr_in_source, set_track_drive_in_source, set_track_eq_low_shelf_in_source,
            set_track_filter_cutoff_resonance_in_source, set_track_macro_rack_mode_in_source,
            set_track_reverb_2d_in_source, set_track_sample_reverse_in_source,
            set_track_waveform_in_source, set_track_wavetable_2d_in_source,
            slice_sample_to_drum_pattern_in_source, spawn_sample_chop_in_source,
            update_sample_chop_parameters_in_source, update_video_out_stage_partial_in_source,
        },
        workspace::{
            SongClipMutation, apply_song_clip_mutation_to_source, delete_marker_in_source,
            delete_track_in_source, rename_track_in_source, sanitize_track_ident,
            set_master_limiter_in_source, set_project_swing_in_source,
            set_sampler_bounds_in_source, set_track_role_lock_in_source,
            set_video_shader_named_param_in_source, upsert_marker_with_previous_in_source,
        },
    };
    if let Some(resp) = modulators_and_tempo::try_handle_modulator_or_tempo_event(state, &event) {
        return Some(resp);
    }
    let lane_ok = |st: &mut StudioInnerState, src: String, desc: String| {
        Some(apply_lane_workspace_mutation_and_persist(st, src, &desc))
    };
    let src_ok = |st: &mut StudioInnerState, src: String, desc: String| {
        Some(apply_new_source_and_persist(st, src, true, &desc))
    };
    match event {
        StudioDomainEvent::DeleteTrack { track_id } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let target = if state.source.contains(&track_id) {
                &track_id
            } else {
                &ident
            };
            let updated = delete_track_in_source(&state.source, target);
            state
                .metadata
                .track_mix_states
                .retain(|t| t.track_id != track_id && t.track_id != ident);
            state.metadata.arrangement_clips.remove(&track_id);
            state.metadata.arrangement_clips.remove(&ident);
            state.workspace.track_sources.remove(&track_id);
            state.workspace.track_sources.remove(&ident);
            lane_ok(state, updated, format!("Delete track {track_id}"))
        }
        StudioDomainEvent::RenameTrack { track_id, new_name } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let target = if state.source.contains(&track_id) {
                &track_id
            } else {
                &ident
            };
            let updated = rename_track_in_source(&state.source, target, &new_name);
            let slug = sanitize_track_ident(&new_name);
            if let Some(prev_src) = state
                .workspace
                .track_sources
                .remove(&track_id)
                .or_else(|| state.workspace.track_sources.remove(&ident))
            {
                state.workspace.track_sources.insert(slug.clone(), prev_src);
            }
            for strip in &mut state.metadata.track_mix_states {
                if strip.track_id == track_id || strip.track_id == ident {
                    strip.track_id.clone_from(&slug);
                    strip.track_name.clone_from(&new_name);
                }
            }
            lane_ok(
                state,
                updated,
                format!("Rename track {track_id} to {new_name}"),
            )
        }
        StudioDomainEvent::UpsertMarker {
            marker_id: _,
            position_beats,
            label,
            old_position_beats,
            old_label,
        } => {
            let updated = upsert_marker_with_previous_in_source(
                &state.source,
                position_beats,
                &label,
                old_position_beats,
                old_label.as_deref(),
            );
            src_ok(state, updated, format!("Upsert marker {label}"))
        }
        StudioDomainEvent::DeleteMarker {
            marker_id: _,
            position_beats,
            label,
        } => {
            let updated = delete_marker_in_source(&state.source, position_beats, label.as_deref());
            src_ok(state, updated, String::from("Delete marker"))
        }
        StudioDomainEvent::UpdateClipProperties(
            crate::ffi_studio_state::domain_events::UpdateClipPropertiesEventPayload {
                track_id,
                clip_id,
                clip_label,
                start_beat,
                gain_db,
                fade_in_beats,
                fade_out_beats,
                fade_curve,
                fade_in_curve,
                fade_out_curve,
                loop_enabled,
                loop_length_beats,
                warp_enabled,
                source_bpm,
                color_tag,
            },
        ) => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let target = if track_id.trim().is_empty() {
                &ident
            } else {
                track_id.trim()
            };
            let mutation = SongClipMutation::UpdateClipPropertiesExt(
                crate::lens::workspace::ClipPropertiesPatch {
                    gain_db,
                    fade_in_beats,
                    fade_out_beats,
                    fade_curve,
                    fade_in_curve,
                    fade_out_curve,
                    loop_enabled,
                    loop_length_beats,
                    warp_enabled,
                    source_bpm,
                    color_tag,
                    start_beat,
                    clip_label,
                    ..crate::lens::workspace::ClipPropertiesPatch::default()
                },
            );
            match apply_song_clip_mutation_to_source(
                &state.source,
                target,
                &clip_id,
                &mutation,
                &state.lens,
            ) {
                Ok((updated, desc)) => lane_ok(state, updated, desc),
                Err(message) => Some(StudioBridgeResponse::Error { message }),
            }
        }
        StudioDomainEvent::SetTrackRoleLock(
            crate::ffi_studio_state::domain_events::SetTrackRoleLockEventPayload { track_id, role },
        ) => {
            let updated = set_track_role_lock_in_source(&state.source, &track_id, &role);
            lane_ok(state, updated, format!("Set role lock {track_id}={role}"))
        }
        StudioDomainEvent::SetProjectSwing(
            crate::ffi_studio_state::domain_events::SetProjectSwingEventPayload { swing_pct },
        ) => {
            let updated = set_project_swing_in_source(&state.source, swing_pct);
            lane_ok(state, updated, format!("Set swing {swing_pct:.0}%"))
        }
        StudioDomainEvent::SetMasterLimiter(
            crate::ffi_studio_state::domain_events::SetMasterLimiterEventPayload { ceiling_db },
        ) => {
            let updated = set_master_limiter_in_source(&state.source, ceiling_db);
            lane_ok(
                state,
                updated,
                format!("Set master limiter {ceiling_db:.1} dB"),
            )
        }
        StudioDomainEvent::SetSamplerBounds(
            crate::ffi_studio_state::domain_events::SetSamplerBoundsEventPayload {
                instrument_id,
                loop_start,
                loop_end,
                fade_in,
                fade_out,
            },
        ) => {
            let updated = set_sampler_bounds_in_source(
                &state.source,
                &instrument_id,
                loop_start,
                loop_end,
                fade_in,
                fade_out,
            );
            lane_ok(
                state,
                updated,
                format!("Set sampler bounds on {instrument_id}"),
            )
        }
        StudioDomainEvent::SetVideoShaderParam(
            crate::ffi_studio_state::domain_events::SetVideoShaderParamEventPayload {
                var_name,
                scene,
                theme,
                param_name,
                param_index,
                value,
            },
        ) => {
            let updated = set_video_shader_named_param_in_source(
                &state.source,
                var_name.as_deref(),
                scene.as_deref(),
                theme.as_deref(),
                param_name.as_deref(),
                param_index,
                value,
            );
            lane_ok(
                state,
                updated,
                format!("Set video shader param[{param_index}]={value:.2}"),
            )
        }
        StudioDomainEvent::SetTrackAdsr(
            crate::ffi_studio_state::domain_events::SetTrackAdsrEventPayload {
                track_id,
                attack_ms,
                decay_ms,
                sustain,
                release_ms,
            },
        ) => {
            let updated = set_track_adsr_in_source(
                &state.source,
                &track_id,
                attack_ms,
                decay_ms,
                sustain,
                release_ms,
            );
            lane_ok(state, updated, format!("Set ADSR on {track_id}"))
        }
        StudioDomainEvent::SetTrackEqLowShelf(
            crate::ffi_studio_state::domain_events::SetTrackEqLowShelfEventPayload {
                track_id,
                freq_hz,
                gain_db,
            },
        ) => {
            let updated =
                set_track_eq_low_shelf_in_source(&state.source, &track_id, freq_hz, gain_db);
            lane_ok(state, updated, format!("Set EQ low-shelf on {track_id}"))
        }
        StudioDomainEvent::SetTrackFilterCutoffResonance(
            crate::ffi_studio_state::domain_events::SetTrackFilterCutoffResonanceEventPayload {
                track_id,
                cutoff_hz,
                resonance,
            },
        ) => {
            let updated = set_track_filter_cutoff_resonance_in_source(
                &state.source,
                &track_id,
                cutoff_hz,
                resonance,
            );
            lane_ok(state, updated, format!("Set LPF on {track_id}"))
        }
        StudioDomainEvent::SetTrackWavetable2D(
            crate::ffi_studio_state::domain_events::SetTrackWavetable2DEventPayload {
                track_id,
                morph,
                drive,
            },
        ) => {
            let updated = set_track_wavetable_2d_in_source(&state.source, &track_id, morph, drive);
            lane_ok(state, updated, format!("Set wavetable on {track_id}"))
        }
        StudioDomainEvent::SetTrackDrive(
            crate::ffi_studio_state::domain_events::SetTrackDriveEventPayload { track_id, drive },
        ) => {
            let updated = set_track_drive_in_source(&state.source, &track_id, drive);
            lane_ok(state, updated, format!("Set drive on {track_id}"))
        }
        StudioDomainEvent::SetTrackReverb2D(
            crate::ffi_studio_state::domain_events::SetTrackReverb2DEventPayload {
                track_id,
                mix,
                decay_sec,
            },
        ) => {
            let updated = set_track_reverb_2d_in_source(&state.source, &track_id, mix, decay_sec);
            lane_ok(state, updated, format!("Set reverb on {track_id}"))
        }
        StudioDomainEvent::SetTrackSampleReverse(
            crate::ffi_studio_state::domain_events::SetTrackSampleReverseEventPayload {
                track_id,
                reversed,
            },
        ) => {
            let updated = set_track_sample_reverse_in_source(&state.source, &track_id, reversed);
            lane_ok(state, updated, format!("Set reverse on {track_id}"))
        }
        StudioDomainEvent::SetTrackMacroRackMode(
            crate::ffi_studio_state::domain_events::SetTrackMacroRackModeEventPayload {
                track_id,
                mode,
            },
        ) => {
            let updated = set_track_macro_rack_mode_in_source(&state.source, &track_id, &mode);
            lane_ok(state, updated, format!("Set macro rack mode on {track_id}"))
        }
        StudioDomainEvent::CommitTouchAutomationEnvelope(
            crate::ffi_studio_state::domain_events::CommitTouchAutomationEnvelopeEventPayload {
                track_id,
                param_name,
                target,
                points,
            },
        ) => {
            let explicit_target = target.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let has_curve = points.iter().any(|p| {
                matches!(
                    p,
                    TouchAutomationPointInput::WithCurve(_, _, Some(c)) if !c.trim().is_empty()
                )
            });
            let updated = if has_curve || explicit_target.is_some() {
                let target_owned = if let Some(t) = explicit_target {
                    canonical_automation_target(t)
                } else if param_name.eq_ignore_ascii_case("bpm")
                    || param_name.eq_ignore_ascii_case("tempo")
                    || track_id.eq_ignore_ascii_case("bpm")
                    || track_id.eq_ignore_ascii_case("tempo")
                {
                    String::from("bpm")
                } else {
                    let clean_param = if param_name.trim().is_empty() {
                        "cutoff"
                    } else {
                        param_name.trim()
                    };
                    format!("{}.{clean_param}", track_id.trim())
                };
                let specs: Vec<SongAutomationPointSpec> = points
                    .iter()
                    .map(|p| match p {
                        TouchAutomationPointInput::WithCurve(beat, value, curve) => {
                            SongAutomationPointSpec {
                                beat: *beat,
                                value: *value,
                                curve_tag: curve.clone().filter(|c| !c.trim().is_empty()),
                            }
                        }
                        TouchAutomationPointInput::Pair(beat, value) => SongAutomationPointSpec {
                            beat: *beat,
                            value: *value,
                            curve_tag: None,
                        },
                    })
                    .collect();
                commit_touch_automation_envelope_with_curves_in_source(
                    &state.source,
                    &target_owned,
                    &specs,
                )
            } else {
                let pairs: Vec<(f64, f64)> = points
                    .iter()
                    .map(|p| match p {
                        TouchAutomationPointInput::WithCurve(b, v, _)
                        | TouchAutomationPointInput::Pair(b, v) => (*b, *v),
                    })
                    .collect();
                commit_touch_automation_envelope_in_source(
                    &state.source,
                    &track_id,
                    &param_name,
                    &pairs,
                )
            };
            lane_ok(
                state,
                updated,
                format!("Commit automation envelope on {track_id}.{param_name}"),
            )
        }
        StudioDomainEvent::SetPianoRollStepLock(
            crate::ffi_studio_state::domain_events::SetPianoRollStepLockEventPayload {
                seq_index,
                step_index,
                param_name,
                value,
            },
        ) => {
            let updated = set_piano_roll_step_lock_in_source(
                &state.source,
                seq_index,
                step_index,
                &param_name,
                value,
            );
            lane_ok(
                state,
                updated,
                format!("Set step {step_index} lock {param_name}"),
            )
        }
        StudioDomainEvent::SetTrackWaveform { track_id, waveform } => {
            let updated = set_track_waveform_in_source(&state.source, &track_id, &waveform);
            lane_ok(
                state,
                updated,
                format!("Set waveform {waveform} on {track_id}"),
            )
        }
        StudioDomainEvent::SliceSampleToDrumPattern(
            crate::ffi_studio_state::domain_events::SliceSampleToDrumPatternEventPayload {
                sample_var,
                slice_count,
            },
        ) => {
            let updated =
                slice_sample_to_drum_pattern_in_source(&state.source, &sample_var, slice_count);
            src_ok(
                state,
                updated,
                format!("Slice {sample_var} ({slice_count} slices)"),
            )
        }
        StudioDomainEvent::CommitXyMorphPad(
            crate::ffi_studio_state::domain_events::CommitXyMorphPadEventPayload {
                track_id,
                x,
                y,
                return_ms,
            },
        ) => {
            let updated = commit_xy_morph_pad_in_source(&state.source, &track_id, x, y, return_ms);
            src_ok(state, updated, format!("Commit XY morph on {track_id}"))
        }
        StudioDomainEvent::UpdateVideoOutStage(
            crate::ffi_studio_state::domain_events::UpdateVideoOutStageEventPayload {
                var_name,
                scene,
                spectrum_mode,
                scope_mode,
                color_theme,
                mirror_mode,
                bloom,
                strobe,
            },
        ) => {
            fn non_empty(s: &str) -> Option<&str> {
                (!s.trim().is_empty()).then_some(s)
            }
            let updated = update_video_out_stage_partial_in_source(
                &state.source,
                &VideoOutStagePartialUpdate {
                    var_name: &var_name,
                    scene: non_empty(&scene),
                    spectrum_mode: non_empty(&spectrum_mode),
                    scope_mode: non_empty(&scope_mode),
                    color_theme: non_empty(&color_theme),
                    mirror_mode: non_empty(&mirror_mode),
                    bloom,
                    strobe,
                },
            );
            src_ok(state, updated, format!("Update VideoOut stage {var_name}"))
        }
        StudioDomainEvent::CaptureRetroactiveMidi(
            crate::ffi_studio_state::domain_events::CaptureRetroactiveMidiEventPayload {
                track_id,
                notes,
            },
        ) => {
            let updated = capture_retroactive_midi_in_source(&state.source, &track_id, &notes);
            src_ok(
                state,
                updated,
                format!("Capture retroactive MIDI on {track_id}"),
            )
        }
        StudioDomainEvent::SpawnSampleChop(
            crate::ffi_studio_state::domain_events::SpawnSampleChopEventPayload {
                instrument_id,
                file_name,
                slice_count,
                start_ratio,
                end_ratio,
                pitch_semitones,
                cutoff_hz,
                resonance_q,
                filter_mode,
            },
        ) => {
            let updated = spawn_sample_chop_in_source(
                &state.source,
                &SampleChopSpawnParams {
                    instrument_id: &instrument_id,
                    file_name: &file_name,
                    slice_count,
                    start_ratio,
                    end_ratio,
                    pitch_semitones,
                    cutoff_hz,
                    resonance_q,
                    filter_mode: &filter_mode,
                },
            );
            src_ok(state, updated, format!("Spawn sample chop {instrument_id}"))
        }
        StudioDomainEvent::ReplaceSampleChopSteps(
            crate::ffi_studio_state::domain_events::ReplaceSampleChopStepsEventPayload {
                instrument_id,
                step_tokens,
            },
        ) => {
            let updated =
                replace_sample_chop_steps_in_source(&state.source, &instrument_id, &step_tokens);
            src_ok(
                state,
                updated,
                format!("Update sample chop steps on {instrument_id}"),
            )
        }
        StudioDomainEvent::UpdateSampleChopParams(
            crate::ffi_studio_state::domain_events::UpdateSampleChopParamsEventPayload {
                instrument_id,
                sample_path,
                slice_count,
                start_ratio,
                end_ratio,
                pitch_semitones,
                cutoff_hz,
                resonance_q,
                filter_mode,
                fade_in_ratio,
                fade_out_ratio,
                has_fade_bounds,
                step_tokens,
            },
        ) => {
            let updated = update_sample_chop_parameters_in_source(
                &state.source,
                &SampleChopParamsUpdate {
                    instrument_id: &instrument_id,
                    sample_path: &sample_path,
                    slice_count,
                    start_ratio,
                    end_ratio,
                    pitch_semitones,
                    cutoff_hz,
                    resonance_q,
                    filter_mode: &filter_mode,
                    fade_in_ratio,
                    fade_out_ratio,
                    update_bounds_comment: has_fade_bounds,
                    wrapped_step_tokens: &step_tokens,
                },
            );
            src_ok(
                state,
                updated,
                format!("Update sample chop params on {instrument_id}"),
            )
        }
        StudioDomainEvent::ApplyCompletionItem(
            crate::ffi_studio_state::domain_events::ApplyCompletionItemEventPayload {
                cursor_byte,
                label,
                kind,
                relative_path,
            },
        ) => {
            if let Some(path) = relative_path
                .as_ref()
                .filter(|p| !p.trim().is_empty() && *p != "main.tona")
            {
                let stem_key = path
                    .trim()
                    .trim_start_matches("tracks/")
                    .trim_end_matches(".tona");
                let track_src = state
                    .workspace
                    .track_sources
                    .get(stem_key)
                    .or_else(|| state.workspace.track_sources.get(path.as_str()))
                    .map_or(state.source.as_str(), String::as_str);
                let (start, end, replacement_text, _new_cursor) =
                    crate::lens::track_stems::resolve_completion_edit(
                        track_src,
                        cursor_byte,
                        &label,
                        &kind,
                    );
                Some(crate::ffi::ffi_collab_dispatch::handle_apply_surgical_edit(
                    state,
                    start,
                    end,
                    replacement_text,
                    relative_path,
                ))
            } else {
                let (start, end, replacement_text, _new_cursor) =
                    crate::lens::track_stems::resolve_completion_edit(
                        &state.source,
                        cursor_byte,
                        &label,
                        &kind,
                    );
                Some(crate::ffi::ffi_collab_dispatch::handle_apply_surgical_edit(
                    state,
                    start,
                    end,
                    replacement_text,
                    None,
                ))
            }
        }
        StudioDomainEvent::PlaceAudioClipOnTimeline {
            track_id,
            start_beat,
            sample_path,
            duration_beats,
            clip_bpm,
        } => {
            let stem = crate::ffi_studio_state::AudioStemPlacementInput {
                sample_path,
                duration_beats,
                clip_bpm,
                target_track: track_id,
            };
            Some(handle_place_audio_clip_on_timeline(
                state, &stem, start_beat,
            ))
        }
        StudioDomainEvent::PlaceMultiStemAudioClips { start_beat, stems } => Some(
            handle_place_multi_stem_audio_clips(state, &stems, start_beat),
        ),
        StudioDomainEvent::UpdateAudioClipProperties {
            track_id,
            clip_id,
            clip_label,
            start_beat,
            gain_db,
            fade_in_beats,
            fade_out_beats,
            fade_curve,
            loop_enabled,
            loop_length_beats,
            warp_mode,
            source_bpm,
            pitch_semitones,
            reverse,
        } => {
            let mutation = SongClipMutation::UpdateAudioProperties {
                gain_db,
                fade_in_beats,
                fade_out_beats,
                fade_curve,
                loop_enabled,
                loop_length_beats,
                warp_mode,
                source_bpm,
                pitch_semitones,
                reverse,
                start_beat,
                clip_label,
            };
            Some(handle_update_audio_clip_properties(
                state, &track_id, &clip_id, &mutation,
            ))
        }
        StudioDomainEvent::RenderCompTakes {
            track_id,
            comp_path: _,
            crossfade_ms,
            segments,
        } => Some(handle_render_comp_takes(
            state,
            &track_id,
            crossfade_ms,
            &segments,
        )),
        other => match handle_live_and_sequencer_event(state, other) {
            core::ops::ControlFlow::Break(resp) => Some(resp),
            core::ops::ControlFlow::Continue(unhandled) => {
                match handle_projects_exports_and_ide_event(state, unhandled) {
                    core::ops::ControlFlow::Break(resp) => Some(resp),
                    core::ops::ControlFlow::Continue(remaining) => {
                        handle_mixer_and_ergonomics_event(state, remaining)
                    }
                }
            }
        },
    }
}

pub fn normalize_split_arrangement_clip_event(
    state: &StudioInnerState,
    event: StudioDomainEvent,
) -> StudioDomainEvent {
    if let StudioDomainEvent::SplitArrangementClip {
        mut track_id,
        mut clip_id,
        mut split_bar,
    } = event
    {
        if track_id.trim().is_empty() {
            track_id = state
                .active_track_id
                .clone()
                .or_else(|| {
                    state
                        .lens
                        .instruments
                        .first()
                        .map(|i| i.instrument_id.clone())
                })
                .unwrap_or_else(|| String::from("01_drums"));
        }
        if clip_id.trim().is_empty() {
            clip_id = state
                .metadata
                .arrangement_clips
                .get(&track_id)
                .and_then(|clips| clips.first().map(|c| c.clip_id.clone()))
                .unwrap_or_else(|| format!("{track_id}_intro"));
        }
        if split_bar <= 0.0 {
            let bpb = crate::lens::workspace::extract_source_beats_per_bar(&state.source).max(0.25);
            let beat_bar = (state.runtime.current_beat / bpb) + 1.0;
            split_bar = if beat_bar > 1.015_625 { beat_bar } else { 2.0 };
        }
        StudioDomainEvent::SplitArrangementClip {
            track_id,
            clip_id,
            split_bar,
        }
    } else {
        event
    }
}

pub use crate::lens::track_stems::customize_spawned_sample_chop_source;

pub fn handle_spawn_sample_chop(
    guard: &mut StudioInnerState,
    var_name: String,
    sample_path: Option<String>,
    slice_count: Option<usize>,
) -> StudioBridgeResponse {
    let resolved_var = if var_name.trim().is_empty() {
        String::from("chop_1")
    } else {
        var_name
    };
    match spawn_instrument_in_script(&guard.source, &resolved_var, "Sampler") {
        Ok(res) => {
            let customized = customize_spawned_sample_chop_source(
                res,
                &resolved_var,
                sample_path.as_deref(),
                slice_count,
            );
            apply_ui_intent_source_and_persist(
                guard,
                customized.new_source,
                true,
                "Spawn sample chop",
            )
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub fn handle_audition_sample_slice(
    guard: &mut StudioInnerState,
    instrument_id: String,
    slice_index: usize,
    velocity: f32,
) -> StudioBridgeResponse {
    let target = if instrument_id.trim().is_empty() {
        guard
            .lens
            .instruments
            .first()
            .map_or_else(|| String::from("chop_1"), |i| i.instrument_id.clone())
    } else {
        instrument_id
    };
    let midi_byte = (36usize.saturating_add(slice_index)).min(127) as u8;
    let vel_f32 = velocity.clamp(0.0, 1.0);
    guard.runtime.inject_midi_event(
        &target,
        audio_engine::MidiEvent::NoteOn {
            channel: 0,
            note: midi_byte,
            velocity: vel_f32,
        },
    );
    let (l, r) = guard.runtime.render_live_block(DEFAULT_STEP_FRAMES);
    guard.last_left = l;
    guard.last_right = r;
    guard.runtime.inject_midi_event(
        &target,
        audio_engine::MidiEvent::NoteOff {
            channel: 0,
            note: midi_byte,
            velocity: 0.0,
        },
    );
    let telemetry = guard
        .runtime
        .capture_telemetry_frame(&guard.last_left, &guard.last_right);
    StudioBridgeResponse::Telemetry { telemetry }
}

pub fn handle_consolidate_clips(
    guard: &mut StudioInnerState,
    track_id: Option<String>,
    clip_ids: Vec<String>,
    start_beat: Option<f64>,
    duration_beats: Option<f64>,
) -> StudioBridgeResponse {
    if let Some(ref raw) = track_id
        && raw.trim().is_empty()
    {
        return StudioBridgeResponse::Error {
            message: String::from("Missing or empty track_id for consolidate_clips"),
        };
    }
    let resolved_tid = track_id.or_else(|| {
        guard
            .active_track_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    });
    let Some(target_tid) = resolved_tid else {
        return StudioBridgeResponse::Error {
            message: String::from("Missing target track_id for consolidate_clips"),
        };
    };
    mixer_and_ergonomics::handle_consolidate_selection_m40(
        guard,
        Some(target_tid),
        None,
        clip_ids,
        start_beat,
        duration_beats,
    )
}

pub fn compute_upsert_automation_point_source(
    state: &StudioInnerState,
    p: crate::ffi_studio_state::domain_events::payloads::UpsertAutomationPointEventPayload,
    normalize_curve_fn: fn(&str) -> &str,
) -> (String, String) {
    let ident = resolve_script_track_ident(p.track_id.as_deref().unwrap_or("master"), &state.lens);
    let raw_target = p.target.unwrap_or_else(|| format!("{ident}.gain"));
    let target = crate::lens::track_stems::canonical_automation_target(&raw_target);
    let curve_opt = p
        .curve_to_next
        .as_deref()
        .or(p.curve_type.as_deref())
        .or(p.curve.as_deref())
        .map(normalize_curve_fn);
    let seg_idx = p.segment_index.or(p.point_index);
    let has_pos_or_val = p.bar.is_some()
        || p.position.is_some()
        || p.beat.is_some()
        || p.beat_offset.is_some()
        || p.normalized_value.is_some()
        || p.value.is_some();
    if p.curve_only || (seg_idx.is_some() && !has_pos_or_val) {
        const FIRST_SEGMENT_INDEX: usize = 0;
        let target_seg = seg_idx.unwrap_or(FIRST_SEGMENT_INDEX);
        let src = crate::lens::track_stems::set_song_automation_curve_by_target(
            &state.source,
            &target,
            target_seg,
            curve_opt.unwrap_or("#smooth"),
        );
        return (src, format!("Set automation curve on {target}"));
    }
    let bpb = crate::lens::track_stems::extract_meter_beats_per_bar(&state.source);
    let clip_start = p.clip_start_beat.unwrap_or(0.0);
    let clip_dur = p.clip_duration_beats.unwrap_or(bpb * 2.0);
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
    let src = crate::lens::track_stems::upsert_song_automation_point_by_target(
        &state.source,
        &target,
        p.point_index,
        beat,
        val,
        curve_opt,
    );
    (src, format!("Upsert automation point on {target}"))
}
