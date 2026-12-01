mod note_expression;

use alloc::{format, string::String};

use tona_studio_protocol::{
    ids::{Beat, ClipId, NoteId, TrackId},
    intent::StudioIntent,
};

#[cfg(feature = "tonalang")]
use self::note_expression::sync_clip_step_from_notes;
use self::note_expression::{quantize_notes, set_note_expression, set_note_velocity};
use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::{DrumPatternState, DrumStepState, EuclidConfig, NoteState, StudioState, TrackState},
};

/// Handles pattern, drum step, Euclidean rhythm, and MIDI note intents.
///
/// # Errors
/// Returns [`Reject`] if clip, track, or note is not found or parameter values are out of bounds.
pub fn handle_patterns_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::ToggleDrumStep {
            track_id,
            pattern_index,
            voice,
            step,
        } => toggle_drum_step(state, track_id, pattern_index, voice, step),
        StudioIntent::SetDrumStepVelocity {
            track_id,
            pattern_index,
            voice,
            step,
            velocity,
        } => set_drum_step_velocity(state, track_id, pattern_index, voice, step, velocity),
        StudioIntent::SetDrumEuclid {
            track_id,
            pattern_index,
            voice,
            hits,
            steps,
            rotation,
        } => set_drum_euclid(state, track_id, pattern_index, voice, hits, steps, rotation),
        StudioIntent::AddNote {
            track_id,
            clip_id,
            note_id,
            pitch,
            start,
            duration,
            velocity,
        } => add_note(
            state,
            track_id,
            clip_id,
            NoteSpec {
                note_id,
                pitch,
                start,
                duration,
                velocity,
            },
        ),
        StudioIntent::MoveNotes {
            track_id,
            clip_id,
            note_ids,
            delta_pitch,
            delta_start,
        } => move_notes(
            state,
            track_id,
            clip_id,
            &note_ids,
            delta_pitch,
            delta_start,
        ),
        StudioIntent::ResizeNotes {
            track_id,
            clip_id,
            note_ids,
            delta_duration,
        } => resize_notes(state, track_id, clip_id, &note_ids, delta_duration),
        StudioIntent::DeleteNotes {
            track_id,
            clip_id,
            note_ids,
        } => delete_notes(state, track_id, clip_id, &note_ids),
        StudioIntent::SetNoteVelocity {
            track_id,
            clip_id,
            note_ids,
            velocity,
        } => set_note_velocity(state, track_id, clip_id, &note_ids, velocity),
        StudioIntent::SetNoteExpression {
            track_id,
            clip_id,
            note_id,
            expression_kind,
            value,
        } => set_note_expression(state, track_id, clip_id, note_id, expression_kind, value),
        StudioIntent::QuantizeNotes {
            track_id,
            clip_id,
            note_ids,
            grid,
        } => quantize_notes(state, track_id, clip_id, &note_ids, grid),
        _ => Err(Reject::bad_request("Unsupported patterns intent")),
    }
}

fn get_or_insert_drum_pattern(
    track: &mut TrackState,
    pattern_index: u32,
) -> Result<&mut DrumPatternState, Reject> {
    if !track
        .drum_patterns
        .iter()
        .any(|p| p.pattern_index == pattern_index)
    {
        track
            .drum_patterns
            .push(DrumPatternState::new(pattern_index));
    }
    track
        .drum_patterns
        .iter_mut()
        .find(|p| p.pattern_index == pattern_index)
        .ok_or_else(|| Reject::bad_request("Failed to find or create drum pattern"))
}

#[cfg(feature = "tonalang")]
const fn drum_voice_aliases(voice: u8) -> &'static [&'static str] {
    match voice {
        0 => &["kick", "bd"],
        1 => &["snare", "sd"],
        2 => &["hat", "hats", "hh", "hihat", "hat_c", "ch"],
        3 => &["clap", "cp"],
        4 => &["hat_o", "oh", "open_hat"],
        5 => &["tom", "tom_1", "tom1"],
        6 => &["perc", "conga", "bongo"],
        7 => &["rim", "cowbell", "cb", "ride"],
        _ => &[],
    }
}

