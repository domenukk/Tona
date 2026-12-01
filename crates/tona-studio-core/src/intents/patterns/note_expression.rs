#[cfg(feature = "tonalang")]
use alloc::vec::Vec;
use alloc::{format, string::String};

use tona_studio_protocol::ids::{Beat, ClipId, NoteId, TrackId};

use super::{commit_pattern_delta, find_clip_mut};
#[cfg(feature = "tonalang")]
use super::{ensure_melodic_sequence_in_code, sync_note_step_in_code};
#[cfg(feature = "tonalang")]
use crate::state::NoteState;
use crate::{
    intents::{Reject, StateDelta},
    state::StudioState,
};

#[cfg(feature = "tonalang")]
fn build_note_edit_from_state(
    note: &NoteState,
    step_idx: usize,
    step_beats: f64,
    existing_locks: Option<&str>,
) -> tonalang::lens::piano_roll::PianoRollNoteEdit {
    let note_name = tonalang::theory::midi_to_note_name(f64::from(note.pitch));
    let velocity = (((f32::from(note.velocity) / 127.0) * 100.0).round() / 100.0).clamp(0.01, 1.0);
    let duration_steps = ((note.duration.0 / step_beats) as f32).clamp(0.125, 128.0);
    let ratchet = note
        .expressions
        .get("ratchet")
        .or_else(|| note.expressions.get("subdivision"))
        .map(|&v| (v.round() as u8).clamp(1, 8))
        .filter(|&r| r > 1);
    let expr_nudge = note
        .expressions
        .get("nudge")
        .or_else(|| note.expressions.get("micro_timing"))
        .copied();
    let frac_nudge = (note.start.0 - (step_idx as f64 * step_beats)) as f32;
    let nudge_beats = expr_nudge
        .or_else(|| (frac_nudge.abs() >= 0.001).then_some(frac_nudge))
        .map(|n| n.clamp(-0.45, 0.45));

    let mut lock_parts: Vec<String> = Vec::new();
    if let Some(raw_locks) = existing_locks {
        let stripped = raw_locks
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')');
        for part in stripped.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !trimmed.to_ascii_lowercase().starts_with("nudge:") {
                lock_parts.push(String::from(trimmed));
            }
        }
    }
    let mut step_prob_ignored = 1.0_f32;
    for (k, &v) in &note.expressions {
        let low = k.trim().to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "ratchet"
                | "subdivision"
                | "nudge"
                | "micro_timing"
                | "chance"
                | "probability"
                | "prob"
        ) {
            continue;
        }
        if let Some(formatted) = format_note_expression_lock(k, v, &mut step_prob_ignored) {
            let key_prefix = formatted.split(':').next().unwrap_or("");
            lock_parts.retain(|p| {
                !p.split(':')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case(key_prefix.trim())
            });
            lock_parts.push(formatted);
        }
    }
    let param_locks = (!lock_parts.is_empty()).then(|| format!("({})", lock_parts.join(", ")));

    tonalang::lens::piano_roll::PianoRollNoteEdit {
        note_name,
        velocity: Some(velocity),
        duration_steps: Some(duration_steps),
        ratchet,
        nudge_beats,
        param_locks,
    }
}

