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

const DEFAULT_STEP_DURATION_BEATS: f64 = 0.25;
const MIN_NATURAL_DURATION_BEATS: f64 = 1e-4;
const SECTION_DEFICIT_EPSILON_BEATS: f64 = 1e-3;
const EXACT_REPEAT_RATIO_TOLERANCE: f64 = 0.05;
const EXPLICIT_STEP_DURATION_EPSILON: f32 = 1e-4;
const MIN_REPEAT_MULTIPLIER: f64 = 2.0;

#[derive(Clone, Copy, Debug)]
struct BarLineTokenSpan {
    start: usize,
    end: usize,
}

fn has_misplaced_bar_line_diagnostic(edit: &SurgicalEditResult) -> bool {
    edit.diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::BarLineMisplaced))
}

const fn shifted_span_end(old_len: usize, new_len: usize, old_end: usize) -> Option<usize> {
    if new_len >= old_len {
        old_end.checked_add(new_len - old_len)
    } else {
        old_end.checked_sub(old_len - new_len)
    }
}

/// When a surgical note/duration edit breaks hand-placed `|` bar lines inside a melodic array,
/// strips the stale `|` separators inside that array while keeping untouched chord variables and
/// tokens intact (falling back to canonical step reformatting only if needed).
pub(super) fn strip_misplaced_bar_lines_if_needed(
    source: &str,
    array_start: usize,
    array_end: usize,
    edit: SurgicalEditResult,
    steps: &[PianoRollStep],
    baseline_vel: f32,
) -> Result<SurgicalEditResult, String> {
    if !has_misplaced_bar_line_diagnostic(&edit) {
        return Ok(edit);
    }
    if let Some(new_end) = shifted_span_end(source.len(), edit.new_source.len(), array_end)
        && let Some(array_slice) = edit.new_source.get(array_start..new_end)
    {
        match Lexer::new(array_slice).tokenize() {
            Ok(tokens) => {
                let bar_spans: Vec<BarLineTokenSpan> = tokens
                    .iter()
                    .filter(|t| {
                        matches!(
                            t.token_type,
                            crate::types::TokenType::BarLine | crate::types::TokenType::PipeChar
                        )
                    })
                    .map(|t| BarLineTokenSpan {
                        start: t.start.offset,
                        end: t.end.offset,
                    })
                    .collect();
                if !bar_spans.is_empty() {
                    let mut cleaned = String::with_capacity(array_slice.len());
                    let mut cursor = 0usize;
                    for span in bar_spans {
                        if span.start >= cursor && span.end <= array_slice.len() {
                            let prefix = &array_slice[cursor..span.start];
                            let trimmed_prefix = if prefix.ends_with(' ')
                                && array_slice[span.end..].starts_with(' ')
                            {
                                &prefix[..prefix.len() - 1]
                            } else {
                                prefix
                            };
                            cleaned.push_str(trimmed_prefix);
                            cursor = span.end;
                        }
                    }
                    cleaned.push_str(&array_slice[cursor..]);
                    let retried =
                        apply_surgical_replacement(source, array_start, array_end, cleaned)?;
                    if !has_misplaced_bar_line_diagnostic(&retried) {
                        return Ok(retried);
                    }
                }
            }
            Err(err) => {
                tracing::debug!(
                    error = %err,
                    "Failed tokenizing edited melodic array while stripping misplaced bar lines"
                );
            }
        }
    }
    apply_surgical_replacement(
        source,
        array_start,
        array_end,
        format_piano_roll_steps(steps, baseline_vel),
    )
}

/// Finalizes a piano-roll step mutation by stripping stale `|` bar lines if a duration edit
/// shifted bar boundaries, and appending a `* N` loop multiplier if the edited sequence triggers
/// `ProgressionLoopsInSection`.
pub(super) fn finalize_piano_roll_step_edit(
    source: &str,
    seq: &MelodicSequenceLens,
    edit: SurgicalEditResult,
    baseline_vel: f32,
) -> Result<SurgicalEditResult, String> {
    let edit = strip_misplaced_bar_lines_if_needed(
        source,
        seq.array_span.start_byte,
        seq.array_span.end_byte,
        edit,
        &seq.steps,
        baseline_vel,
    )?;
    if edit
        .diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
        && let Some(repeats) =
            resolve_section_loop_multiplier_if_needed(source, seq, seq.array_span.end_byte)
    {
        let edited_array =
            shifted_span_end(source.len(), edit.new_source.len(), seq.array_span.end_byte)
                .and_then(|new_end| edit.new_source.get(seq.array_span.start_byte..new_end))
                .map_or_else(
                    || format_piano_roll_steps(&seq.steps, baseline_vel),
                    ToString::to_string,
                );
        let with_mult = format!("{edited_array} * {repeats}");
        return apply_surgical_replacement(
            source,
            seq.array_span.start_byte,
            seq.array_span.end_byte,
            with_mult,
        );
    }
    Ok(edit)
}