#[cfg(feature = "tonalang")]
fn insert_pattern_line_in_code(code_text: &mut String, stmt_line: &str) {
    let lens = tonalang::lens::extract_document_lens(code_text);
    if let Some(first_sec) = lens.sections.first()
        && first_sec.statement_span.end_byte <= code_text.len()
        && first_sec.statement_span.start_byte < first_sec.statement_span.end_byte
    {
        let sec_slice =
            &code_text[first_sec.statement_span.start_byte..first_sec.statement_span.end_byte];
        if let Some(rel_rbrace) = sec_slice.rfind('}') {
            let abs_rbrace = first_sec.statement_span.start_byte + rel_rbrace;
            let prefix_needs_nl = abs_rbrace > 0 && code_text.as_bytes()[abs_rbrace - 1] != b'\n';
            let insertion = if prefix_needs_nl {
                format!("\n    {stmt_line}\n")
            } else {
                format!("    {stmt_line}\n")
            };
            code_text.insert_str(abs_rbrace, &insertion);
            return;
        }
    }

    let mut lines: alloc::vec::Vec<String> = code_text.lines().map(String::from).collect();
    let insert_idx = lines
        .iter()
        .position(|l| {
            let t = l.trim();
            t.starts_with("mix ")
                || t.starts_with("mix{")
                || t.starts_with("song ")
                || t.starts_with("song{")
                || t.starts_with("live ")
                || t.starts_with("live{")
        })
        .unwrap_or(lines.len());
    lines.insert(insert_idx, String::from(stmt_line));
    let mut joined = lines.join("\n");
    joined.push('\n');
    *code_text = joined;
}

#[cfg(feature = "tonalang")]
fn resolve_drum_pattern_index_in_code(
    code_text: &str,
    track_name: &str,
    voice: u8,
    pattern_index: u32,
) -> Option<usize> {
    let lens = tonalang::lens::extract_document_lens(code_text);
    if lens.drum_patterns.is_empty() {
        return None;
    }
    let slug = crate::intents::mixer::sanitize_script_identifier(track_name);
    let idx = pattern_index as usize;

    let track_matches: alloc::vec::Vec<&tonalang::lens::DrumPatternLens> = lens
        .drum_patterns
        .iter()
        .filter(|p| {
            p.instrument_id.eq_ignore_ascii_case(track_name)
                || p.instrument_id.eq_ignore_ascii_case(&slug)
        })
        .collect();
    if !track_matches.is_empty() {
        if let Some(matched) = track_matches.get(idx) {
            return Some(matched.pattern_index);
        }
        if let Some(global) = lens.drum_patterns.get(idx)
            && (global.instrument_id.eq_ignore_ascii_case(track_name)
                || global.instrument_id.eq_ignore_ascii_case(&slug))
        {
            return Some(global.pattern_index);
        }
        return None;
    }

    let aliases = drum_voice_aliases(voice);
    if !aliases.is_empty() {
        let voice_matches: alloc::vec::Vec<&tonalang::lens::DrumPatternLens> = lens
            .drum_patterns
            .iter()
            .filter(|p| {
                aliases
                    .iter()
                    .any(|a| p.instrument_id.eq_ignore_ascii_case(a))
            })
            .collect();
        if !voice_matches.is_empty() {
            if let Some(matched) = voice_matches.get(idx) {
                return Some(matched.pattern_index);
            }
            if let Some(global) = lens.drum_patterns.get(idx)
                && aliases
                    .iter()
                    .any(|a| global.instrument_id.eq_ignore_ascii_case(a))
            {
                return Some(global.pattern_index);
            }
            return None;
        }
    }

    if lens.drum_patterns.len() == 1 && idx == 0 {
        let only = &lens.drum_patterns[0];
        if track_name.eq_ignore_ascii_case("master")
            || only.instrument_id.eq_ignore_ascii_case(track_name)
            || only.instrument_id.eq_ignore_ascii_case(&slug)
        {
            return Some(0);
        }
    }
    None
}

#[cfg(feature = "tonalang")]
fn ensure_drum_pattern_index_in_code(
    state: &mut StudioState,
    track_name: &str,
    voice: u8,
    pattern_index: u32,
) -> Option<usize> {
    if state.code_text.is_empty() {
        return None;
    }
    if let Some(found) =
        resolve_drum_pattern_index_in_code(&state.code_text, track_name, voice, pattern_index)
    {
        return Some(found);
    }
    if !crate::intents::mixer::has_parseable_script(&state.code_text) {
        return None;
    }
    let slug = crate::intents::mixer::sanitize_script_identifier(track_name);
    let lens = tonalang::lens::extract_document_lens(&state.code_text);
    let ident = lens
        .instruments
        .iter()
        .find(|i| {
            i.instrument_id.eq_ignore_ascii_case(track_name)
                || i.instrument_id.eq_ignore_ascii_case(&slug)
        })
        .map(|i| i.instrument_id.clone())?;
    insert_pattern_line_in_code(
        &mut state.code_text,
        &format!("{ident} [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]"),
    );
    resolve_drum_pattern_index_in_code(&state.code_text, &ident, voice, 0)
}

