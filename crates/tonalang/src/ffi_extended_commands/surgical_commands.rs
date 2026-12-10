use crate::{
    ffi::{
        StudioBridgeResponse, StudioInnerState, ffi_collab_dispatch::execute_live_runtime_command,
    },
    ffi_studio_state::apply_ui_intent_source_and_persist,
    lens::{cleanup_removed_fx_declaration, extract_document_lens, sanitize_inserted_fx_source},
};

pub fn execute_surgical_lens_command(
    guard: &mut StudioInnerState,
    request: crate::ffi::StudioBridgeRequest,
) -> StudioBridgeResponse {
    use audio_engine::theory::parse_note;

    use crate::{
        ffi::{DEFAULT_STEP_FRAMES, StudioBridgeRequest},
        ffi_studio_events::ffi_studio_events_ext::{
            InCodeScrubParams, handle_audition_sample_slice, handle_consolidate_clips,
            handle_spawn_sample_chop, resolve_and_scrub_in_code_value,
            resolve_and_select_in_code_tag,
        },
        lens::{
            TonaWorkspaceLens, append_piano_roll_step, bake_punch_in_fx,
            drums::{
                add_drum_voice, convert_drum_euclidean_to_steps, set_drum_euclidean_with_rotation,
                set_drum_step_modifiers, update_drum_step_cell,
            },
            duplicate_section, fix_progression_loops_in_source, get_touch_completions,
            remove_device_from_chain, remove_effect_from_chain, reorder_device_in_chain,
            reorder_sections, resize_section_beats, set_drum_step_cell,
            set_melodic_sequence_bar_count, spawn_instrument_in_script, transpose_melodic_sequence,
            update_piano_roll_step,
        },
    };

    match request {
        StudioBridgeRequest::ScrubInCodeValue {
            start_byte,
            end_byte,
            new_value,
            unit,
        } => apply_surgical_res(
            guard,
            resolve_and_scrub_in_code_value(
                &guard.source,
                &InCodeScrubParams {
                    start_byte: Some(start_byte),
                    end_byte: Some(end_byte),
                    new_value: Some(new_value),
                    unit: unit.as_deref(),
                    ..InCodeScrubParams::default()
                },
            ),
            "Scrub value",
        ),
        StudioBridgeRequest::ScrubInCodeValueAtLine {
            start_byte,
            end_byte,
            new_value,
            unit,
            line,
            col,
            delta,
        } => apply_surgical_res(
            guard,
            resolve_and_scrub_in_code_value(
                &guard.source,
                &InCodeScrubParams {
                    start_byte,
                    end_byte,
                    new_value,
                    unit: unit.as_deref(),
                    line,
                    col,
                    delta,
                },
            ),
            "Scrub value",
        ),
        StudioBridgeRequest::SelectInCodeTag {
            start_byte,
            end_byte,
            new_tag,
        } => apply_surgical_res(
            guard,
            resolve_and_select_in_code_tag(&guard.source, start_byte, end_byte, None, &new_tag),
            "Select tag",
        ),
        StudioBridgeRequest::SelectInCodeTagAtLine {
            start_byte,
            end_byte,
            line,
            new_tag,
        } => apply_surgical_res(
            guard,
            resolve_and_select_in_code_tag(&guard.source, start_byte, end_byte, line, &new_tag),
            "Select tag",
        ),
        StudioBridgeRequest::GetTouchCompletions { cursor_byte } => {
            let items = get_touch_completions(&guard.source, cursor_byte);
            StudioBridgeResponse::Completions { items }
        }
        StudioBridgeRequest::UpdatePianoRollStep {
            seq_index,
            step_index,
            note_names,
            velocity,
            duration_steps,
            probability,
        } => apply_surgical_res(
            guard,
            update_piano_roll_step(
                &guard.source,
                seq_index,
                step_index,
                note_names,
                velocity,
                duration_steps,
                probability,
            ),
            "Edit piano roll step",
        ),
        StudioBridgeRequest::AppendPianoRollStep {
            seq_index,
            note_name,
            root_note,
            chord_quality,
            velocity,
        } => {
            let resolved_note = if !note_name.trim().is_empty() {
                note_name
            } else if let Some(rn) = root_note.filter(|s| !s.trim().is_empty()) {
                let quality = chord_quality.as_deref().map_or("", str::trim);
                format!("{}{quality}", rn.trim())
            } else {
                String::from("C4")
            };
            apply_surgical_res(
                guard,
                append_piano_roll_step(&guard.source, seq_index, &resolved_note, velocity),
                "Append piano roll step",
            )
        }
        StudioBridgeRequest::TransposeSequence {
            seq_index,
            semitones,
        } => apply_surgical_res(
            guard,
            transpose_melodic_sequence(&guard.source, seq_index, semitones),
            "Transpose sequence",
        ),
        StudioBridgeRequest::AuditionNote {
            instrument_id,
            note_name,
            velocity,
        } => {
            const AUDITION_GATE_SECONDS: f32 = 0.25;
            if let Some(note_info) = parse_note(&note_name) {
                let midi_byte = (note_info.midi.round() as i32).clamp(0, 127) as u8;
                let vel_f32 = velocity.clamp(0.0, 1.0);
                let gate_frames = ((guard.runtime.sample_rate.max(8_000.0) * AUDITION_GATE_SECONDS)
                    .round() as usize)
                    .max(DEFAULT_STEP_FRAMES * 4);
                crate::ffi::ffi_collab_dispatch::runtime_and_style::schedule_pending_note_off(
                    guard,
                    instrument_id.clone(),
                    0,
                    midi_byte,
                    gate_frames + DEFAULT_STEP_FRAMES,
                );
                guard.runtime.inject_midi_event(
                    &instrument_id,
                    audio_engine::MidiEvent::NoteOn {
                        channel: 0,
                        note: midi_byte,
                        velocity: vel_f32,
                    },
                );
                crate::ffi::ffi_collab_dispatch::runtime_and_style::step_studio_live_block(
                    guard,
                    DEFAULT_STEP_FRAMES,
                );
            }
            let telemetry = guard
                .runtime
                .capture_telemetry_frame(&guard.last_left, &guard.last_right);
            StudioBridgeResponse::Telemetry { telemetry }
        }
        StudioBridgeRequest::AuditionSampleSlice {
            instrument_id,
            slice_index,
            velocity,
        } => handle_audition_sample_slice(guard, instrument_id, slice_index, velocity),
        StudioBridgeRequest::SetDrumStep {
            pattern_index,
            step_index,
            state,
            velocity,
        } => apply_surgical_res(
            guard,
            set_drum_step_cell(&guard.source, pattern_index, step_index, state, velocity),
            "Set drum step",
        ),
        StudioBridgeRequest::SetDrumStepModifiers {
            pattern_index,
            step_index,
            velocity,
            chance,
            ratchet,
        } => {
            let res = if let (Some(v), Some(p), Some(r)) = (velocity, chance, ratchet) {
                let state = guard
                    .lens
                    .drum_patterns
                    .get(pattern_index)
                    .and_then(|pat| pat.cells.get(step_index))
                    .map_or(crate::lens::DrumStepState::Hit, |c| c.state);
                update_drum_step_cell(&guard.source, pattern_index, step_index, state, v, p, r)
            } else {
                set_drum_step_modifiers(
                    &guard.source,
                    pattern_index,
                    step_index,
                    None,
                    velocity,
                    chance,
                    ratchet,
                )
            };
            apply_surgical_res(guard, res, "Set drum step modifiers")
        }
        StudioBridgeRequest::SetDrumEuclidean {
            pattern_index,
            hits,
            steps,
            rotation,
        } => {
            const DEFAULT_EUCLID_ROTATION: usize = 0;
            apply_surgical_res(
                guard,
                set_drum_euclidean_with_rotation(
                    &guard.source,
                    pattern_index,
                    hits,
                    steps,
                    rotation.unwrap_or(DEFAULT_EUCLID_ROTATION),
                ),
                "Set drum Euclidean",
            )
        }
        StudioBridgeRequest::ConvertDrumEuclideanToSteps { pattern_index } => apply_surgical_res(
            guard,
            convert_drum_euclidean_to_steps(&guard.source, pattern_index),
            "Convert drum Euclidean to steps",
        ),
        StudioBridgeRequest::AddDrumVoice {
            section_index,
            voice_name,
        } => {
            let doc_lens = extract_document_lens(&guard.source);
            let section_name = doc_lens
                .sections
                .get(section_index)
                .map(|s| s.name.as_str());
            apply_surgical_res(
                guard,
                add_drum_voice(&guard.source, section_name, &voice_name),
                "Add drum voice",
            )
        }
        StudioBridgeRequest::ReorderSections { from_idx, to_idx } => apply_surgical_res(
            guard,
            reorder_sections(&guard.source, from_idx, to_idx),
            "Reorder sections",
        ),
        StudioBridgeRequest::ResizeSection {
            section_idx,
            new_duration_beats,
        } => apply_surgical_res(
            guard,
            resize_section_beats(&guard.source, section_idx, new_duration_beats),
            "Resize section",
        ),
        StudioBridgeRequest::DuplicateSection {
            section_idx,
            new_name,
        } => apply_surgical_res(
            guard,
            duplicate_section(&guard.source, section_idx, &new_name),
            "Duplicate section",
        ),
        StudioBridgeRequest::FixProgressionLoops => apply_surgical_res(
            guard,
            fix_progression_loops_in_source(&guard.source),
            "Fix chord loop multipliers",
        ),
        StudioBridgeRequest::SetMelodicBarCount {
            seq_index,
            length_bars,
        } => apply_surgical_res(
            guard,
            set_melodic_sequence_bar_count(&guard.source, seq_index, length_bars),
            "Resize melodic clip bar count",
        ),
        StudioBridgeRequest::SetLinkEnabled { enabled } => {
            guard.link_sync.set_enabled(enabled);
            if enabled {
                guard.link_sync.publish_local_transport(
                    guard.runtime.is_running,
                    guard.runtime.current_beat,
                    guard.runtime.bpm,
                );
            }
            StudioBridgeResponse::LinkStatus(guard.link_sync.status_snapshot())
        }
        StudioBridgeRequest::GetLinkStatus => {
            StudioBridgeResponse::LinkStatus(guard.link_sync.status_snapshot())
        }
        StudioBridgeRequest::InsertEffect {
            instrument_id,
            effect_module,
            slot_index,
        }
        | StudioBridgeRequest::InsertEffectAtSlot {
            instrument_id,
            effect_module,
            slot_index,
        } => execute_insert_effect(guard, &instrument_id, &effect_module, slot_index),
        StudioBridgeRequest::RemoveEffect {
            instrument_id,
            effect_id,
            slot_index,
        } => {
            if slot_index == Some(0) {
                return StudioBridgeResponse::Error {
                    message: String::from("Cannot remove the instrument generator at slot 0"),
                };
            }
            let removal = if let Some(slot_one_based) = slot_index {
                let fx_idx = slot_one_based.saturating_sub(1);
                remove_device_from_chain(&guard.source, &instrument_id, fx_idx).or_else(
                    |slot_err| {
                        tracing::debug!(
                            error = %slot_err,
                            "Slot-based remove_device_from_chain fallback to effect_id"
                        );
                        remove_effect_from_chain(&guard.source, &instrument_id, &effect_id).or_else(
                            |_err| {
                                remove_device_from_chain(
                                    &guard.source,
                                    &instrument_id,
                                    effect_id.as_str(),
                                )
                            },
                        )
                    },
                )
            } else {
                remove_effect_from_chain(&guard.source, &instrument_id, &effect_id).or_else(
                    |_err| {
                        remove_device_from_chain(&guard.source, &instrument_id, effect_id.as_str())
                    },
                )
            };
            match removal {
                Ok(res) => {
                    let candidate = cleanup_removed_fx_declaration(res.new_source, &effect_id);
                    apply_ui_intent_source_and_persist(guard, candidate, true, "Remove effect")
                }
                Err(message) => StudioBridgeResponse::Error { message },
            }
        }
        StudioBridgeRequest::ReorderDeviceInChain {
            instrument_id,
            from_index,
            to_index,
        } => {
            if let Some(track_src) = guard.workspace.track_sources.get(&instrument_id).cloned()
                && let Some(inst) = extract_document_lens(&track_src)
                    .instruments
                    .iter()
                    .find(|i| i.instrument_id == instrument_id)
                && let (Some(a), Some(b)) =
                    (inst.effects.get(from_index), inst.effects.get(to_index))
            {
                match TonaWorkspaceLens::reorder_device_in_pipe_chain(
                    &track_src,
                    &a.effect_id,
                    &b.effect_id,
                ) {
                    Ok(reordered_track) => {
                        guard
                            .workspace
                            .track_sources
                            .insert(instrument_id.clone(), reordered_track);
                    }
                    Err(err) => {
                        tracing::debug!(
                            instrument_id = %instrument_id,
                            error = %err,
                            "Pipe-chain reorder skipped on track stem"
                        );
                    }
                }
            }
            apply_surgical_res(
                guard,
                reorder_device_in_chain(&guard.source, &instrument_id, from_index, to_index),
                "Reorder device in chain",
            )
        }
        StudioBridgeRequest::SpawnInstrument {
            var_name,
            module_type,
        } => apply_surgical_res(
            guard,
            spawn_instrument_in_script(&guard.source, &var_name, &module_type),
            "Spawn instrument",
        ),
        StudioBridgeRequest::SpawnSampleChop {
            var_name,
            sample_path,
            slice_count,
        } => handle_spawn_sample_chop(guard, var_name, sample_path, slice_count),
        StudioBridgeRequest::ConsolidateClips {
            track_id,
            clip_ids,
            start_beat,
            duration_beats,
        } => handle_consolidate_clips(guard, track_id, clip_ids, start_beat, duration_beats),
        StudioBridgeRequest::BakePunchInFx {
            target_id,
            fx_method,
            args_code,
            section_idx,
        } => apply_surgical_res(
            guard,
            bake_punch_in_fx(
                &guard.source,
                &target_id,
                &fx_method,
                &args_code,
                section_idx,
            ),
            "Bake punch-in FX",
        ),
        other => execute_live_runtime_command(guard, other),
    }
}