pub(super) fn resolve_section_loop_multiplier_if_needed(
    source: &str,
    seq: &MelodicSequenceLens,
    end_byte: usize,
) -> Option<usize> {
    let sec_clean = seq.section_name.trim().trim_start_matches('#');
    if sec_clean.is_empty() || sec_clean.eq_ignore_ascii_case("global") {
        return None;
    }
    let line_tail = source
        .get(end_byte..)
        .and_then(|s| s.lines().next())
        .unwrap_or("")
        .trim_start();
    if line_tail.starts_with('*') {
        return None;
    }
    let tokens = match Lexer::new(source).tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Failed tokenizing source for section loop multiplier");
            return None;
        }
    };
    let (sections, _) =
        super::super::arrangement_and_fx::extract_sections_and_routing(source, &tokens);
    let sec = sections.iter().find(|s| {
        s.name
            .trim()
            .trim_start_matches('#')
            .eq_ignore_ascii_case(sec_clean)
    })?;
    let step_beats = if seq.step_duration_beats > 0.0 {
        seq.step_duration_beats
    } else {
        DEFAULT_STEP_DURATION_BEATS
    };
    let grid_dur = (seq.steps.len() as f64) * step_beats;
    let explicit_dur: f64 = seq
        .steps
        .iter()
        .map(|st| f64::from(st.duration_steps.max(1.0)) * step_beats)
        .sum();
    let has_ties = seq.steps.iter().any(|st| st.is_tie);
    let has_explicit_multi_step = seq
        .steps
        .iter()
        .any(|st| st.duration_steps > 1.0 + EXPLICIT_STEP_DURATION_EPSILON);
    // Prefer summed explicit step durations when no `~` ties double-count held slots; never fall
    // through to the raw grid-slot count when explicit durations are already shorter than the
    // section (e.g. `[Cm9:2beats Fm9:2beats]` in `10beats` is 4 beats -> `* 3`, not 0.5 -> `* 20`).
    let (primary_dur, fallback_dur) = if !has_ties && has_explicit_multi_step {
        (explicit_dur, grid_dur)
    } else {
        (grid_dur, explicit_dur)
    };
    let natural_dur = if primary_dur > MIN_NATURAL_DURATION_BEATS
        && primary_dur < sec.duration_beats - SECTION_DEFICIT_EPSILON_BEATS
    {
        primary_dur
    } else if fallback_dur > MIN_NATURAL_DURATION_BEATS
        && fallback_dur < sec.duration_beats - SECTION_DEFICIT_EPSILON_BEATS
    {
        fallback_dur
    } else {
        return None;
    };
    let ratio = sec.duration_beats / natural_dur;
    let rounded = ratio.round();
    if (ratio - rounded).abs() <= EXACT_REPEAT_RATIO_TOLERANCE && rounded >= MIN_REPEAT_MULTIPLIER {
        return Some(rounded as usize);
    }
    let ceiled = ratio.ceil().max(MIN_REPEAT_MULTIPLIER);
    ceiled.is_finite().then_some(ceiled as usize)
}

const fn one_based_line_at_byte(source: &str, byte_offset: usize) -> usize {
    let bytes = source.as_bytes();
    let clamped = if byte_offset < bytes.len() {
        byte_offset
    } else {
        bytes.len()
    };
    let mut line = 1usize;
    let mut i = 0usize;
    while i < clamped {
        if bytes[i] == b'\n' {
            line += 1;
        }
        i += 1;
    }
    line
}