#[cfg(feature = "tonalang")]
fn seed_drum_pattern_steps_from_code_if_empty(
    code_text: &str,
    doc_pat_idx: Option<usize>,
    voice: u8,
    pattern: &mut DrumPatternState,
) {
    if !pattern.steps.is_empty() {
        return;
    }
    let Some(idx) = doc_pat_idx else {
        return;
    };
    let lens = tonalang::lens::extract_document_lens(code_text);
    let Some(dp) = lens.drum_patterns.get(idx) else {
        return;
    };
    for cell in &dp.cells {
        let active = cell.state != tonalang::lens::DrumStepState::Off;
        let vel = if active {
            (cell.velocity * 127.0).round().clamp(1.0, 127.0) as u8
        } else {
            0
        };
        pattern.steps.insert(
            (voice, cell.step_index as u16),
            DrumStepState {
                active,
                velocity: vel,
            },
        );
    }
}

fn toggle_drum_step(
    state: &mut StudioState,
    track_id: TrackId,
    pattern_index: u32,
    voice: u8,
    step: u16,
) -> Result<StateDelta, Reject> {
    #[cfg(feature = "tonalang")]
    let track_name = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .name
        .clone();
    #[cfg(feature = "tonalang")]
    let doc_pat_idx = ensure_drum_pattern_index_in_code(state, &track_name, voice, pattern_index);
    #[cfg(feature = "tonalang")]
    let code_snapshot = state.code_text.clone();

    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    let pattern = get_or_insert_drum_pattern(track, pattern_index)?;
    #[cfg(feature = "tonalang")]
    seed_drum_pattern_steps_from_code_if_empty(&code_snapshot, doc_pat_idx, voice, pattern);

    let step_state = pattern
        .steps
        .entry((voice, step))
        .and_modify(|s| {
            s.active = !s.active;
            if s.active && s.velocity == 0 {
                s.velocity = 100;
            }
        })
        .or_insert(DrumStepState {
            active: true,
            velocity: 100,
        });
    let is_active = step_state.active;
    #[cfg(feature = "tonalang")]
    if let Some(resolved_pat_idx) = doc_pat_idx {
        let mut working_src = state.code_text.clone();
        let doc_lens = tonalang::lens::extract_document_lens(&working_src);
        if doc_lens
            .drum_patterns
            .get(resolved_pat_idx)
            .is_some_and(|dp| dp.euclidean_steps.is_some())
        {
            let expanded = tonalang::lens::drums::convert_drum_euclidean_to_steps(
                &working_src,
                resolved_pat_idx,
            )
            .map_err(|err| Reject::new(422, err))?;
            working_src = expanded.new_source;
        }
        let edit = tonalang::lens::set_drum_step_cell(
            &working_src,
            resolved_pat_idx,
            step as usize,
            if is_active {
                tonalang::lens::DrumStepState::Hit
            } else {
                tonalang::lens::DrumStepState::Off
            },
            if is_active { 0.8 } else { 0.0 },
        )
        .map_err(Reject::bad_request)?;
        crate::intents::validate_ui_intent_candidate_source_against(
            &code_snapshot,
            &edit.new_source,
        )?;
        state.code_text = edit.new_source;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Toggled drum step voice {voice} step {step} to {is_active}"),
        DomainKind::Patterns,
    ))
}

