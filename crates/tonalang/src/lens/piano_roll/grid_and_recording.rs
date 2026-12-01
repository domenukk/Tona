//! Grid division rescaling, step parameter locks, micro-timing nudge, melodic ratchets, and
//! loop-safe polyphonic MIDI recording (`M39.8`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    Lexer, MelodicSequenceLens, PianoRollPitch, PianoRollStep, SequenceCallSite,
    SurgicalEditResult, apply_surgical_replacement, extract_melodic_sequences_with_sites,
    extract_script_root_and_scale, format_midi_for_key, merge_param_locks, midi_to_freq,
    mutations::{extract_post_span_default_vel, format_piano_roll_steps},
    polyphony::{
        MidiRecordMode, PolyphonicNoteFieldUpdate, RecordedMidiNote, ensure_step_capacity,
        format_sequence_with_suffix, parse_nudge_beats_from_locks, resolve_grid_division_spec,
        resolve_replacement_span, update_polyphonic_note_fields, upsert_nudge_lock,
    },
};

pub(super) fn apply_canonical_preserving_edit(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    replacement: String,
) -> Result<SurgicalEditResult, String> {
    let was_canonical = crate::formatter::format_script(source) == source;
    let edit = apply_surgical_replacement(source, start_byte, end_byte, replacement)?;
    if was_canonical {
        let formatted = crate::formatter::format_script(&edit.new_source);
        if formatted != edit.new_source {
            let compile_res = crate::lens::compile_cached(&formatted);
            return Ok(SurgicalEditResult {
                new_source: formatted,
                edit_start_byte: edit.edit_start_byte,
                edit_end_byte: edit.edit_end_byte,
                replacement_text: edit.replacement_text,
                diagnostics: compile_res.diagnostics,
            });
        }
    }
    Ok(edit)
}

pub(super) fn apply_sequence_note_edit(
    source: &str,
    seq: &MelodicSequenceLens,
    site: SequenceCallSite,
    baseline_vel: f32,
) -> Result<SurgicalEditResult, String> {
    if site.is_var_backed {
        let replacement = format_piano_roll_steps(&seq.steps, baseline_vel);
        apply_canonical_preserving_edit(
            source,
            seq.array_span.start_byte,
            seq.array_span.end_byte,
            replacement,
        )
    } else {
        let (start_byte, end_byte) = resolve_replacement_span(seq);
        let replacement = format_sequence_with_suffix(seq, baseline_vel);
        apply_canonical_preserving_edit(source, start_byte, end_byte, replacement)
    }
}

fn apply_disjoint_byte_edits(
    source: &str,
    mut edits: Vec<(usize, usize, String)>,
) -> Result<SurgicalEditResult, String> {
    edits.sort_by_key(|e| core::cmp::Reverse(e.0));
    let was_canonical = crate::formatter::format_script(source) == source;
    let mut working = source.to_string();
    let first_start = edits.last().map_or(0, |e| e.0);
    let last_end = edits.first().map_or(0, |e| e.1);
    for (start_byte, end_byte, replacement) in edits {
        if start_byte > end_byte || end_byte > working.len() {
            return Err(format!(
                "Invalid byte span [{start_byte}..{end_byte}] for source of length {}",
                working.len()
            ));
        }
        if !working.is_char_boundary(start_byte) || !working.is_char_boundary(end_byte) {
            return Err(format!(
                "Byte span [{start_byte}..{end_byte}] does not align to UTF-8 boundaries"
            ));
        }
        working.replace_range(start_byte..end_byte, &replacement);
    }
    if was_canonical {
        working = crate::formatter::format_script(&working);
    }
    let compile_res = crate::lens::compile_cached(&working);
    Ok(SurgicalEditResult {
        new_source: working,
        edit_start_byte: first_start,
        edit_end_byte: last_end,
        replacement_text: String::new(),
        diagnostics: compile_res.diagnostics,
    })
}