/// Synchronizes ALL polyphonic notes belonging to `step_idx` from `clip.notes` into canonical `.tona`
/// without overwriting or truncating sibling notes on that beat.
#[cfg(feature = "tonalang")]
pub(super) fn sync_clip_step_from_notes(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    step_idx: usize,
) -> Result<(), Reject> {
    if state.code_text.is_empty() {
        return Ok(());
    }
    let prev_code = state.code_text.clone();
    let track_name = state
        .find_track(track_id)
        .map_or_else(String::new, |t| t.name.clone());
    let slug = crate::intents::mixer::sanitize_script_identifier(&track_name);
    let pre_lens = tonalang::lens::extract_document_lens(&prev_code);
    let step_beats = pre_lens
        .melodic_sequences
        .iter()
        .find(|s| {
            s.instrument_id.eq_ignore_ascii_case(&track_name)
                || s.instrument_id.eq_ignore_ascii_case(&slug)
        })
        .map_or(0.25, |s| {
            if s.step_duration_beats > 0.0 {
                s.step_duration_beats
            } else {
                0.25
            }
        });
    let notes_at_step: Vec<NoteState> =
        state
            .find_clip(track_id, clip_id)
            .map_or_else(Vec::new, |clip| {
                clip.notes
                    .iter()
                    .filter(|n| ((n.start.0 / step_beats).round().max(0.0) as usize) == step_idx)
                    .cloned()
                    .collect()
            });

    let seed_name = notes_at_step
        .first()
        .map(|n| tonalang::theory::midi_to_note_name(f64::from(n.pitch)));
    let seed_pair = seed_name.as_deref().map(|nm| (step_idx, nm));
    let Some(seq_idx) = ensure_melodic_sequence_in_code(state, track_id, seed_pair) else {
        return Ok(());
    };
    let cur_lens = tonalang::lens::extract_document_lens(&state.code_text);
    let existing_step = cur_lens
        .melodic_sequences
        .get(seq_idx)
        .and_then(|s| s.steps.get(step_idx));
    let step_prob = existing_step.map_or(1.0, |s| s.probability);

    let edits: Vec<tonalang::lens::piano_roll::PianoRollNoteEdit> = notes_at_step
        .iter()
        .map(|note| {
            let ex_locks = existing_step.and_then(|s| {
                s.pitches
                    .iter()
                    .find(|p| p.midi == note.pitch)
                    .and_then(|p| p.param_locks.as_deref())
                    .or(s.param_locks.as_deref())
            });
            build_note_edit_from_state(note, step_idx, step_beats, ex_locks)
        })
        .collect();

    let edit = tonalang::lens::piano_roll::sync_polyphonic_step(
        &state.code_text,
        seq_idx,
        step_idx,
        &edits,
        step_prob,
    )
    .map_err(|err| Reject::new(422, err))?;
    crate::intents::validate_ui_intent_candidate_source_against(&prev_code, &edit.new_source)?;
    state.code_text = edit.new_source;
    Ok(())
}

pub(super) fn set_note_velocity(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    note_ids: &[NoteId],
    velocity: u8,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    let clamped_vel = velocity.clamp(1, 127);
    let mut modified = 0;
    #[cfg(feature = "tonalang")]
    let mut affected_steps = Vec::new();
    for note in &mut clip.notes {
        if note_ids.contains(&note.id) {
            note.velocity = clamped_vel;
            #[cfg(feature = "tonalang")]
            {
                let step_idx = (note.start.0 * 4.0).round().max(0.0) as usize;
                if !affected_steps.contains(&step_idx) {
                    affected_steps.push(step_idx);
                }
            }
            modified += 1;
        }
    }
    if modified == 0 {
        return Err(Reject::not_found("No matching notes found to set velocity"));
    }
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        for step_idx in affected_steps {
            sync_clip_step_from_notes(state, track_id, clip_id, step_idx)?;
        }
    }
    Ok(commit_pattern_delta(
        state,
        format!("Set velocity to {clamped_vel} on {modified} notes"),
    ))
}

#[cfg(feature = "tonalang")]
fn format_note_expression_lock(
    expression_kind: &str,
    value: f32,
    step_prob: &mut f32,
) -> Option<String> {
    let norm = expression_kind.trim().to_ascii_lowercase();
    if matches!(norm.as_str(), "chance" | "probability" | "prob") {
        *step_prob = (if value > 1.0 { value / 100.0 } else { value }).clamp(0.0, 1.0);
        None
    } else if matches!(norm.as_str(), "cutoff" | "filter") {
        let hz = if (0.0..=1.0).contains(&value) {
            20.0 * 1000.0_f64.powf(f64::from(value))
        } else {
            f64::from(value)
        };
        Some(format!(
            "cutoff: {}hz",
            hz.clamp(20.0, 20000.0).round() as u32
        ))
    } else if norm.contains("bend") || norm.contains("pitch") || norm.contains("mpe") {
        let st = if norm.contains("mpe") && (0.0..=1.0).contains(&value) {
            (value - 0.5) * 24.0
        } else {
            value
        };
        Some(format!("bend: {st:.1}"))
    } else if norm == "pan" {
        let pv = if (0.0..=1.0).contains(&value) {
            value * 2.0 - 1.0
        } else {
            value
        };
        Some(format!("pan: {:.2}", pv.clamp(-1.0, 1.0)))
    } else if matches!(norm.as_str(), "nudge" | "micro_timing") {
        let clamped = value.clamp(-0.45, 0.45);
        Some(format!("nudge: {clamped:.3}"))
    } else if matches!(norm.as_str(), "ratchet" | "subdivision") {
        None
    } else {
        Some(format!("{norm}: {value:.2}"))
    }
}