fn set_drum_step_velocity(
    state: &mut StudioState,
    track_id: TrackId,
    pattern_index: u32,
    voice: u8,
    step: u16,
    velocity: u8,
) -> Result<StateDelta, Reject> {
    #[cfg(feature = "tonalang")]
    let track_name = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .name
        .clone();
    #[cfg(feature = "tonalang")]
    let code_snapshot = state.code_text.clone();
    #[cfg(feature = "tonalang")]
    let doc_pat_idx = ensure_drum_pattern_index_in_code(state, &track_name, voice, pattern_index);

    let clamped_vel = velocity.clamp(1, 127);
    #[cfg(feature = "tonalang")]
    if let Some(resolved_pat_idx) = doc_pat_idx {
        let mut working_src = state.code_text.clone();
        let doc_lens = tonalang::lens::extract_document_lens(&working_src);
        if doc_lens
            .drum_patterns
            .get(resolved_pat_idx)
            .is_some_and(|dp| dp.euclidean_steps.is_some())
        {
            let expanded = tonalang::lens::drums::convert_drum_euclidean_to_steps(
                &working_src,
                resolved_pat_idx,
            )
            .map_err(|err| Reject::new(422, err))?;
            working_src = expanded.new_source;
        }
        let edit = tonalang::lens::set_drum_step_cell(
            &working_src,
            resolved_pat_idx,
            step as usize,
            tonalang::lens::DrumStepState::Hit,
            f32::from(clamped_vel) / 127.0,
        )
        .map_err(Reject::bad_request)?;
        crate::intents::validate_ui_intent_candidate_source_against(
            &code_snapshot,
            &edit.new_source,
        )?;
        state.code_text = edit.new_source;
    }

    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    let pattern = get_or_insert_drum_pattern(track, pattern_index)?;
    #[cfg(feature = "tonalang")]
    seed_drum_pattern_steps_from_code_if_empty(&code_snapshot, doc_pat_idx, voice, pattern);

    pattern
        .steps
        .entry((voice, step))
        .and_modify(|s| {
            s.velocity = clamped_vel;
            s.active = true;
        })
        .or_insert(DrumStepState {
            active: true,
            velocity: clamped_vel,
        });
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set drum step voice {voice} step {step} velocity to {clamped_vel}"),
        DomainKind::Patterns,
    ))
}

fn set_drum_euclid(
    state: &mut StudioState,
    track_id: TrackId,
    pattern_index: u32,
    voice: u8,
    hits: u16,
    steps: u16,
    rotation: u16,
) -> Result<StateDelta, Reject> {
    if steps == 0 {
        return Err(Reject::bad_request("Euclidean rhythm requires steps > 0"));
    }
    #[cfg(feature = "tonalang")]
    let track_name = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .name
        .clone();
    #[cfg(feature = "tonalang")]
    let prev_code = state.code_text.clone();
    #[cfg(feature = "tonalang")]
    let doc_pat_idx = ensure_drum_pattern_index_in_code(state, &track_name, voice, pattern_index);
    #[cfg(feature = "tonalang")]
    if let Some(resolved_pat_idx) = doc_pat_idx {
        let edit = tonalang::lens::drums::set_drum_euclidean_with_rotation(
            &state.code_text,
            resolved_pat_idx,
            hits as usize,
            steps as usize,
            rotation as usize,
        )
        .map_err(Reject::bad_request)?;
        crate::intents::validate_ui_intent_candidate_source_against(&prev_code, &edit.new_source)?;
        state.code_text = edit.new_source;
    }

    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    let pattern = get_or_insert_drum_pattern(track, pattern_index)?;

    let mut rhythm = alloc::vec![false; steps as usize];
    if hits > 0 {
        let clamped_hits = hits.min(steps);
        let mut bucket: u32 = 0;
        for slot in &mut rhythm {
            bucket += clamped_hits as u32;
            if bucket >= steps as u32 {
                bucket -= steps as u32;
                *slot = true;
            }
        }
    }

    pattern.steps.retain(|&(v, _), _| v != voice);
    for (i, &active) in rhythm.iter().enumerate() {
        let step_idx = (i as u16 + rotation) % steps;
        pattern.steps.insert(
            (voice, step_idx),
            DrumStepState {
                active,
                velocity: if active { 100 } else { 0 },
            },
        );
    }
    pattern.euclid_configs.insert(
        voice,
        EuclidConfig {
            hits,
            steps,
            rotation,
        },
    );
    Ok(commit_pattern_delta(
        state,
        format!("Applied Euclidean rhythm ({hits}/{steps}, rot {rotation}) to voice {voice}"),
    ))
}

pub(super) fn commit_pattern_delta(state: &mut StudioState, summary: String) -> StateDelta {
    let op_id = state.next_op_id();
    state.bump_revision();
    StateDelta::new(op_id, summary, DomainKind::Patterns)
}

