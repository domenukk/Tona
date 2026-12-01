//! Native FFI handlers for `M39.7` Live Session Launcher / Master Punch-In FX and
//! `M39.8` Polyphonic Piano Roll / Multi-Bar Drum Matrix / `DrumRack` domain events,
//! sharing 100% Rust SSOT with `tona_studio_wasm`.

use crate::{
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    ffi_studio_state::{
        StudioDomainEvent, apply_new_source_with_compile_result_and_persist,
        snapshot_document_and_studio_response,
    },
    ffi_workspace_ext::resolve_script_track_ident,
    lens::{
        curves::{EqBandId, parse_eq_band_shape_wire, update_track_eq_band_with_shape},
        drums::{
            DrumStepModifierUpdate, DrumStepState, bind_drum_rack_pad_sample,
            set_drum_groove_template, set_drum_pattern_bars, set_drum_pattern_swing,
            set_drum_rack_pad_param, set_drum_step_flam, set_drum_step_modifiers_with_flam,
        },
        piano_roll::{
            ExpressionLaneKind, HumanizeOptions, LegatoOptions, MidiRecordMode, PianoRollNoteEdit,
            PolyphonicNoteFieldUpdate, StrumOptions, apply_expression_curve_to_sequence,
            delete_polyphonic_notes, humanize_melodic_sequence, legato_melodic_sequence,
            move_polyphonic_notes, paste_polyphonic_notes, record_polyphonic_midi_notes,
            remove_polyphonic_note, resize_polyphonic_notes, set_melodic_grid_division,
            set_step_melodic_ratchet, set_step_micro_timing_nudge, strum_melodic_sequence,
            sync_polyphonic_step, update_polyphonic_note_fields, upsert_polyphonic_note,
        },
    },
    morph::MorphCurve,
    runtime::{
        live_control::{
            PunchInFxKind, SessionRecordingSpan, bake_punch_in_to_source,
            commit_session_spans_to_source, session_launcher::upsert_cell_follow_action_in_source,
            upsert_distinct_follow_action_with_repeats_in_source,
        },
        live_morph::LiveMorphOptions,
    },
};

fn ensure_session_launcher_synced(state: &mut StudioInnerState) {
    crate::ffi::ffi_collab_dispatch::runtime_and_style::ensure_studio_session_launcher_synced(
        state,
    );
    state
        .session_launcher
        .hydrate_cell_follow_actions_from_source(&state.source);
}

fn step_native_live_audio_block(state: &mut StudioInnerState) {
    crate::ffi::ffi_collab_dispatch::runtime_and_style::step_studio_live_block(
        state,
        DEFAULT_STEP_FRAMES,
    );
}

fn parse_drum_step_state(raw: &str) -> Option<DrumStepState> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "rest" | "_" | "." => Some(DrumStepState::Off),
        "hit" | "x" => Some(DrumStepState::Hit),
        "accent" => Some(DrumStepState::Accent),
        "ghost" | "o" => Some(DrumStepState::Ghost),
        "roll2" | "roll_2" => Some(DrumStepState::Roll2),
        "roll4" | "roll_4" => Some(DrumStepState::Roll4),
        _ => None,
    }
}

fn parse_midi_record_mode(raw: Option<&str>) -> MidiRecordMode {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("replace") => MidiRecordMode::Replace,
        _ => MidiRecordMode::Overdub,
    }
}

fn resolve_target_seq_index(
    state: &StudioInnerState,
    seq_index: Option<usize>,
    track_id: Option<&str>,
) -> Option<usize> {
    if let Some(idx) = seq_index
        && idx < state.lens.melodic_sequences.len()
    {
        return Some(idx);
    }
    if let Some(tid) = track_id.map(str::trim).filter(|s| !s.is_empty()) {
        let resolved = resolve_script_track_ident(tid, &state.lens);
        if let Some(found) = state.lens.melodic_sequences.iter().position(|s| {
            s.instrument_id.eq_ignore_ascii_case(&resolved)
                || s.instrument_id.eq_ignore_ascii_case(tid)
        }) {
            return Some(found);
        }
    }
    (!state.lens.melodic_sequences.is_empty()).then_some(0)
}