/// Automatically inserts explicit `* N` repeat multipliers on any sub-section multi-chord
/// sequences flagged with [`crate::types::DiagnosticCode::ProgressionLoopsInSection`].
///
/// # Errors
/// Returns an error if lexing or surgical replacement fails.
pub fn fix_progression_loops_in_source(source: &str) -> Result<SurgicalEditResult, String> {
    let compiled = crate::lens::compile_cached(source);
    let offending_lines: alloc::collections::BTreeSet<usize> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
        .map(|d| d.line)
        .collect();
    if offending_lines.is_empty() {
        return apply_surgical_replacement(source, 0, 0, String::new());
    }
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let sequences = extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let mut insertions: Vec<(usize, usize, String)> = Vec::new();
    for (seq, site) in &sequences {
        let end_byte = if site.is_var_backed {
            site.post_call_byte
        } else {
            resolve_replacement_span(seq).1
        };
        let matches_line = offending_lines.contains(&seq.array_span.line)
            || (site.is_var_backed
                && offending_lines.contains(&one_based_line_at_byte(source, site.post_call_byte)));
        if !matches_line {
            continue;
        }
        if let Some(repeats) = resolve_section_loop_multiplier_if_needed(source, seq, end_byte) {
            insertions.push((end_byte, end_byte, format!(" * {repeats}")));
        }
    }
    if insertions.is_empty() {
        return apply_surgical_replacement(source, 0, 0, String::new());
    }
    apply_disjoint_byte_edits(source, insertions)
}