fn align_steps_to_grid(
    old_steps: &[PianoRollStep],
    target_len: usize,
    baseline_vel: f32,
) -> Vec<PianoRollStep> {
    let mut aligned: Vec<PianoRollStep> = old_steps.iter().take(target_len).cloned().collect();
    for (idx, step) in aligned.iter_mut().enumerate() {
        step.step_index = idx;
        let max_rem = target_len.saturating_sub(idx).max(1) as f32;
        if step.duration_steps > max_rem {
            step.duration_steps = max_rem;
        }
        for p in &mut step.pitches {
            if let Some(ref mut pd) = p.duration_steps
                && *pd > max_rem
            {
                *pd = max_rem;
            }
        }
    }
    if aligned.len() == 1 && aligned[0].is_tie {
        aligned[0] = PianoRollStep::rest(0, baseline_vel);
    }
    while aligned.len() < target_len {
        let idx = aligned.len();
        aligned.push(PianoRollStep::rest(idx, baseline_vel));
    }
    aligned
}

/// Sets the canonical grid division suffix (`/4`, `/8`, `/16`, `/32`, `/8t`, `/16t`) on a melodic
/// sequence while preserving musical bar length and rescaling existing note positions and durations
/// by beat time.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds or `grid` is unrecognized.
pub fn set_melodic_grid_division(
    source: &str,
    seq_index: usize,
    grid: &str,
) -> Result<SurgicalEditResult, String> {
    let (suffix_opt, new_step_beats, fallback_bar_steps) = resolve_grid_division_spec(grid)
        .ok_or_else(|| format!("Unsupported melodic grid division '{grid}'"))?;
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let seq_len = sequences.len();
    let (seq, site) = sequences.get_mut(seq_index).ok_or_else(|| {
        format!("Melodic sequence index {seq_index} out of bounds (len {seq_len})")
    })?;
    let site_copy = *site;
    let baseline_vel = extract_post_span_default_vel(source, site_copy.post_call_byte);
    let beats_per_bar =
        crate::lens::workspace::song_mutations::extract_source_beats_per_bar(source)
            .clamp(0.5, 64.0);
    let old_step_beats = if seq.step_duration_beats > 0.0 && seq.step_duration_beats.is_finite() {
        seq.step_duration_beats
    } else {
        0.25
    };
    let current_bars = (((seq.steps.len() as f64) * old_step_beats / beats_per_bar) - 1e-9)
        .ceil()
        .max(1.0) as usize;
    let raw_bar_steps = beats_per_bar / new_step_beats;
    let bar_steps = if raw_bar_steps.is_finite() && raw_bar_steps >= 1.0 {
        raw_bar_steps.round() as usize
    } else {
        fallback_bar_steps
    };
    let target_len = (current_bars * bar_steps).max(bar_steps);

    seq.steps = align_steps_to_grid(&seq.steps, target_len, baseline_vel);
    seq.grid_suffix = suffix_opt.map(ToString::to_string);
    seq.step_duration_beats = new_step_beats;

    if site_copy.is_var_backed {
        let array_replacement = format_piano_roll_steps(&seq.steps, baseline_vel);
        let suffix_replacement = suffix_opt
            .filter(|s| !s.is_empty() && *s != "/16")
            .unwrap_or("")
            .to_string();
        let edits = alloc::vec![
            (
                seq.array_span.start_byte,
                seq.array_span.end_byte,
                array_replacement,
            ),
            (
                site_copy.call_suffix_start,
                site_copy.call_suffix_end,
                suffix_replacement,
            ),
        ];
        apply_disjoint_byte_edits(source, edits)
    } else {
        let (start_byte, end_byte) = resolve_replacement_span(seq);
        let replacement = format_sequence_with_suffix(seq, baseline_vel);
        apply_canonical_preserving_edit(source, start_byte, end_byte, replacement)
    }
}