pub(super) fn set_note_expression(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    note_id: NoteId,
    expression_kind: String,
    value: f32,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    let note = clip
        .notes
        .iter_mut()
        .find(|n| n.id == note_id)
        .ok_or_else(|| Reject::not_found(format!("Note {note_id} not found in clip {clip_id}")))?;
    note.expressions.insert(expression_kind.clone(), value);
    #[cfg(feature = "tonalang")]
    let step_info = (note.start.0, note.pitch, note.velocity, note.duration.0);
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        let (note_start, pitch, vel, dur) = step_info;
        let prev_code = state.code_text.clone();
        let track_name = state
            .find_track(track_id)
            .map_or_else(String::new, |t| t.name.clone());
        let slug = crate::intents::mixer::sanitize_script_identifier(&track_name);
        let prev_lens = tonalang::lens::extract_document_lens(&prev_code);
        let had_existing_seq = prev_lens.melodic_sequences.iter().any(|s| {
            s.instrument_id.eq_ignore_ascii_case(&track_name)
                || s.instrument_id.eq_ignore_ascii_case(&slug)
        });
        let seed_note = tonalang::theory::midi_to_note_name(f64::from(pitch));
        let default_step_idx = (note_start * 4.0).round().max(0.0) as usize;
        if let Some(seq_idx) =
            ensure_melodic_sequence_in_code(state, track_id, Some((default_step_idx, &seed_note)))
        {
            let doc_lens = tonalang::lens::extract_document_lens(&state.code_text);
            let seq = doc_lens.melodic_sequences.get(seq_idx);
            let step_beats = seq.map_or(0.25, |s| {
                if s.step_duration_beats > 0.0 {
                    s.step_duration_beats
                } else {
                    0.25
                }
            });
            let step_idx = (note_start / step_beats).round().max(0.0) as usize;
            let active = if had_existing_seq {
                seq.and_then(|s| s.steps.get(step_idx))
                    .filter(|s| !s.is_rest && !s.is_tie)
            } else {
                None
            };
            let step_vel =
                active.map_or_else(|| (f32::from(vel) / 127.0).clamp(0.01, 1.0), |s| s.velocity);
            let step_dur = active.map_or_else(
                || ((dur / step_beats) as f32).clamp(0.125, 32.0),
                |s| s.duration_steps,
            );
            let mut step_prob = active.map_or(1.0, |s| s.probability);
            let mut note_tokens: alloc::vec::Vec<String> = match active {
                Some(tonalang::lens::PianoRollStep {
                    chord_symbol: Some(sym),
                    ..
                }) => alloc::vec![sym.clone()],
                Some(s) if !s.pitches.is_empty() => {
                    s.pitches.iter().map(|p| p.note_name.clone()).collect()
                }
                _ => alloc::vec![seed_note],
            };
            let norm_kind = expression_kind.trim().to_ascii_lowercase();
            if matches!(norm_kind.as_str(), "ratchet" | "subdivision") {
                let edit = tonalang::lens::piano_roll::set_step_melodic_ratchet(
                    &state.code_text,
                    seq_idx,
                    step_idx,
                    Some(pitch),
                    (value.round() as u8).clamp(1, 8),
                )
                .map_err(|err| Reject::new(422, err))?;
                crate::intents::validate_ui_intent_candidate_source_against(
                    &prev_code,
                    &edit.new_source,
                )?;
                state.code_text = edit.new_source;
            } else if matches!(norm_kind.as_str(), "nudge" | "micro_timing") {
                let edit = tonalang::lens::piano_roll::set_step_micro_timing_nudge(
                    &state.code_text,
                    seq_idx,
                    step_idx,
                    Some(pitch),
                    value.clamp(-0.45, 0.45),
                )
                .map_err(|err| Reject::new(422, err))?;
                crate::intents::validate_ui_intent_candidate_source_against(
                    &prev_code,
                    &edit.new_source,
                )?;
                state.code_text = edit.new_source;
            } else {
                let lock_opt = format_note_expression_lock(&expression_kind, value, &mut step_prob);
                if let (Some(lock_str), Some(first_tok)) = (lock_opt, note_tokens.first_mut()) {
                    *first_tok = format!("{first_tok}({lock_str})");
                }
                match tonalang::lens::update_piano_roll_step(
                    &state.code_text,
                    seq_idx,
                    step_idx,
                    note_tokens.clone(),
                    step_vel,
                    step_dur,
                    step_prob,
                ) {
                    Ok(edit) => {
                        crate::intents::validate_ui_intent_candidate_source_against(
                            &prev_code,
                            &edit.new_source,
                        )?;
                        state.code_text = edit.new_source;
                    }
                    Err(update_err) => {
                        sync_note_step_in_code(state, track_id, step_idx, note_tokens, vel, dur)
                            .map_err(|err| {
                                Reject::new(err.code, format!("{update_err}; {}", err.reason))
                            })?;
                    }
                }
            }
        }
    }
    Ok(commit_pattern_delta(
        state,
        format!("Set expression '{expression_kind}' to {value} on note {note_id}"),
    ))
}