/// Expands or shrinks melodic sequence `seq_index` to `target_bars` (`1..=8` bars).
///
/// When expanding a clip containing active notes, existing steps are tiled (`Duplicate Loop`
/// ergonomics) so bars 2..N preserve the groove ready for variation; empty all-rest clips pad
/// cleanly with `_`. Trailing `* N` repeat multipliers are stripped when the resized sequence now
/// covers its enclosing section, or refreshed if `ProgressionLoopsInSection` applies.
///
/// # Errors
/// Returns an error string if `seq_index` is out of bounds or lexing/replacement fails.
pub fn set_melodic_sequence_bar_count(
    source: &str,
    seq_index: usize,
    target_bars: usize,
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
    let beats_per_bar =
        super::super::arrangement_and_fx::extract_meter_beats_per_bar(source).max(0.25);
    let step_beats = if seq.step_duration_beats > 0.0 {
        seq.step_duration_beats
    } else {
        0.25
    };
    let steps_per_bar = (beats_per_bar / step_beats).round().max(1.0) as usize;
    let clamped_bars = target_bars.clamp(1, 8);
    let target_len = clamped_bars * steps_per_bar;
    let orig_len = seq.steps.len();
    let has_active_notes = seq
        .steps
        .iter()
        .any(|st| !st.is_rest && !st.is_tie && !st.pitches.is_empty());

    let mut next_steps = Vec::with_capacity(target_len);
    for idx in 0..target_len {
        if idx < orig_len {
            let mut st = seq.steps[idx].clone();
            st.step_index = idx;
            next_steps.push(st);
        } else if has_active_notes && orig_len > 0 {
            let mut st = seq.steps[idx % orig_len].clone();
            st.step_index = idx;
            next_steps.push(st);
        } else {
            next_steps.push(PianoRollStep::rest(idx, baseline_vel));
        }
    }
    seq.steps = next_steps;

    let (start_byte, mut end_byte) = if site_copy.is_var_backed {
        (seq.array_span.start_byte, seq.array_span.end_byte)
    } else {
        resolve_replacement_span(seq)
    };
    if !site_copy.is_var_backed
        && let Some(tail) = source.get(end_byte..)
    {
        let line_tail = tail.lines().next().unwrap_or("");
        let trimmed_start = line_tail.trim_start();
        if let Some(after_star) = trimmed_start.strip_prefix('*') {
            let after_ws = after_star.trim_start();
            let digits_len = after_ws.bytes().take_while(u8::is_ascii_digit).count();
            if digits_len > 0 {
                let consumed = (line_tail.len() - trimmed_start.len())
                    + 1
                    + (after_star.len() - after_ws.len())
                    + digits_len;
                end_byte += consumed;
            }
        }
    }
    let replacement = if site_copy.is_var_backed {
        format_piano_roll_steps(&seq.steps, baseline_vel)
    } else {
        format_sequence_with_suffix(seq, baseline_vel)
    };
    let edit = apply_canonical_preserving_edit(source, start_byte, end_byte, replacement)?;
    if edit
        .diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
    {
        return fix_progression_loops_in_source(&edit.new_source);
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
        let edit =
            apply_canonical_preserving_edit(source, start_byte, end_byte, replacement.clone())?;
        if edit
            .diagnostics
            .iter()
            .any(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
            && let Some(repeats) = resolve_section_loop_multiplier_if_needed(source, seq, end_byte)
        {
            let with_mult = format!("{replacement} * {repeats}");
            return apply_canonical_preserving_edit(source, start_byte, end_byte, with_mult);
        }
        Ok(edit)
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

    let edit = if site_copy.is_var_backed {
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
        apply_disjoint_byte_edits(source, edits)?
    } else {
        let (start_byte, end_byte) = resolve_replacement_span(seq);
        let replacement = format_sequence_with_suffix(seq, baseline_vel);
        apply_canonical_preserving_edit(source, start_byte, end_byte, replacement)?
    };
    if edit
        .diagnostics
        .iter()
        .any(|d| d.code == Some(crate::types::DiagnosticCode::ProgressionLoopsInSection))
    {
        return fix_progression_loops_in_source(&edit.new_source);
    }
    Ok(edit)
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

#[cfg(test)]
mod progression_loop_fix_tests {
    use super::{fix_progression_loops_in_source, set_melodic_sequence_bar_count};

    #[test]
    fn fixes_progression_loop_diagnostic_and_section_resize() {
        let broken = "\
bpm: 124
chords = PolySynth(waveform: #tine)
#loop 4bars {
    chords [<A3 C4 E4> _ _ _  _ _ _ _  <G3 B3 D4> _ _ _  _ _ _ _]
}
song { #loop }
";
        let fixed = fix_progression_loops_in_source(broken).expect("auto-fix should succeed");
        assert!(
            fixed.new_source.contains("* 4"),
            "Expected `* 4` after fix_progression_loops_in_source:\n{}",
            fixed.new_source
        );
        assert!(
            fixed.diagnostics.is_empty(),
            "Expected zero diagnostics after fix, got: {:?}",
            fixed.diagnostics
        );

        let one_bar = "\
bpm: 124
chords = PolySynth(waveform: #tine)
#loop 1bar {
    chords [<A3 C4 E4> _ _ _  _ _ _ _  <G3 B3 D4> _ _ _  _ _ _ _]
}
song { #loop }
";
        let resized =
            crate::lens::resize_section_beats(one_bar, 0, 16.0).expect("resize should succeed");
        assert!(
            resized.new_source.contains("* 4"),
            "Expected `* 4` when resizing 1-bar multi-chord section to 4 bars:\n{}",
            resized.new_source
        );
        assert!(
            resized.diagnostics.is_empty(),
            "Expected zero diagnostics after resize, got: {:?}",
            resized.diagnostics
        );

        let four_bar_intro = "\
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 3.6khz)
#intro 4bars {
    lead [<C4 Eb4 G4>:1bar <Ab3 C4 Eb4>:1bar <Bb3 D4 F4>:1bar <G3 Bb3 D4>:1bar]
}
song { #intro }
";
        let resized_intro = crate::lens::resize_section_beats(four_bar_intro, 0, 20.0)
            .expect("resizing 4-bar #intro to 5bars should succeed");
        assert!(
            resized_intro.new_source.contains("#intro 5bars"),
            "Expected #intro 5bars header:\n{}",
            resized_intro.new_source
        );
        assert!(
            resized_intro.new_source.contains("] * 2"),
            "Expected `* 2` multiplier on 4-bar chord loop inside 5-bar section:\n{}",
            resized_intro.new_source
        );
        assert!(
            resized_intro.diagnostics.is_empty(),
            "Expected zero diagnostics after resizing #intro to 5bars, got: {:?}",
            resized_intro.diagnostics
        );

        let resized_starter =
            crate::lens::resize_section_beats(crate::DEFAULT_INITIAL_SCRIPT, 0, 12.0)
                .expect("resizing default starter #vhs_intro from 2bars to 3bars should succeed");
        assert!(
            resized_starter.new_source.contains("#vhs_intro 3bars"),
            "Expected #vhs_intro 3bars header:\n{}",
            resized_starter.new_source
        );
        assert!(
            resized_starter.diagnostics.is_empty(),
            "Expected zero diagnostics after resizing default starter #vhs_intro to 3bars, got: {:?}",
            resized_starter.diagnostics
        );
        assert_eq!(
            crate::formatter::format_script(&resized_starter.new_source),
            resized_starter.new_source,
            "Resized default starter must stay tona-fmt canonical"
        );

        let explicit_non_int = "\
bpm: 120
chords = PolySynth(waveform: #tine)
#loop 10beats {
    chords [Cm9:2beats Fm9:2beats]
}
song { #loop }
";
        let fixed_explicit =
            fix_progression_loops_in_source(explicit_non_int).expect("explicit dur auto-fix");
        assert!(
            fixed_explicit.new_source.contains("* 3"),
            "Expected `* 3` for 4-beat explicit-duration chord loop in 10-beat section:\n{}",
            fixed_explicit.new_source
        );
        assert!(
            fixed_explicit.diagnostics.is_empty(),
            "Expected zero diagnostics for explicit-duration auto-fix, got: {:?}",
            fixed_explicit.diagnostics
        );
    }

    #[test]
    fn resizes_melodic_sequence_bar_count_and_strips_or_restores_multiplier() {
        let one_bar_multi = "\
bpm: 124
root: A2
scale: #minor
chords = PolySynth(waveform: #tine)
#loop 4bars {
    chords [<A3 C4 E4> _ _ _  _ _ _ _  <G3 B3 D4> _ _ _  _ _ _ _] * 4
}
song { #loop }
";
        let expanded_4b =
            set_melodic_sequence_bar_count(one_bar_multi, 0, 4).expect("expand to 4 bars");
        assert!(
            !expanded_4b.new_source.contains("* 4"),
            "Expected redundant `* 4` stripped when expanded to 4 bars:\n{}",
            expanded_4b.new_source
        );
        assert!(
            expanded_4b.diagnostics.is_empty(),
            "Expected zero diagnostics after 4-bar expansion: {:?}",
            expanded_4b.diagnostics
        );
        let lens_4b = crate::lens::extract_document_lens(&expanded_4b.new_source);
        assert_eq!(lens_4b.melodic_sequences[0].steps.len(), 64);

        let shrunk_1b =
            set_melodic_sequence_bar_count(&expanded_4b.new_source, 0, 1).expect("shrink to 1 bar");
        assert!(
            shrunk_1b.new_source.contains("* 4"),
            "Expected `* 4` restored when shrinking multi-chord clip back to 1 bar in 4-bar section:\n{}",
            shrunk_1b.new_source
        );
        assert!(
            shrunk_1b.diagnostics.is_empty(),
            "Expected zero diagnostics after shrink to 1 bar: {:?}",
            shrunk_1b.diagnostics
        );
        let lens_1b = crate::lens::extract_document_lens(&shrunk_1b.new_source);
        assert_eq!(lens_1b.melodic_sequences[0].steps.len(), 16);

        let empty_clip = "\
bpm: 124
root: A2
scale: #minor
bass = MonoSynth()
#loop 4bars {
    bass [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
song { #loop }
";
        let expanded_empty =
            set_melodic_sequence_bar_count(empty_clip, 0, 2).expect("expand empty clip to 2 bars");
        let lens_empty = crate::lens::extract_document_lens(&expanded_empty.new_source);
        assert_eq!(lens_empty.melodic_sequences[0].steps.len(), 32);
        assert!(
            lens_empty.melodic_sequences[0]
                .steps
                .iter()
                .all(|s| s.is_rest),
            "Expected expanded empty clip to stay all rests"
        );
    }

    #[test]
    fn update_piano_roll_step_strips_misplaced_bar_lines_preserving_chord_vars() {
        let src = "\
bpm: 112
root: Eb4
scale: #minor
c_ebm9 = <Eb3 Gb3 Bb3 Db4 F4>
c_bmaj7 = <B2 Eb3 Gb3 Bb3>
pad = PolySynth(waveform: #saw)
pad > out
#verse 2bars {
    pad [ c_ebm9@0.56:1bar | c_bmaj7@0.68:1bar ]
}
song { #verse }
";
        let edited = super::super::update_piano_roll_step(
            src,
            0,
            0,
            vec!["Eb3".to_string(), "Gb3".to_string()],
            0.56,
            2.0,
            1.0,
        )
        .expect("updating duration in bar-lined sequence should succeed");
        assert!(
            edited.diagnostics.is_empty(),
            "Expected zero diagnostics after stripping misplaced bar lines, got: {:?}",
            edited.diagnostics
        );
        assert!(
            edited.new_source.contains("c_bmaj7@0.68:1bar"),
            "Untouched chord variable should be preserved:\n{}",
            edited.new_source
        );
        assert!(
            !edited.new_source.contains('|'),
            "Stale misplaced bar line should be stripped:\n{}",
            edited.new_source
        );
    }
}