/// Surgically merges a single parameter lock (`"cutoff: 1.2khz"`, `"pan: -0.30"`) onto `step_index`
/// without altering rests/ties or losing chord pitches, slides, ratchets, or sibling locks.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds. Returns the unchanged source when `step_index`
/// is out of bounds, a rest (`_`), a tie (`~`), or carries no active pitches.
pub fn set_step_param_lock(
    source: &str,
    seq_index: usize,
    step_index: usize,
    lock_entry: &str,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let seq_len = sequences.len();
    let (seq, site) = sequences.get_mut(seq_index).ok_or_else(|| {
        format!("Melodic sequence index {seq_index} out of bounds (len {seq_len})")
    })?;
    let site_copy = *site;
    let Some(step) = seq.steps.get_mut(step_index) else {
        return apply_surgical_replacement(source, 0, 0, String::new());
    };
    if step.is_rest || step.is_tie || step.pitches.is_empty() {
        return apply_surgical_replacement(source, 0, 0, String::new());
    }
    let baseline_vel = extract_post_span_default_vel(source, site_copy.post_call_byte);
    let wrapped = format!(
        "({})",
        lock_entry
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
    );
    let merged_step = merge_param_locks(step.param_locks.as_deref(), &wrapped);
    step.param_locks = (!merged_step.is_empty()).then_some(merged_step);
    step.nudge_beats = parse_nudge_beats_from_locks(step.param_locks.as_deref(), 120.0);

    let has_per_pitch_locks = step.pitches.len() == 1
        || step.pitches.iter().any(|p| p.param_locks.is_some())
        || super::polyphony::step_has_independent_pitch_modifiers(step);
    if has_per_pitch_locks {
        for p in &mut step.pitches {
            let merged = merge_param_locks(p.param_locks.as_deref(), &wrapped);
            p.param_locks = (!merged.is_empty()).then_some(merged);
            let nb = parse_nudge_beats_from_locks(p.param_locks.as_deref(), 120.0);
            p.nudge_beats = (nb.abs() >= 0.001).then_some(nb);
        }
    }

    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}

/// Sets per-step or per-note off-grid micro-timing nudge (`±beats`) persisted via `(nudge: ...)`.
///
/// # Errors
/// Returns an error if `seq_index` or `step_index` is out of bounds.
pub fn set_step_micro_timing_nudge(
    source: &str,
    seq_index: usize,
    step_index: usize,
    pitch_midi: Option<u8>,
    nudge_beats: f32,
) -> Result<SurgicalEditResult, String> {
    if let Some(midi) = pitch_midi {
        return update_polyphonic_note_fields(
            source,
            seq_index,
            step_index,
            midi,
            PolyphonicNoteFieldUpdate {
                nudge_beats: Some(nudge_beats),
                ..PolyphonicNoteFieldUpdate::default()
            },
        );
    }
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let seq_len = sequences.len();
    let (seq, site) = sequences.get_mut(seq_index).ok_or_else(|| {
        format!("Melodic sequence index {seq_index} out of bounds (len {seq_len})")
    })?;
    let site_copy = *site;
    let baseline_vel = extract_post_span_default_vel(source, site_copy.post_call_byte);
    let step = seq
        .steps
        .get_mut(step_index)
        .ok_or_else(|| format!("Step index {step_index} out of bounds"))?;
    if step.is_rest || step.is_tie {
        return Err(format!("Cannot nudge rest or tie at step {step_index}"));
    }
    let clamped = nudge_beats.clamp(-0.45, 0.45);
    step.nudge_beats = clamped;
    step.param_locks = upsert_nudge_lock(step.param_locks.as_deref(), clamped);
    for p in &mut step.pitches {
        p.nudge_beats = Some(clamped);
        p.param_locks = upsert_nudge_lock(p.param_locks.as_deref(), clamped);
    }
    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}

/// Sets melodic ratchet repeat count (`1` = normal, `2`/`3`/`4` = `*2`/`*3`/`*4`) on a step or note.
///
/// # Errors
/// Returns an error if `seq_index` or `step_index` is out of bounds.
pub fn set_step_melodic_ratchet(
    source: &str,
    seq_index: usize,
    step_index: usize,
    pitch_midi: Option<u8>,
    ratchet: u8,
) -> Result<SurgicalEditResult, String> {
    let clamped = ratchet.clamp(1, 8);
    if let Some(midi) = pitch_midi {
        return update_polyphonic_note_fields(
            source,
            seq_index,
            step_index,
            midi,
            PolyphonicNoteFieldUpdate {
                ratchet: Some(clamped),
                ..PolyphonicNoteFieldUpdate::default()
            },
        );
    }
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let seq_len = sequences.len();
    let (seq, site) = sequences.get_mut(seq_index).ok_or_else(|| {
        format!("Melodic sequence index {seq_index} out of bounds (len {seq_len})")
    })?;
    let site_copy = *site;
    let baseline_vel = extract_post_span_default_vel(source, site_copy.post_call_byte);
    let step = seq
        .steps
        .get_mut(step_index)
        .ok_or_else(|| format!("Step index {step_index} out of bounds"))?;
    if step.is_rest || step.is_tie {
        return Err(format!("Cannot ratchet rest or tie at step {step_index}"));
    }
    step.ratchet = clamped;
    for p in &mut step.pitches {
        p.ratchet = Some(clamped);
    }
    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}