fn apply_surgical_res(
    guard: &mut StudioInnerState,
    res: Result<crate::lens::SurgicalEditResult, String>,
    desc: &str,
) -> StudioBridgeResponse {
    match res {
        Ok(r) => apply_ui_intent_source_and_persist(guard, r.new_source, true, desc),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

fn execute_insert_effect(
    guard: &mut StudioInnerState,
    instrument_id: &str,
    effect_module: &str,
    slot_index: Option<usize>,
) -> StudioBridgeResponse {
    use crate::lens::{
        extract_track_device_chain, insert_device_in_chain, insert_effect_into_chain,
    };
    const APPEND_DEVICE_SLOT_INDEX: usize = 1024;
    let chain_slot = slot_index.map_or(APPEND_DEVICE_SLOT_INDEX, |s| s.saturating_sub(1));
    let has_pipe =
        (!guard.holding_last_known_good
            && guard.lens.instruments.iter().any(|i| {
                i.instrument_id.eq_ignore_ascii_case(instrument_id) && i.pipe_span.is_some()
            }))
            || guard.source.lines().any(|l| {
                l.trim_start()
                    .strip_prefix(instrument_id)
                    .is_some_and(|rest| rest.trim_start().starts_with('>'))
                    && !l.contains("->")
            });
    let prefer_device_chain = !has_pipe
        && (extract_track_device_chain(&guard.source, instrument_id).is_ok_and(|c| {
            slot_index.is_some() || !c.devices.is_empty() || c.base_constructor.contains('(')
        }) || guard.lens.device_chains.iter().any(|c| {
            c.track_name.eq_ignore_ascii_case(instrument_id)
                && (!c.devices.is_empty() || c.base_constructor.contains('('))
        }));
    let method_snippet = if let Some(after_dot) = effect_module.trim().strip_prefix('.') {
        if let Some((head, tail)) = after_dot.split_once('(') {
            let canon = crate::lens::devices::canonical_fx_chain_method(head);
            format!(".{canon}({tail}")
        } else {
            format!(
                ".{}()",
                crate::lens::devices::canonical_fx_chain_method(after_dot)
            )
        }
    } else if let Some((head, tail)) = effect_module.trim().split_once('(') {
        let canon = crate::lens::devices::canonical_fx_chain_method(head);
        format!(".{canon}({tail}")
    } else {
        format!(
            ".{}()",
            crate::lens::devices::canonical_fx_chain_method(effect_module)
        )
    };
    let res = if prefer_device_chain {
        insert_device_in_chain(&guard.source, instrument_id, &method_snippet, chain_slot).or_else(
            |chain_err| {
                tracing::debug!(error = %chain_err, "insert_device_in_chain fallback to pipe chain");
                insert_effect_into_chain(&guard.source, instrument_id, effect_module)
            },
        )
    } else {
        insert_effect_into_chain(&guard.source, instrument_id, effect_module).or_else(|pipe_err| {
            tracing::debug!(error = %pipe_err, "insert_effect_into_chain fallback to device chain");
            insert_device_in_chain(&guard.source, instrument_id, &method_snippet, chain_slot)
        })
    };
    match res {
        Ok(r) => apply_ui_intent_source_and_persist(
            guard,
            sanitize_inserted_fx_source(&guard.source, instrument_id, effect_module, r),
            true,
            "Insert effect",
        ),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
        workspace::{TonaWorkspace, export_workspace_to_midi_smf},
    };

    #[test]
    fn test_insert_effect_and_multi_track_midi_import() {
        let dir = std::env::temp_dir().join("tona_m1139_insert_fx_test");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("remove stale insert_fx test dir");
        }
        let inst = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("studio");
        let load_resp = inst.execute_command(StudioBridgeRequest::LoadScript {
            code: crate::formatter::format_script(
                r#"sub = PolySynth(cutoff: 160hz, res: 0.25)
#drop 4bars {
    sub [C2 _ C2 Eb2]
}
"#,
            ),
            quantized: false,
        });
        assert!(!matches!(load_resp, StudioBridgeResponse::Error { .. }));
        let StudioBridgeResponse::DocumentUpdated { code, .. } =
            inst.execute_command(StudioBridgeRequest::InsertEffect {
                instrument_id: "sub".into(),
                effect_module: "AutoPan".into(),
                slot_index: None,
            })
        else {
            panic!("Expected DocumentUpdated");
        };
        assert!(
            code.contains("sub = PolySynth(cutoff: 160hz, res: 0.25).autopan()")
                || code.contains("sub = PolySynth(cutoff: 160hz, res: 0.25).auto_pan()"),
            "Unexpected code after InsertEffect:\n{code}"
        );
        assert!(!code.contains("sub_autopan_1"));

        let mut ws = TonaWorkspace::new_starter("MIDI Import FFI Test", 132.0);
        ws.upsert_track(
            "lead",
            "Lead",
            "#00E5FF",
            r#"lead_syn = PolySynth(waveform: #saw)
lead_syn > out
#main 1bar {
    lead_syn [F3:4@0.9 Ab3:4@0.75 C4:4@1 Eb4:4@0.8]
}
"#,
        );
        ws.upsert_track(
            "bass",
            "Bass",
            "#7C4DFF",
            r#"bass_syn = Synth(waveform: #saw)
bass_syn > out
#main 1bar {
    bass_syn [F1:8@0.95 C2:8@0.85]
}
"#,
        );
        let midi_bytes = export_workspace_to_midi_smf(&ws);
        let StudioBridgeResponse::DocumentUpdated { code: midi_src, .. } =
            inst.execute_command(StudioBridgeRequest::ImportMidiBytes {
                midi_bytes,
                append: None,
                mode: None,
            })
        else {
            panic!("Expected DocumentUpdated from ImportMidiBytes");
        };
        assert!(
            midi_src.contains("F3:4@0.9")
                && midi_src.contains("Eb4:4@0.8")
                && midi_src.contains("F1:8@0.95"),
            "Unexpected midi_src:\n{midi_src}"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup insert_fx test dir");
    }
}