#[cfg(feature = "tonalang")]
fn seed_clip_notes_from_code(state: &StudioState, track_name: &str) -> alloc::vec::Vec<NoteState> {
    if state.code_text.is_empty() {
        return alloc::vec::Vec::new();
    }
    let slug = crate::intents::mixer::sanitize_script_identifier(track_name);
    let lens = tonalang::lens::extract_document_lens(&state.code_text);
    let seq = lens.melodic_sequences.iter().find(|s| {
        s.instrument_id.eq_ignore_ascii_case(track_name)
            || s.instrument_id.eq_ignore_ascii_case(&slug)
    });
    let Some(seq) = seq else {
        return alloc::vec::Vec::new();
    };
    let step_beats = if seq.step_duration_beats > 0.0 {
        seq.step_duration_beats
    } else {
        0.25
    };
    let mut seeded = alloc::vec::Vec::new();
    for (step_idx, step) in seq.steps.iter().enumerate() {
        if step.is_rest || step.is_tie || step.pitches.is_empty() {
            continue;
        }
        for pitch_info in &step.pitches {
            let pitch = pitch_info.midi;
            let eff_nudge = pitch_info.effective_nudge(step.nudge_beats);
            let start = Beat((step_idx as f64 * step_beats + f64::from(eff_nudge)).max(0.0));
            let eff_dur_steps = pitch_info.effective_duration(step.duration_steps);
            let dur = Beat((f64::from(eff_dur_steps) * step_beats).max(0.05));
            let eff_vel = pitch_info.effective_velocity(step.velocity);
            let vel = (eff_vel * 127.0).round().clamp(1.0, 127.0) as u8;
            let nid = NoteId((seeded.len() as u32) + 1);
            let mut ns = NoteState::new(nid, pitch, start, dur, vel);
            let eff_rat = pitch_info.effective_ratchet(step.ratchet);
            if eff_rat > 1 {
                ns.expressions
                    .insert(String::from("ratchet"), f32::from(eff_rat));
            }
            if eff_nudge.abs() >= 0.001 {
                ns.expressions.insert(String::from("nudge"), eff_nudge);
            }
            seeded.push(ns);
        }
    }
    seeded
}

#[cfg(feature = "tonalang")]
fn format_seeded_melodic_bracket(
    total_steps: usize,
    seed_step_idx: usize,
    seed_note: &str,
) -> String {
    let mut joined = String::new();
    for i in 0..total_steps {
        if i > 0 {
            joined.push_str(if i % 4 == 0 { "  " } else { " " });
        }
        if i == seed_step_idx {
            joined.push_str(seed_note);
        } else {
            joined.push('_');
        }
    }
    format!("[{joined}]")
}

#[cfg(feature = "tonalang")]
pub(super) fn ensure_melodic_sequence_in_code(
    state: &mut StudioState,
    track_id: TrackId,
    seed_step_note: Option<(usize, &str)>,
) -> Option<usize> {
    if !crate::intents::mixer::has_parseable_script(&state.code_text) {
        return None;
    }
    let track_name = state.find_track(track_id)?.name.clone();
    let slug = crate::intents::mixer::sanitize_script_identifier(&track_name);
    let lens = tonalang::lens::extract_document_lens(&state.code_text);
    if let Some(pos) = lens.melodic_sequences.iter().position(|s| {
        s.instrument_id.eq_ignore_ascii_case(&track_name)
            || s.instrument_id.eq_ignore_ascii_case(&slug)
    }) {
        return Some(pos);
    }
    let (seed_step_idx, raw_seed) = seed_step_note?;
    let clean_seed = raw_seed
        .split(['(', '@', ':', '?'])
        .next()
        .map_or("", str::trim);
    if clean_seed.is_empty() || matches!(clean_seed, "_" | "." | "~" | "-") {
        return None;
    }
    let ident = lens
        .instruments
        .iter()
        .find(|i| {
            i.instrument_id.eq_ignore_ascii_case(&track_name)
                || i.instrument_id.eq_ignore_ascii_case(&slug)
        })
        .map(|i| i.instrument_id.clone())?;
    if let Some(empty_dp) = lens.drum_patterns.iter().find(|dp| {
        dp.instrument_id.eq_ignore_ascii_case(&ident)
            && dp.method_name == "bare"
            && dp
                .cells
                .iter()
                .all(|c| c.state == tonalang::lens::DrumStepState::Off)
    }) {
        let total = empty_dp.cells.len().max(seed_step_idx + 1).max(4);
        let bracket = format_seeded_melodic_bracket(total, seed_step_idx, clean_seed);
        let start = empty_dp.call_span.start_byte;
        let end = empty_dp.call_span.end_byte;
        if start <= end
            && end <= state.code_text.len()
            && state.code_text.is_char_boundary(start)
            && state.code_text.is_char_boundary(end)
        {
            state.code_text.replace_range(start..end, &bracket);
        }
    } else {
        let total = (seed_step_idx + 1).max(4);
        let bracket = format_seeded_melodic_bracket(total, seed_step_idx, clean_seed);
        insert_pattern_line_in_code(&mut state.code_text, &format!("{ident} {bracket}"));
    }
    let lens2 = tonalang::lens::extract_document_lens(&state.code_text);
    lens2
        .melodic_sequences
        .iter()
        .position(|s| s.instrument_id.eq_ignore_ascii_case(&ident))
}