fn clear_replace_mode_steps(
    steps: &mut [PianoRollStep],
    notes: &[RecordedMidiNote],
    step_beats: f64,
    beats_per_bar: f64,
    baseline_vel: f32,
) {
    let total_steps = steps.len();
    if total_steps == 0 || notes.is_empty() {
        return;
    }
    let mut loop_offset = 0usize;
    let mut prev_local_step: Option<usize> = None;
    let mut min_unwrapped = usize::MAX;
    let mut max_unwrapped = 0usize;

    for rec in notes {
        let raw_start = (rec.start_beat.max(0.0) / step_beats).round().max(0.0) as usize;
        let local_start = raw_start % total_steps;
        if raw_start < total_steps
            && let Some(prev) = prev_local_step
            && local_start < prev
        {
            loop_offset = loop_offset.saturating_add(total_steps);
        }
        prev_local_step = Some(local_start);
        let unwrapped_start = raw_start.saturating_add(loop_offset);
        let dur_span = ((rec.duration_beats.max(step_beats) / step_beats)
            .ceil()
            .max(1.0) as usize)
            .saturating_sub(1);
        let unwrapped_end = unwrapped_start.saturating_add(dur_span);
        min_unwrapped = min_unwrapped.min(unwrapped_start);
        max_unwrapped = max_unwrapped.max(unwrapped_end);
    }

    let covered_span = max_unwrapped
        .saturating_sub(min_unwrapped)
        .saturating_add(1);
    if covered_span >= total_steps {
        for (idx, slot) in steps.iter_mut().enumerate() {
            *slot = PianoRollStep::rest(idx, baseline_vel);
        }
        return;
    }

    let start_step = min_unwrapped % total_steps;
    let end_step = max_unwrapped % total_steps;
    if end_step < start_step {
        // Loop wrap: clear only the tail [start_step..len) and wrapped head [0..=end_step],
        // keeping untouched middle bars intact.
        for (idx, slot) in steps
            .iter_mut()
            .enumerate()
            .take(total_steps)
            .skip(start_step)
        {
            *slot = PianoRollStep::rest(idx, baseline_vel);
        }
        for (idx, slot) in steps.iter_mut().enumerate().take(end_step + 1) {
            *slot = PianoRollStep::rest(idx, baseline_vel);
        }
    } else {
        let bar_steps = (beats_per_bar / step_beats).round().max(1.0) as usize;
        let range_start = (start_step / bar_steps) * bar_steps;
        let range_end = (((end_step / bar_steps) + 1) * bar_steps).min(total_steps);
        for (idx, slot) in steps
            .iter_mut()
            .enumerate()
            .take(range_end)
            .skip(range_start)
        {
            *slot = PianoRollStep::rest(idx, baseline_vel);
        }
    }
}