pub(super) fn quantize_notes(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    note_ids: &[NoteId],
    grid: Beat,
) -> Result<StateDelta, Reject> {
    if grid.0 <= 0.0 {
        return Err(Reject::bad_request(
            "Quantize grid must be greater than zero",
        ));
    }
    let clip = find_clip_mut(state, track_id, clip_id)?;
    let mut quantized = 0;
    #[cfg(feature = "tonalang")]
    let mut quantized_steps = alloc::vec::Vec::new();
    for note in &mut clip.notes {
        if note_ids.contains(&note.id) {
            #[cfg(feature = "tonalang")]
            let old_step = (note.start.0 * 4.0).round().max(0.0) as usize;
            let ratio = note.start.0 / grid.0;
            let rounded = if ratio >= 0.0 {
                (ratio + 0.5) as i64 as f64
            } else {
                (ratio - 0.5) as i64 as f64
            };
            note.start = Beat((rounded * grid.0).max(0.0));
            #[cfg(feature = "tonalang")]
            quantized_steps.push((
                old_step,
                (note.start.0 * 4.0).round().max(0.0) as usize,
                note.start.0,
                note.pitch,
                note.velocity,
                note.duration.0,
            ));
            quantized += 1;
        }
    }
    if quantized == 0 {
        return Err(Reject::not_found("No matching notes found to quantize"));
    }
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        let before = state.code_text.clone();
        for (old_step, new_step, quantized_start, pitch, vel, dur) in quantized_steps {
            if old_step != new_step {
                sync_note_step_in_code(
                    state,
                    track_id,
                    old_step,
                    alloc::vec::Vec::new(),
                    100,
                    0.25,
                )?;
            }
            let note_name = tonalang::theory::midi_to_note_name(f64::from(pitch));
            sync_note_step_in_code(
                state,
                track_id,
                new_step,
                alloc::vec![note_name.clone()],
                vel,
                dur,
            )?;
            if state.code_text == before {
                let nudge_beats = quantized_start - (new_step as f64 * 0.25);
                sync_note_step_in_code(
                    state,
                    track_id,
                    new_step,
                    alloc::vec![format!("{note_name}(nudge: {nudge_beats:.2})")],
                    vel,
                    dur,
                )?;
            }
        }
    }
    Ok(commit_pattern_delta(
        state,
        format!("Quantized {quantized} notes to grid {grid}"),
    ))
}

#[cfg(all(test, feature = "tonalang"))]
mod tests {
    use tona_studio_protocol::intent::StudioIntent;

    use super::*;
    use crate::intents::reduce_intent;

    fn apply_ok(state: &mut StudioState, intent: StudioIntent) {
        if let Err(err) = reduce_intent(state, intent) {
            panic!("unexpected intent reject: {err}");
        }
    }

    #[test]
    fn set_note_expression_preserves_vel_and_locks_scales_cutoff_hz_and_emits_bend() {
        let mut state = StudioState::default();
        let src = "bpm: 128\nlead = PolySynth(cutoff: 1.2khz)\n#loop 1bars {\n  lead [C4@0.92(res: 0.65) _ _ _]\n}\nsong {\n  #loop\n}\n";
        apply_ok(
            &mut state,
            StudioIntent::EditCodeText {
                new_text: src.into(),
            },
        );
        let tid = state
            .tracks
            .iter()
            .find(|t| t.name == "lead")
            .map_or(TrackId(1), |t| t.id);
        apply_ok(
            &mut state,
            StudioIntent::SetNoteExpression {
                track_id: tid,
                clip_id: ClipId(1),
                note_id: NoteId(1),
                expression_kind: "cutoff".into(),
                value: 0.5,
            },
        );
        assert!(
            state.code_text.contains("@0.92"),
            "must preserve @0.92: {}",
            state.code_text
        );
        assert!(
            state.code_text.contains("res: 0.65"),
            "must preserve res lock: {}",
            state.code_text
        );
        assert!(
            state.code_text.contains("cutoff: 632hz"),
            "must scale 0..1 cutoff to perceptual Hz: {}",
            state.code_text
        );
        apply_ok(
            &mut state,
            StudioIntent::SetNoteExpression {
                track_id: tid,
                clip_id: ClipId(1),
                note_id: NoteId(1),
                expression_kind: "mpe_pitch".into(),
                value: 0.75,
            },
        );
        assert!(
            state.code_text.contains("bend: 6.0"),
            "must emit canonical bend: {}",
            state.code_text
        );
        assert!(
            !state.code_text.contains("mpe_pitch"),
            "must not emit mpe_pitch: {}",
            state.code_text
        );
    }