fn apply_sequencer_result_with_samples(
    state: &mut StudioInnerState,
    res: Result<crate::lens::SurgicalEditResult, String>,
    extra_sample_keys: &[String],
    description: &str,
) -> StudioBridgeResponse {
    let edit = match res {
        Ok(edit) => edit,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    if state.workspace_files.is_empty() {
        state.workspace_files = crate::lens::workspace_files_from_source(&state.source);
    }
    let formatted = crate::formatter::format_script(&edit.new_source);
    let mut sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    for rack in &state.lens.drum_racks {
        for pad in &rack.pads {
            if let Some(path) = pad.sample_path.as_deref()
                && !path.trim().is_empty()
                && !sample_keys.iter().any(|existing| existing == path)
            {
                sample_keys.push(path.to_owned());
            }
        }
    }
    for key in extra_sample_keys {
        if !key.trim().is_empty() && !sample_keys.iter().any(|existing| existing == key) {
            sample_keys.push(key.clone());
        }
    }
    let compile_res =
        match crate::ffi_workspace_ext::validate_ui_intent_candidate_source_with_samples(
            &formatted,
            Some(&state.storage_dir),
            &sample_keys,
        ) {
            Ok(compile_res) => compile_res,
            Err(message) => {
                tracing::warn!("Rejecting invalid sequencer mutation: {message}");
                return StudioBridgeResponse::Error { message };
            }
        };
    match crate::workspace::lanes::explode_into_lane_files(&formatted) {
        Ok(lane_ws) => {
            for lane in &lane_ws.lanes {
                state
                    .workspace
                    .track_sources
                    .insert(lane.track.clone(), lane.source.clone());
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Failed to explode sequencer lane workspace into track_sources");
        }
    }
    apply_new_source_with_compile_result_and_persist(
        state,
        formatted,
        compile_res,
        true,
        description,
    )
}

fn apply_sequencer_result(
    state: &mut StudioInnerState,
    res: Result<crate::lens::SurgicalEditResult, String>,
    description: &str,
) -> StudioBridgeResponse {
    apply_sequencer_result_with_samples(state, res, &[], description)
}

pub fn handle_live_and_sequencer_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> core::ops::ControlFlow<StudioBridgeResponse, StudioDomainEvent> {
    use core::ops::ControlFlow::{Break, Continue};

    match event {
        // ---- M39.7 Live Session Launcher & Master Punch-In FX ----
        StudioDomainEvent::SetSceneFollowAction {
            scene_index,
            section_name,
            action,
            repeats,
            duration_beats: _,
        } => {
            let sec = section_name
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    state
                        .lens
                        .sections
                        .get(scene_index)
                        .map(|s| s.name.trim_start_matches('#').to_string())
                })
                .unwrap_or_else(|| String::from("intro"));
            ensure_session_launcher_synced(state);
            let effective_repeats = repeats.filter(|&r| r > 0);
            let _applied =
                state
                    .session_launcher
                    .set_follow_action_by_name(&sec, &action, effective_repeats);
            let updated = upsert_distinct_follow_action_with_repeats_in_source(
                &state.source,
                &sec,
                &action,
                effective_repeats,
            );
            Break(super::apply_lane_workspace_mutation_and_persist(
                state,
                updated,
                &format!("Set scene follow action #{sec} {action}"),
            ))
        }
        StudioDomainEvent::CommitSessionRecording(payload) => {
            let spans: Vec<SessionRecordingSpan> = payload
                .spans
                .into_iter()
                .filter_map(|s| {
                    let track_name = s.track_name.trim().to_string();
                    let section_name = s.section_name.trim().to_string();
                    if track_name.is_empty() || section_name.is_empty() {
                        return None;
                    }
                    Some(SessionRecordingSpan {
                        track_name,
                        section_name,
                        start_beat: s.start_beat.max(0.0),
                        duration_beats: s.duration_beats.max(0.25),
                    })
                })
                .collect();
            if spans.is_empty() {
                return Break(snapshot_document_and_studio_response(state));
            }
            let bpb = if state.runtime.beats_per_bar > 0.0 {
                state.runtime.beats_per_bar
            } else {
                4.0
            };
            let updated = commit_session_spans_to_source(&state.source, &spans, bpb);
            Break(super::apply_lane_workspace_mutation_and_persist(
                state,
                updated,
                "Commit live session recording spans",
            ))
        }
        StudioDomainEvent::BakePunchInFxAtBeat(payload) => {
            let Some(fx) = PunchInFxKind::from_wire_slug(&payload.fx_slug) else {
                return Break(StudioBridgeResponse::Error {
                    message: format!("Unknown Punch-In FX slug '{}'", payload.fx_slug),
                });
            };
            let live_beat = payload
                .live_beat
                .unwrap_or(state.runtime.current_beat)
                .max(0.0);
            let bpb = if state.runtime.beats_per_bar > 0.0 {
                state.runtime.beats_per_bar
            } else {
                4.0
            };
            let updated = bake_punch_in_to_source(
                &state.source,
                fx,
                live_beat,
                bpb,
                payload.duration_beats.clamp(0.5, 32.0),
                payload.intensity.clamp(0.05, 1.0),
            );
            Break(super::apply_lane_workspace_mutation_and_persist(
                state,
                updated,
                &format!("Bake Punch-In FX {} at beat {live_beat:.2}", fx.wire_slug()),
            ))
        }
        StudioDomainEvent::LaunchClipSlot(payload) => {
            ensure_session_launcher_synced(state);
            let ident = resolve_script_track_ident(&payload.track_id, &state.lens);
            let sec_ref = payload
                .section_name
                .as_deref()
                .map(|s| s.trim().trim_start_matches('#'))
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| {
                    state
                        .lens
                        .sections
                        .get(payload.slot_index)
                        .map(|s| s.name.trim_start_matches('#').to_string())
                })
                .unwrap_or_else(|| payload.slot_index.to_string());
            let _launched = state.session_launcher.launch_clip_slot(
                &mut state.runtime,
                &ident,
                &sec_ref,
                payload.now,
            );
            if state.runtime.is_running {
                step_native_live_audio_block(state);
            }
            Break(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::LaunchScene(payload) => {
            ensure_session_launcher_synced(state);
            let sec_ref = payload
                .section_name
                .as_deref()
                .map(|s| s.trim().trim_start_matches('#'))
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| {
                    state
                        .lens
                        .sections
                        .get(payload.scene_index)
                        .map(|s| s.name.trim_start_matches('#').to_string())
                })
                .unwrap_or_else(|| payload.scene_index.to_string());
            let _launched =
                state
                    .session_launcher
                    .launch_scene(&mut state.runtime, &sec_ref, payload.now);
            if state.runtime.is_running {
                step_native_live_audio_block(state);
            }
            Break(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::StopClipTrack(payload) => {
            ensure_session_launcher_synced(state);
            let ident = resolve_script_track_ident(&payload.track_id, &state.lens);
            let _stopped =
                state
                    .session_launcher
                    .stop_clip_track(&mut state.runtime, &ident, payload.now);
            if state.runtime.is_running {
                step_native_live_audio_block(state);
            }
            Break(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::MorphToSection(payload) => {
            let clean_sec = payload.section_name.trim().trim_start_matches('#');
            if !clean_sec.is_empty() {
                let opts = LiveMorphOptions {
                    morph_bars: payload.morph_bars.clamp(0.25, 32.0),
                    curve: MorphCurve::SCurve,
                    quantize_beats: payload.quantized_beats.unwrap_or(0.0).max(0.0),
                };
                if let Err(err) = state.runtime.morph_to_section(clean_sec, opts) {
                    tracing::debug!(section = %clean_sec, error = %err, "Native morph_to_section skipped");
                }
            }
            Break(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::BackToArrangement(payload) => {
            ensure_session_launcher_synced(state);
            state
                .session_launcher
                .back_to_arrangement(&mut state.runtime, payload.now);
            if state.runtime.is_running {
                step_native_live_audio_block(state);
            }
            Break(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::SetPunchInPad(payload) => {
            let Some(fx) = PunchInFxKind::from_wire_slug(&payload.fx_slug) else {
                return Break(StudioBridgeResponse::Error {
                    message: format!("Unknown Punch-In FX slug '{}'", payload.fx_slug),
                });
            };
            state.master_punch_in_fx.set_pad(
                fx,
                payload.active,
                payload.intensity.clamp(0.05, 1.0),
            );
            if state.runtime.is_running {
                step_native_live_audio_block(state);
            }
            Break(snapshot_document_and_studio_response(state))
        }

        // ---- M39.8 Polyphonic Piano Roll, Multi-Bar Drums & DrumRack ----
        StudioDomainEvent::UpsertPolyphonicNote(p) => Break(apply_sequencer_result(
            state,
            upsert_polyphonic_note(
                &state.source,
                p.seq_index,
                p.step_index,
                PianoRollNoteEdit {
                    note_name: p.note_name,
                    velocity: p.velocity,
                    duration_steps: p.duration_steps,
                    ratchet: p.ratchet,
                    nudge_beats: p.nudge_beats,
                    param_locks: p.param_locks,
                },
            ),
            "Upsert polyphonic piano roll note",
        )),
        StudioDomainEvent::UpdatePolyphonicNoteFields(p) => Break(apply_sequencer_result(
            state,
            update_polyphonic_note_fields(
                &state.source,
                p.seq_index,
                p.step_index,
                p.pitch_midi,
                PolyphonicNoteFieldUpdate {
                    velocity: p.velocity,
                    duration_steps: p.duration_steps,
                    ratchet: p.ratchet,
                    nudge_beats: p.nudge_beats,
                },
            ),
            "Update polyphonic piano roll note fields",
        )),
        StudioDomainEvent::RemovePolyphonicNote(p) => Break(apply_sequencer_result(
            state,
            remove_polyphonic_note(&state.source, p.seq_index, p.step_index, p.pitch_midi),
            "Remove polyphonic piano roll note",
        )),
        StudioDomainEvent::SyncPolyphonicStep(p) => Break(apply_sequencer_result(
            state,
            sync_polyphonic_step(
                &state.source,
                p.seq_index,
                p.step_index,
                &p.notes,
                p.probability,
            ),
            "Sync polyphonic piano roll step",
        )),
        StudioDomainEvent::SetMelodicGridDivision(p) => Break(apply_sequencer_result(
            state,
            set_melodic_grid_division(&state.source, p.seq_index, &p.grid),
            "Set melodic grid division",
        )),
        StudioDomainEvent::SetStepMicroTimingNudge(p) => Break(apply_sequencer_result(
            state,
            set_step_micro_timing_nudge(
                &state.source,
                p.seq_index,
                p.step_index,
                p.pitch_midi,
                p.nudge_beats,
            ),
            "Set step micro-timing nudge",
        )),
        StudioDomainEvent::SetStepMelodicRatchet(p) => Break(apply_sequencer_result(
            state,
            set_step_melodic_ratchet(
                &state.source,
                p.seq_index,
                p.step_index,
                p.pitch_midi,
                p.ratchet,
            ),
            "Set step melodic ratchet",
        )),
        StudioDomainEvent::RecordPolyphonicMidiNotes(p) => {
            if p.notes.is_empty() {
                return Break(snapshot_document_and_studio_response(state));
            }
            let Some(seq_idx) = resolve_target_seq_index(state, p.seq_index, p.track_id.as_deref())
            else {
                return Break(StudioBridgeResponse::Error {
                    message: String::from(
                        "No melodic sequence available for record_polyphonic_midi_notes",
                    ),
                });
            };
            let mode = parse_midi_record_mode(p.record_mode.as_deref());
            Break(apply_sequencer_result(
                state,
                record_polyphonic_midi_notes(&state.source, seq_idx, &p.notes, mode, p.quantize),
                "Record polyphonic MIDI notes",
            ))
        }
        StudioDomainEvent::SetDrumPatternBars(p) => Break(apply_sequencer_result(
            state,
            set_drum_pattern_bars(&state.source, p.pattern_index, p.bars),
            "Set drum pattern bars",
        )),
        StudioDomainEvent::SetExtendedDrumStep(p) => {
            let parsed_state = p.state.as_deref().and_then(parse_drum_step_state);
            Break(apply_sequencer_result(
                state,
                set_drum_step_modifiers_with_flam(
                    &state.source,
                    p.pattern_index,
                    p.step_index,
                    DrumStepModifierUpdate {
                        state: parsed_state,
                        velocity: p.velocity,
                        probability: p.probability,
                        subdivision: p.subdivision,
                        is_flam: p.is_flam,
                    },
                ),
                "Set extended drum step",
            ))
        }
        StudioDomainEvent::SetDrumStepFlam(p) => Break(apply_sequencer_result(
            state,
            set_drum_step_flam(&state.source, p.pattern_index, p.step_index, p.is_flam),
            "Set drum step flam",
        )),
        StudioDomainEvent::SetDrumPatternSwing(p) => Break(apply_sequencer_result(
            state,
            set_drum_pattern_swing(&state.source, p.pattern_index, p.swing),
            "Set drum pattern swing",
        )),
        StudioDomainEvent::SetDrumGrooveTemplate(p) => Break(apply_sequencer_result(
            state,
            set_drum_groove_template(&state.source, &p.groove_tag),
            "Set drum groove template",
        )),
        StudioDomainEvent::BindDrumRackPadSample(p) => {
            let extra_samples = [p.sample_path.clone()];
            Break(apply_sequencer_result_with_samples(
                state,
                bind_drum_rack_pad_sample(
                    &state.source,
                    &p.rack_id,
                    p.pad_index,
                    &p.sample_path,
                    p.choke_group,
                ),
                &extra_samples,
                "Bind DrumRack pad sample",
            ))
        }
        StudioDomainEvent::SetDrumRackPadParam(p) => Break(apply_sequencer_result(
            state,
            set_drum_rack_pad_param(
                &state.source,
                &p.rack_id,
                p.pad_index,
                p.gain,
                p.pan,
                p.tune,
                p.choke_group,
            ),
            "Set DrumRack pad parameter",
        )),

        // ---- M40.5 Atomic Piano Roll Expressive Tools & Live Session Recording ----
        StudioDomainEvent::SetSessionRecordingArmed(p) => {
            ensure_session_launcher_synced(state);
            let beat = p
                .current_beat
                .unwrap_or(state.runtime.current_beat)
                .max(0.0);
            state.session_launcher.set_recording_armed(p.armed, beat);
            if !p.armed && p.commit_spans {
                let spans = state.session_launcher.recorded_spans();
                if !spans.is_empty() {
                    let bpb = if state.runtime.beats_per_bar > 0.0 {
                        state.runtime.beats_per_bar
                    } else {
                        4.0
                    };
                    let updated = commit_session_spans_to_source(&state.source, &spans, bpb);
                    return Break(super::apply_lane_workspace_mutation_and_persist(
                        state,
                        updated,
                        "Commit live session recording spans",
                    ));
                }
            }
            Break(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::MovePolyphonicNotes(p) => Break(apply_sequencer_result(
            state,
            move_polyphonic_notes(&state.source, p.seq_index, &p.moves),
            "Move polyphonic piano roll notes",
        )),
        StudioDomainEvent::DeletePolyphonicNotes(p) => Break(apply_sequencer_result(
            state,
            delete_polyphonic_notes(&state.source, p.seq_index, &p.targets),
            "Delete polyphonic piano roll notes",
        )),
        StudioDomainEvent::ResizePolyphonicNotes(p) => Break(apply_sequencer_result(
            state,
            resize_polyphonic_notes(&state.source, p.seq_index, &p.resizes),
            "Resize polyphonic piano roll notes",
        )),
        StudioDomainEvent::PastePolyphonicNotes(p) => Break(apply_sequencer_result(
            state,
            paste_polyphonic_notes(&state.source, p.seq_index, &p.inserts),
            "Paste polyphonic piano roll notes",
        )),
        StudioDomainEvent::HumanizeMelodicSequence(p) => Break(apply_sequencer_result(
            state,
            humanize_melodic_sequence(
                &state.source,
                p.seq_index,
                &HumanizeOptions {
                    timing_beats: p.timing_beats,
                    velocity_amount: p.velocity_amount,
                    seed: p.seed,
                    selected_only: p.selected_only,
                },
            ),
            "Humanize melodic sequence",
        )),
        StudioDomainEvent::StrumMelodicSequence(p) => Break(apply_sequencer_result(
            state,
            strum_melodic_sequence(
                &state.source,
                p.seq_index,
                &StrumOptions {
                    spread_beats: p.spread_beats,
                    direction: p.direction,
                    velocity_ramp: p.velocity_ramp,
                    target_steps: p.target_steps,
                },
            ),
            "Strum melodic sequence chords",
        )),
        StudioDomainEvent::LegatoMelodicSequence(p) => Break(apply_sequencer_result(
            state,
            legato_melodic_sequence(
                &state.source,
                p.seq_index,
                &LegatoOptions {
                    gap_steps: p.gap_steps,
                    max_duration_steps: p.max_duration_steps,
                    target_steps: p.target_steps,
                },
            ),
            "Legato melodic sequence",
        )),
        StudioDomainEvent::ApplyExpressionCurveToSequence(p) => {
            let Some(lane) = ExpressionLaneKind::from_wire_slug(&p.lane) else {
                return Break(StudioBridgeResponse::Error {
                    message: format!("Unknown piano roll expression lane '{}'", p.lane),
                });
            };
            Break(apply_sequencer_result(
                state,
                apply_expression_curve_to_sequence(&state.source, p.seq_index, lane, &p.points),
                "Apply expression curve to melodic sequence",
            ))
        }
        StudioDomainEvent::NoteOff(p) => {
            let resolved_note = p.pitch.or_else(|| {
                p.note_name
                    .as_deref()
                    .and_then(crate::theory::parse_note)
                    .map(|n| (n.midi.round() as i32).clamp(0, 127) as u8)
            });
            if let Some(midi_byte) = resolved_note {
                let channel = match p.channel {
                    Some(ch) => ch.min(15),
                    None => 0,
                };
                let target_inst = if p.instrument_id.trim().is_empty() {
                    state.active_track_id.clone().or_else(|| {
                        state
                            .lens
                            .instruments
                            .first()
                            .map(|i| i.instrument_id.clone())
                    })
                } else {
                    Some(resolve_script_track_ident(&p.instrument_id, &state.lens))
                        .filter(|s| !s.is_empty())
                };
                let mut idx = 0usize;
                while idx < state.pending_note_offs.len() {
                    let matches_note = state.pending_note_offs[idx].note == midi_byte;
                    let matches_inst = target_inst.as_deref().is_none_or(|inst| {
                        state.pending_note_offs[idx]
                            .instrument_id
                            .eq_ignore_ascii_case(inst)
                    }) || state.pending_note_offs[idx]
                        .instrument_id
                        .eq_ignore_ascii_case(&p.instrument_id);
                    if matches_note && matches_inst {
                        let removed = state.pending_note_offs.remove(idx);
                        state.runtime.inject_midi_event(
                            &removed.instrument_id,
                            audio_engine::MidiEvent::NoteOff {
                                channel: removed.channel,
                                note: removed.note,
                                velocity: 0.0,
                            },
                        );
                    } else {
                        idx += 1;
                    }
                }
                if let Some(ref inst) = target_inst {
                    state.runtime.inject_midi_event(
                        inst,
                        audio_engine::MidiEvent::NoteOff {
                            channel,
                            note: midi_byte,
                            velocity: 0.0,
                        },
                    );
                }
                if state.runtime.is_running {
                    step_native_live_audio_block(state);
                }
            }
            Break(StudioBridgeResponse::Ok)
        }
        StudioDomainEvent::SetCellFollowAction(p) => {
            let sec = p
                .section_name
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().trim_start_matches('#').to_string())
                .or_else(|| {
                    state
                        .lens
                        .sections
                        .get(p.scene_index)
                        .map(|s| s.name.trim_start_matches('#').to_string())
                })
                .unwrap_or_else(|| String::from("intro"));
            let ident = resolve_script_track_ident(&p.track_id, &state.lens);
            if ident.trim().is_empty() {
                return Break(StudioBridgeResponse::Error {
                    message: String::from("Missing track_id for set_cell_follow_action"),
                });
            }
            ensure_session_launcher_synced(state);
            let effective_repeats = p.repeats.filter(|&r| r > 0);
            let _applied = state.session_launcher.set_cell_follow_action_by_name(
                &sec,
                &ident,
                &p.action,
                effective_repeats,
            );
            let updated = upsert_cell_follow_action_in_source(
                &state.source,
                &sec,
                &ident,
                &p.action,
                effective_repeats,
            );
            Break(super::apply_lane_workspace_mutation_and_persist(
                state,
                updated,
                &format!("Set cell follow action #{sec}.{ident} {}", p.action),
            ))
        }
        StudioDomainEvent::UpdateTrackEqBand(p) => {
            let ident = resolve_script_track_ident(&p.track_id, &state.lens);
            let Some(band) = EqBandId::from_wire_slug(&p.band) else {
                return Break(StudioBridgeResponse::Error {
                    message: format!("Unknown EQ band '{}'", p.band),
                });
            };
            let shape = match p.shape.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw_shape) => match parse_eq_band_shape_wire(raw_shape) {
                    Some(sh) => Some(sh),
                    None => {
                        return Break(StudioBridgeResponse::Error {
                            message: format!("Unknown EQ band shape '{raw_shape}'"),
                        });
                    }
                },
                None => None,
            };
            Break(apply_sequencer_result(
                state,
                update_track_eq_band_with_shape(
                    &state.source,
                    &ident,
                    band,
                    p.freq_hz,
                    p.gain_db,
                    p.q,
                    shape,
                ),
                "Update track parametric EQ band",
            ))
        }
        other => Continue(other),
    }
}