/// Records timed MIDI notes into a melodic sequence (`M39.8`).
///
/// Supports both [`MidiRecordMode::Overdub`] and [`MidiRecordMode::Replace`] modes while
/// preserving real held durations, loop-boundary wrap safety, and (when `quantize == false`) exact
/// sub-step `(nudge: ...)` micro-timing offsets.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds.
pub fn record_polyphonic_midi_notes(
    source: &str,
    seq_index: usize,
    notes: &[RecordedMidiNote],
    mode: MidiRecordMode,
    quantize: bool,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let seq_len = sequences.len();
    let (seq, site) = sequences.get_mut(seq_index).ok_or_else(|| {
        format!("Melodic sequence index {seq_index} out of bounds (len {seq_len})")
    })?;
    let site_copy = *site;
    let baseline_vel = extract_post_span_default_vel(source, site_copy.post_call_byte);
    let step_beats = if seq.step_duration_beats > 0.0 && seq.step_duration_beats.is_finite() {
        seq.step_duration_beats
    } else {
        0.25
    };
    let beats_per_bar =
        crate::lens::workspace::song_mutations::extract_source_beats_per_bar(source)
            .clamp(0.5, 64.0);
    let min_bar_steps = (beats_per_bar / step_beats).round().max(1.0) as usize;
    let total_steps = seq.steps.len().max(min_bar_steps);
    ensure_step_capacity(seq, total_steps - 1, baseline_vel);

    if mode == MidiRecordMode::Replace && !notes.is_empty() {
        clear_replace_mode_steps(
            &mut seq.steps,
            notes,
            step_beats,
            beats_per_bar,
            baseline_vel,
        );
    }

    for rec in notes {
        let raw_step_f = rec.start_beat.max(0.0) / step_beats;
        let nearest_step = raw_step_f.round().max(0.0) as usize;
        let step_idx = nearest_step % seq.steps.len();
        let nudge_beats = if quantize {
            0.0_f32
        } else {
            ((raw_step_f - nearest_step as f64) * step_beats).clamp(-0.45, 0.45) as f32
        };
        let dur_steps_raw = (rec.duration_beats.max(0.05) / step_beats) as f32;
        let dur_steps = if quantize {
            ((dur_steps_raw * 2.0).round() / 2.0).clamp(0.25, 32.0)
        } else {
            ((dur_steps_raw * 100.0).round() / 100.0).clamp(0.125, 32.0)
        };
        let vel = rec.velocity.clamp(0.01, 1.0);
        let note_name = format_midi_for_key(rec.midi, &root, &scale);
        let locks = (nudge_beats.abs() >= 0.001)
            .then(|| upsert_nudge_lock(None, nudge_beats))
            .flatten();
        let pitch = PianoRollPitch {
            note_name,
            midi: rec.midi,
            freq_hz: midi_to_freq(f64::from(rec.midi)) as f32,
            velocity: Some(vel),
            duration_steps: Some(dur_steps),
            ratchet: None,
            nudge_beats: (nudge_beats.abs() >= 0.001).then_some(nudge_beats),
            param_locks: locks,
        };
        merge_recorded_pitch(&mut seq.steps[step_idx], pitch, vel, dur_steps, nudge_beats);
    }

    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}

fn merge_recorded_pitch(
    step: &mut PianoRollStep,
    pitch: PianoRollPitch,
    vel: f32,
    dur_steps: f32,
    nudge_beats: f32,
) {
    if step.is_rest || step.is_tie {
        step.is_rest = false;
        step.is_tie = false;
        step.chord_symbol = None;
        step.pitches.clear();
        step.velocity = vel;
        step.duration_steps = dur_steps;
        step.nudge_beats = nudge_beats;
        step.param_locks.clone_from(&pitch.param_locks);
        step.pitches.push(pitch);
        return;
    }
    let base_vel = step.velocity;
    let base_dur = step.duration_steps;
    let base_rat = step.ratchet;
    let base_nudge = step.nudge_beats;
    let base_locks = step.param_locks.clone();
    step.chord_symbol = None;
    for existing in &mut step.pitches {
        if existing.velocity.is_none() {
            existing.velocity = Some(base_vel);
        }
        if existing.duration_steps.is_none() {
            existing.duration_steps = Some(base_dur);
        }
        if existing.ratchet.is_none() && base_rat > 1 {
            existing.ratchet = Some(base_rat);
        }
        if existing.nudge_beats.is_none() && base_nudge.abs() >= 0.001 {
            existing.nudge_beats = Some(base_nudge);
        }
        if existing.param_locks.is_none() && base_locks.is_some() {
            existing.param_locks.clone_from(&base_locks);
        }
    }
    if let Some(ex) = step.pitches.iter_mut().find(|p| p.midi == pitch.midi) {
        *ex = pitch;
    } else {
        step.pitches.push(pitch);
    }
}