    #[test]
    fn set_note_expression_targets_exact_step_across_rests() {
        let mut state = StudioState::default();
        let src = "bpm: 128\nlead = PolySynth(cutoff: 1.2khz)\n#loop 1bar {\n  lead [C4 _ _ Eb4]\n}\nsong {\n  #loop\n}\n";
        apply_ok(
            &mut state,
            StudioIntent::EditCodeText {
                new_text: src.into(),
            },
        );
        let tid = state
            .tracks
            .iter()
            .find(|t| t.name == "lead")
            .map_or(TrackId(1), |t| t.id);
        let eb4_note_id = state
            .find_track(tid)
            .and_then(|t| t.clips.first())
            .and_then(|c| c.notes.iter().find(|n| n.pitch == 63))
            .map(|n| n.id)
            .expect("Eb4 note must exist in clip");
        apply_ok(
            &mut state,
            StudioIntent::SetNoteExpression {
                track_id: tid,
                clip_id: ClipId(1),
                note_id: eb4_note_id,
                expression_kind: "cutoff".into(),
                value: 0.5,
            },
        );
        assert!(
            state.code_text.contains("Eb4(cutoff: 632hz)"),
            "rest-safe expression must lock Eb4 at step 3, got:\n{}",
            state.code_text
        );
        assert!(
            !state.code_text.contains("C4(cutoff:"),
            "must not touch C4 at step 0:\n{}",
            state.code_text
        );
    }

    #[test]
    fn polyphonic_intents_preserve_independent_durations_velocities_ratchets_and_nudge() {
        let mut state = StudioState::default();
        let src = "bpm: 120\nlead = PolySynth(cutoff: 1.2khz)\n#loop 2bars {\n    lead [C4:4@0.9 _ _ _  _ _ _ _]\n}\nsong {\n    #loop\n}\n";
        apply_ok(
            &mut state,
            StudioIntent::EditCodeText {
                new_text: src.into(),
            },
        );
        let tid = state
            .tracks
            .iter()
            .find(|t| t.name == "lead")
            .map_or(TrackId(1), |t| t.id);

        // Add overlapping sibling E4 on beat 0 with independent duration (0.5 beats = 2 steps) & velocity
        apply_ok(
            &mut state,
            StudioIntent::AddNote {
                track_id: tid,
                clip_id: ClipId(1),
                note_id: Some(NoteId(99)),
                pitch: 64, // E4
                start: Beat(0.0),
                duration: Beat(0.5),
                velocity: 66,
            },
        );
        assert!(
            state.code_text.contains("C4:4@0.9"),
            "sibling C4 duration/velocity must not be clobbered:\n{}",
            state.code_text
        );
        assert!(
            state.code_text.contains("E4:2@0.52"),
            "added E4 must keep its independent duration/velocity:\n{}",
            state.code_text
        );

        // Resize ONLY E4 by +0.25 beats (to 3 steps) -> C4 MUST remain :4@0.9!
        apply_ok(
            &mut state,
            StudioIntent::ResizeNotes {
                track_id: tid,
                clip_id: ClipId(1),
                note_ids: alloc::vec![NoteId(99)],
                delta_duration: Beat(0.25),
            },
        );
        assert!(
            state.code_text.contains("C4:4@0.9") && state.code_text.contains("E4:3@0.52"),
            "resize must isolate E4 without clobbering C4:\n{}",
            state.code_text
        );

        // Apply melodic ratchet *3 and off-grid micro-timing nudge on E4
        apply_ok(
            &mut state,
            StudioIntent::SetNoteExpression {
                track_id: tid,
                clip_id: ClipId(1),
                note_id: NoteId(99),
                expression_kind: "nudge".into(),
                value: 0.035,
            },
        );
        apply_ok(
            &mut state,
            StudioIntent::SetNoteExpression {
                track_id: tid,
                clip_id: ClipId(1),
                note_id: NoteId(99),
                expression_kind: "ratchet".into(),
                value: 3.0,
            },
        );
        assert!(
            state.code_text.contains("nudge: 0.035") && state.code_text.contains("*3"),
            "must emit canonical nudge and *3 ratchet on E4:\n{}",
            state.code_text
        );
        assert!(
            state.code_text.contains("C4:4@0.9"),
            "C4 must still be intact after E4 nudge + ratchet:\n{}",
            state.code_text
        );
    }
}