#[cfg(feature = "tonalang")]
pub(super) fn sync_note_step_in_code(
    state: &mut StudioState,
    track_id: TrackId,
    step_idx: usize,
    note_tokens: alloc::vec::Vec<String>,
    velocity_u8: u8,
    duration_beats: f64,
) -> Result<(), Reject> {
    let prev_code = state.code_text.clone();
    let seed_pair = note_tokens.first().map(|tok| (step_idx, tok.as_str()));
    let Some(seq_idx) = ensure_melodic_sequence_in_code(state, track_id, seed_pair) else {
        return Ok(());
    };
    let vel_norm = (f32::from(velocity_u8) / 127.0).clamp(0.01, 1.0);
    let dur_steps = ((duration_beats * 4.0) as f32).clamp(0.125, 32.0);
    match tonalang::lens::update_piano_roll_step(
        &state.code_text,
        seq_idx,
        step_idx,
        note_tokens.clone(),
        vel_norm,
        dur_steps,
        1.0,
    ) {
        Ok(edit) => {
            crate::intents::validate_ui_intent_candidate_source_against(
                &prev_code,
                &edit.new_source,
            )?;
            state.code_text = edit.new_source;
        }
        Err(update_err) => {
            if let Some(first_tok) = note_tokens.first() {
                let edit = tonalang::lens::append_piano_roll_step(
                    &state.code_text,
                    seq_idx,
                    first_tok,
                    vel_norm,
                )
                .map_err(|append_err| {
                    Reject::new(
                        422,
                        format!(
                            "Failed to update or append piano roll step {step_idx}: {update_err}; {append_err}"
                        ),
                    )
                })?;
                crate::intents::validate_ui_intent_candidate_source_against(
                    &prev_code,
                    &edit.new_source,
                )?;
                state.code_text = edit.new_source;
            }
        }
    }
    Ok(())
}

pub(super) fn find_clip_mut(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
) -> Result<&mut crate::state::ClipState, Reject> {
    let track_info = state
        .find_track(track_id)
        .map(|t| {
            (
                t.name.clone(),
                t.clips.is_empty(),
                t.clips.iter().any(|c| c.id == clip_id),
            )
        })
        .ok_or_else(|| {
            Reject::not_found(format!("Clip {clip_id} not found on track {track_id}"))
        })?;
    let (track_name, clips_empty, has_clip) = track_info;
    if !has_clip && (clips_empty || (!state.code_text.is_empty() && clip_id.0 <= 16)) {
        #[cfg(feature = "tonalang")]
        let seeded = seed_clip_notes_from_code(state, &track_name);
        #[cfg(not(feature = "tonalang"))]
        let seeded = alloc::vec::Vec::new();
        if let Some(track) = state.find_track_mut(track_id) {
            let mut new_clip = crate::state::ClipState::new(
                clip_id,
                track_id,
                format!("{track_name}_clip"),
                Beat(0.0),
                Beat(16.0),
            );
            new_clip.notes = seeded;
            track.clips.push(new_clip);
        }
    } else if has_clip {
        #[cfg(feature = "tonalang")]
        if !state.code_text.is_empty()
            && state
                .find_clip(track_id, clip_id)
                .is_some_and(|c| c.notes.is_empty())
        {
            let seeded = seed_clip_notes_from_code(state, &track_name);
            if !seeded.is_empty()
                && let Some(c) = state.find_clip_mut(track_id, clip_id)
            {
                c.notes = seeded;
            }
        }
    }
    state
        .find_clip_mut(track_id, clip_id)
        .ok_or_else(|| Reject::not_found(format!("Clip {clip_id} not found on track {track_id}")))
}

struct NoteSpec {
    note_id: Option<NoteId>,
    pitch: u8,
    start: Beat,
    duration: Beat,
    velocity: u8,
}

fn add_note(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    spec: NoteSpec,
) -> Result<StateDelta, Reject> {
    if spec.duration.0 <= 0.0 || spec.start.0 < 0.0 {
        return Err(Reject::bad_request(
            "Note start and duration must be positive",
        ));
    }
    let id = spec.note_id.unwrap_or_else(|| state.next_note_id());
    let clip = find_clip_mut(state, track_id, clip_id)?;
    let clamped_pitch = spec.pitch.clamp(0, 127);
    let clamped_vel = spec.velocity.clamp(1, 127);
    let note = NoteState::new(id, clamped_pitch, spec.start, spec.duration, clamped_vel);
    clip.notes.push(note);
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        let step_idx = (spec.start.0 * 4.0).round().max(0.0) as usize;
        sync_clip_step_from_notes(state, track_id, clip_id, step_idx)?;
    }
    Ok(commit_pattern_delta(
        state,
        format!(
            "Added note {id} pitch {clamped_pitch} at {} duration {}",
            spec.start, spec.duration
        ),
    ))
}

fn move_notes(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    note_ids: &[NoteId],
    delta_pitch: i16,
    delta_start: Beat,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    let mut modified = 0;
    #[cfg(feature = "tonalang")]
    let mut affected_steps = alloc::vec::Vec::new();
    for note in &mut clip.notes {
        if note_ids.contains(&note.id) {
            #[cfg(feature = "tonalang")]
            let old_step = (note.start.0 * 4.0).round().max(0.0) as usize;
            let p = (i16::from(note.pitch) + delta_pitch).clamp(0, 127);
            note.pitch = p as u8;
            note.start = Beat((note.start.0 + delta_start.0).max(0.0));
            #[cfg(feature = "tonalang")]
            {
                let new_step = (note.start.0 * 4.0).round().max(0.0) as usize;
                if !affected_steps.contains(&old_step) {
                    affected_steps.push(old_step);
                }
                if !affected_steps.contains(&new_step) {
                    affected_steps.push(new_step);
                }
            }
            modified += 1;
        }
    }
    if modified == 0 {
        return Err(Reject::not_found("No matching notes found to move"));
    }
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        for step_idx in affected_steps {
            sync_clip_step_from_notes(state, track_id, clip_id, step_idx)?;
        }
    }
    Ok(commit_pattern_delta(
        state,
        format!("Moved {modified} notes by pitch {delta_pitch} start {delta_start}"),
    ))
}

fn resize_notes(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    note_ids: &[NoteId],
    delta_duration: Beat,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    let mut modified = 0;
    #[cfg(feature = "tonalang")]
    let mut affected_steps = alloc::vec::Vec::new();
    for note in &mut clip.notes {
        if note_ids.contains(&note.id) {
            note.duration = Beat((note.duration.0 + delta_duration.0).max(0.01));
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
        return Err(Reject::not_found("No matching notes found to resize"));
    }
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        for step_idx in affected_steps {
            sync_clip_step_from_notes(state, track_id, clip_id, step_idx)?;
        }
    }
    Ok(commit_pattern_delta(
        state,
        format!("Resized {modified} notes by duration {delta_duration}"),
    ))
}

fn delete_notes(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    note_ids: &[NoteId],
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    #[cfg(feature = "tonalang")]
    let mut deleted_steps = alloc::vec::Vec::new();
    #[cfg(feature = "tonalang")]
    for n in &clip.notes {
        if note_ids.contains(&n.id) {
            let step_idx = (n.start.0 * 4.0).round().max(0.0) as usize;
            if !deleted_steps.contains(&step_idx) {
                deleted_steps.push(step_idx);
            }
        }
    }
    let before_len = clip.notes.len();
    clip.notes.retain(|n| !note_ids.contains(&n.id));
    let deleted = before_len - clip.notes.len();
    if deleted == 0 {
        return Err(Reject::not_found("No matching notes found to delete"));
    }
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        for step_idx in deleted_steps {
            sync_clip_step_from_notes(state, track_id, clip_id, step_idx)?;
        }
    }
    Ok(commit_pattern_delta(
        state,
        format!("Deleted {deleted} notes from clip {clip_id}"),
    ))
}
