//! Polyphonic Piano Roll Lenses & Surgical Mutators (`M39.8`).
//!
//! Provides true polyphonic note editing with independent per-note durations, velocities,
//! micro-timing nudges (`(nudge: ...)`), melodic ratchets (`*2`/`*3`/`*4`), triplet grid
//! divisions (`/8t`, `/16t`), parallel voice layer parsing (`([... ] | [... ])`), and
//! Overdub / Replace / Unquantized MIDI recording directly into canonical `.tona` source.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use serde::{Deserialize, Serialize};

pub use super::grid_and_recording::{
    record_polyphonic_midi_notes, set_melodic_grid_division, set_step_melodic_ratchet,
    set_step_micro_timing_nudge, set_step_param_lock,
};
use super::{
    Lexer, MelodicSequenceLens, PianoRollPitch, PianoRollStep, SurgicalEditResult, Token,
    TokenType, extract_melodic_sequences_with_sites, extract_script_root_and_scale,
    extract_token_modifiers, format_clean_number, format_midi_for_key,
    grid_and_recording::apply_sequence_note_edit,
    is_chord_symbol, merge_param_locks, midi_to_freq,
    mutations::{extract_post_span_default_vel, format_piano_roll_steps},
    parse_note, resolve_chord_notes,
};

/// Recording merge mode for live and retroactive MIDI capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiRecordMode {
    /// Merges newly recorded notes into the existing polyphonic pattern without erasing siblings.
    Overdub,
    /// Replaces notes inside the recorded step span cleanly while keeping outside bars intact.
    Replace,
}

/// Independent per-note edit payload for polyphonic Piano Roll mutations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PianoRollNoteEdit {
    /// Canonical note name (`"C4"`, `"Eb4"`, `"C4->G4"`).
    pub note_name: String,
    /// Optional independent per-note velocity (`0.01..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<f32>,
    /// Optional independent per-note duration in steps (`0.125..=128.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_steps: Option<f32>,
    /// Optional independent per-note ratchet subdivision (`1..=8`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratchet: Option<u8>,
    /// Optional independent per-note micro-timing nudge in beats (positive = late, negative = early).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nudge_beats: Option<f32>,
    /// Optional independent per-note parameter locks (`"(cutoff: 1.8khz)"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param_locks: Option<String>,
}

/// Partial per-note field update for [`update_polyphonic_note_fields`] (`M39.8`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PolyphonicNoteFieldUpdate {
    /// Optional replacement per-note velocity (`0.01..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<f32>,
    /// Optional replacement per-note duration in steps (`0.125..=128.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_steps: Option<f32>,
    /// Optional replacement per-note ratchet subdivision (`1..=8`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratchet: Option<u8>,
    /// Optional replacement per-note micro-timing nudge in beats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nudge_beats: Option<f32>,
}

/// A timed MIDI note captured during live recording or retroactive capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordedMidiNote {
    /// Canonical MIDI note number (`0..=127`).
    pub midi: u8,
    /// Start position in beats relative to the pattern start (`>= 0.0`).
    pub start_beat: f64,
    /// Held duration in beats (computed from real `note_off` timing, `> 0.0`).
    pub duration_beats: f64,
    /// Normalized note velocity (`0.01..=1.0`).
    pub velocity: f32,
}

/// Maps a grid label (`"1/8"`, `"1/16"`, `"1/32"`, `"1/8T"`, `"1/16T"`) to
/// `(canonical_suffix, step_duration_beats, steps_per_bar_4_4)`.
#[must_use]
pub fn resolve_grid_division_spec(grid: &str) -> Option<(Option<&'static str>, f64, usize)> {
    let norm = grid
        .trim()
        .trim_start_matches('/')
        .to_ascii_lowercase()
        .replace(' ', "");
    match norm.as_str() {
        "1/4" | "4" => Some((Some("/4"), 1.0, 4)),
        "1/8" | "8" => Some((Some("/8"), 0.5, 8)),
        "1/16" | "16" => Some((None, 0.25, 16)),
        "1/32" | "32" => Some((Some("/32"), 0.125, 32)),
        "1/8t" | "8t" | "1/8triplet" | "8triplet" => Some((Some("/8t"), 1.0 / 3.0, 12)),
        "1/16t" | "16t" | "1/16triplet" | "16triplet" => Some((Some("/16t"), 1.0 / 6.0, 24)),
        _ => None,
    }
}

/// Parses a trailing `/8`, `/16`, `/32`, `/8t`, `/16t` grid suffix starting at `tokens[start_idx]`.
/// Returns `(grid_suffix, step_duration_beats, last_consumed_token_idx)`.
#[must_use]
pub(super) fn parse_trailing_grid_suffix(
    tokens: &[Token],
    start_idx: usize,
) -> Option<(String, f64, usize)> {
    let slash = tokens.get(start_idx)?;
    if slash.token_type != TokenType::Slash {
        return None;
    }
    let num_tok = tokens.get(start_idx + 1)?;
    if num_tok.token_type != TokenType::Number {
        return None;
    }
    let denom = num_tok.num_value?.round() as u32;
    if denom == 0 {
        return None;
    }
    let mut is_triplet = num_tok
        .unit
        .as_deref()
        .is_some_and(|u| u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet"));
    let mut end_idx = start_idx + 1;
    if !is_triplet
        && let Some(next_tok) = tokens.get(start_idx + 2)
        && next_tok.start.offset == num_tok.end.offset
        && next_tok.token_type == TokenType::Ident
        && (next_tok.value.eq_ignore_ascii_case("t")
            || next_tok.value.eq_ignore_ascii_case("triplet"))
    {
        is_triplet = true;
        end_idx = start_idx + 2;
    }
    let step_beats = if is_triplet {
        (4.0 / f64::from(denom)) * (2.0 / 3.0)
    } else {
        4.0 / f64::from(denom)
    };
    let suffix = if is_triplet {
        format!("/{denom}t")
    } else {
        format!("/{denom}")
    };
    Some((suffix, step_beats, end_idx))
}

fn parse_finite_nudge_f64(raw: &str) -> Option<f64> {
    match raw.parse::<f64>() {
        Ok(val) if val.is_finite() => Some(val),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(raw, error = %err, "Ignoring non-numeric piano roll nudge lock");
            None
        }
    }
}

/// Extracts `(nudge: ...)` in beats from a parameter-lock string like `"(cutoff: 800hz, nudge: 0.04)"`.
#[must_use]
pub(super) fn parse_nudge_beats_from_locks(locks: Option<&str>, bpm: f64) -> f32 {
    let Some(raw) = locks else {
        return 0.0;
    };
    let inner = raw.trim().trim_start_matches('(').trim_end_matches(')');
    for part in inner.split(',') {
        let Some((k, v)) = part.split_once(':') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case("nudge") {
            continue;
        }
        let vt = v.trim();
        let lower = vt.to_ascii_lowercase();
        if let Some(ms_str) = lower.strip_suffix("ms") {
            if let Some(ms) = parse_finite_nudge_f64(ms_str.trim().trim_end_matches('.')) {
                let beats = (ms / 1000.0) * (bpm.clamp(20.0, 300.0) / 60.0);
                return beats.clamp(-0.5, 0.5) as f32;
            }
        } else if let Some(s_str) = lower.strip_suffix('s') {
            if let Some(sec) = parse_finite_nudge_f64(s_str.trim().trim_end_matches('.')) {
                let beats = sec * (bpm.clamp(20.0, 300.0) / 60.0);
                return beats.clamp(-0.5, 0.5) as f32;
            }
        } else if let Some(beats) = parse_finite_nudge_f64(vt) {
            return beats.clamp(-0.5, 0.5) as f32;
        }
    }
    0.0
}

/// Inserts, updates, or removes `nudge:` inside an existing parameter-lock string.
#[must_use]
pub(super) fn upsert_nudge_lock(existing: Option<&str>, nudge_beats: f32) -> Option<String> {
    let mut pairs: Vec<(String, String)> = existing.map_or_else(Vec::new, |raw| {
        raw.trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .split(',')
            .filter_map(|part| {
                let (k, v) = part.split_once(':')?;
                let (kt, vt) = (k.trim(), v.trim());
                (!kt.is_empty() && !vt.is_empty() && !kt.eq_ignore_ascii_case("nudge"))
                    .then(|| (kt.to_string(), vt.to_string()))
            })
            .collect()
    });
    if nudge_beats.abs() >= 0.001 {
        let clamped = nudge_beats.clamp(-0.45, 0.45);
        let formatted = format_clean_number(f64::from((clamped * 1000.0).round() / 1000.0));
        pairs.push(("nudge".to_string(), formatted));
    }
    if pairs.is_empty() {
        return None;
    }
    let joined = pairs
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("({joined})"))
}

/// Checks if a sequence step requires per-pitch independent formatting inside `<...>`.
#[must_use]
pub(super) fn step_has_independent_pitch_modifiers(step: &PianoRollStep) -> bool {
    if step.pitches.len() <= 1 {
        return false;
    }
    let first = &step.pitches[0];
    let first_dur = first.effective_duration(step.duration_steps);
    let first_vel = first.effective_velocity(step.velocity);
    let first_rat = first.effective_ratchet(step.ratchet);
    let first_nudge = first.effective_nudge(step.nudge_beats);
    step.pitches.iter().any(|p| {
        (p.effective_duration(step.duration_steps) - first_dur).abs() > 0.01
            || (p.effective_velocity(step.velocity) - first_vel).abs() > 0.01
            || p.effective_ratchet(step.ratchet) != first_rat
            || (p.effective_nudge(step.nudge_beats) - first_nudge).abs() > 0.001
            || p.param_locks != first.param_locks
    })
}

/// Formats a single pitch inside a polyphonic cluster `<...>` with its independent modifiers.
#[must_use]
pub fn format_polyphonic_pitch_token(
    pitch: &PianoRollPitch,
    step: &PianoRollStep,
    baseline_vel: f32,
) -> String {
    let mut tok = pitch.note_name.clone();
    let dur = pitch.effective_duration(step.duration_steps);
    let vel = pitch.effective_velocity(step.velocity);
    let ratchet = pitch.effective_ratchet(step.ratchet);
    let nudge = pitch.effective_nudge(step.nudge_beats);
    if (dur - 1.0).abs() > 0.01 {
        tok.push(':');
        tok.push_str(&format_clean_number(f64::from(dur)));
    }
    if (vel - baseline_vel).abs() > 0.01 {
        tok.push('@');
        tok.push_str(&format_clean_number(f64::from(vel.clamp(0.01, 1.0))));
    }
    let merged_locks = if nudge.abs() >= 0.001 {
        upsert_nudge_lock(pitch.param_locks.as_deref(), nudge)
    } else {
        pitch.param_locks.clone()
    };
    if let Some(ref locks) = merged_locks {
        let trimmed = locks.trim();
        if !trimmed.is_empty() {
            if trimmed.starts_with('(') {
                tok.push_str(trimmed);
            } else {
                tok.push('(');
                tok.push_str(trimmed);
                tok.push(')');
            }
        }
    }
    if ratchet > 1 {
        tok.push('*');
        tok.push_str(&ratchet.to_string());
    }
    tok
}

/// Formats a single [`PianoRollStep`] token using canonical `SPEC.md` §5.1–§5.2 syntax.
#[must_use]
pub fn format_polyphonic_step_token(step: &PianoRollStep, baseline_vel: f32) -> String {
    if step.is_tie {
        return "~".to_string();
    }
    if step.is_rest || (step.pitches.is_empty() && step.chord_symbol.is_none()) {
        return if (step.duration_steps - 1.0).abs() > 0.01 {
            format!("_:{}", format_clean_number(f64::from(step.duration_steps)))
        } else {
            "_".to_string()
        };
    }

    if step.chord_symbol.is_none() && step_has_independent_pitch_modifiers(step) {
        let items: Vec<String> = step
            .pitches
            .iter()
            .map(|p| format_polyphonic_pitch_token(p, step, baseline_vel))
            .collect();
        let mut cluster = format!("<{}>", items.join(" "));
        if (step.probability - 1.0).abs() > 0.01 {
            cluster.push('?');
            cluster.push_str(&format_clean_number(f64::from(
                step.probability.clamp(0.0, 1.0),
            )));
        }
        return cluster;
    }

    let mut token_str = if let Some(ref sym) = step.chord_symbol {
        sym.clone()
    } else if step.pitches.len() == 1 {
        step.pitches[0].note_name.clone()
    } else {
        let names: Vec<&str> = step.pitches.iter().map(|p| p.note_name.as_str()).collect();
        format!("<{}>", names.join(" "))
    };
    let effective_dur = if step.pitches.len() == 1 {
        step.pitches[0].effective_duration(step.duration_steps)
    } else {
        step.duration_steps
    };
    let effective_vel = if step.pitches.len() == 1 {
        step.pitches[0].effective_velocity(step.velocity)
    } else {
        step.velocity
    };
    let effective_rat = if step.pitches.len() == 1 {
        step.pitches[0].effective_ratchet(step.ratchet)
    } else {
        step.ratchet
    };
    let effective_nudge = if step.pitches.len() == 1 {
        step.pitches[0].effective_nudge(step.nudge_beats)
    } else {
        step.nudge_beats
    };
    if (effective_dur - 1.0).abs() > 0.01 {
        token_str.push(':');
        token_str.push_str(&format_clean_number(f64::from(effective_dur)));
    }
    if (effective_vel - baseline_vel).abs() > 0.01 {
        token_str.push('@');
        token_str.push_str(&format_clean_number(f64::from(
            effective_vel.clamp(0.01, 1.0),
        )));
    }
    if (step.probability - 1.0).abs() > 0.01 {
        token_str.push('?');
        token_str.push_str(&format_clean_number(f64::from(
            step.probability.clamp(0.0, 1.0),
        )));
    }
    let base_locks = if step.pitches.len() == 1 && step.pitches[0].param_locks.is_some() {
        step.pitches[0].param_locks.as_deref()
    } else {
        step.param_locks.as_deref()
    };
    let merged_locks = if effective_nudge.abs() >= 0.001 {
        upsert_nudge_lock(base_locks, effective_nudge)
    } else {
        base_locks.map(ToString::to_string)
    };
    if let Some(ref locks) = merged_locks {
        let trimmed = locks.trim();
        if !trimmed.is_empty() {
            if trimmed.starts_with('(') {
                token_str.push_str(trimmed);
            } else {
                token_str.push('(');
                token_str.push_str(trimmed);
                token_str.push(')');
            }
        }
    }
    if effective_rat > 1 {
        token_str.push('*');
        token_str.push_str(&effective_rat.to_string());
    }
    token_str
}

/// Parses a parallel voice expression `([...] | [...])` starting at `lparen_idx`.
/// Returns `(layer_bracket_ranges, rparen_idx)` when every `|`-separated branch is a `[...]`.
#[must_use]
pub(super) fn find_parallel_voice_layers(
    tokens: &[Token],
    lparen_idx: usize,
) -> Option<(Vec<(usize, usize)>, usize)> {
    if tokens.get(lparen_idx)?.token_type != TokenType::LParen {
        return None;
    }
    let mut layers = Vec::new();
    let mut idx = lparen_idx + 1;
    loop {
        let tok = tokens.get(idx)?;
        if tok.token_type != TokenType::LBracket {
            return None;
        }
        let lbracket = idx;
        let mut depth = 1usize;
        idx += 1;
        while idx < tokens.len() && depth > 0 {
            match tokens[idx].token_type {
                TokenType::LBracket => depth += 1,
                TokenType::RBracket => depth -= 1,
                TokenType::Eof => return None,
                _ => {}
            }
            if depth > 0 {
                idx += 1;
            }
        }
        if idx >= tokens.len() {
            return None;
        }
        layers.push((lbracket, idx));
        idx += 1;
        let sep = tokens.get(idx)?;
        if sep.token_type == TokenType::PipeChar || sep.token_type == TokenType::BarLine {
            idx += 1;
            continue;
        }
        if sep.token_type == TokenType::RParen {
            return (layers.len() >= 2).then_some((layers, idx));
        }
        return None;
    }
}

/// Merges multiple parallel voice step arrays (`p | q`) into a single polyphonic `Vec<PianoRollStep>`
/// preserving each note's independent duration, velocity, ratchet, nudge, and parameter locks.
#[must_use]
pub(super) fn merge_parallel_voice_steps(
    layers: &[Vec<PianoRollStep>],
    default_vel: f32,
) -> Vec<PianoRollStep> {
    let max_len = layers
        .iter()
        .fold(0usize, |acc, layer| acc.max(layer.len()));
    let mut merged: Vec<PianoRollStep> = (0..max_len)
        .map(|step_index| PianoRollStep::rest(step_index, default_vel))
        .collect();

    for layer in layers {
        for (idx, src_step) in layer.iter().enumerate() {
            if src_step.is_rest || src_step.is_tie || src_step.pitches.is_empty() {
                continue;
            }
            let target = &mut merged[idx];
            target.is_rest = false;
            target.is_tie = false;
            if target.pitches.is_empty() {
                target.velocity = src_step.velocity;
                target.duration_steps = src_step.duration_steps;
                target.probability = src_step.probability;
                target.ratchet = src_step.ratchet;
                target.nudge_beats = src_step.nudge_beats;
                target.param_locks.clone_from(&src_step.param_locks);
            }
            for p in &src_step.pitches {
                let mut cloned = p.clone();
                if cloned.velocity.is_none() {
                    cloned.velocity = Some(src_step.velocity);
                }
                if cloned.duration_steps.is_none() {
                    cloned.duration_steps = Some(src_step.duration_steps);
                }
                if cloned.ratchet.is_none() && src_step.ratchet > 1 {
                    cloned.ratchet = Some(src_step.ratchet);
                }
                if cloned.nudge_beats.is_none() && src_step.nudge_beats.abs() >= 0.001 {
                    cloned.nudge_beats = Some(src_step.nudge_beats);
                }
                if cloned.param_locks.is_none() {
                    cloned.param_locks.clone_from(&src_step.param_locks);
                }
                if let Some(existing) = target.pitches.iter_mut().find(|ep| ep.midi == cloned.midi)
                {
                    *existing = cloned;
                } else {
                    target.pitches.push(cloned);
                }
            }
        }
    }
    merged
}

pub(super) const fn resolve_replacement_span(seq: &MelodicSequenceLens) -> (usize, usize) {
    if let Some(ref expr_span) = seq.expression_span {
        (expr_span.start_byte, expr_span.end_byte)
    } else {
        (seq.array_span.start_byte, seq.array_span.end_byte)
    }
}

pub(super) fn format_sequence_with_suffix(seq: &MelodicSequenceLens, baseline_vel: f32) -> String {
    let body = format_piano_roll_steps(&seq.steps, baseline_vel);
    if let Some(ref suffix) = seq.grid_suffix
        && !suffix.is_empty()
        && suffix != "/16"
    {
        return format!("{body}{suffix}");
    }
    body
}

pub(super) fn resolve_note_edit_to_pitches(
    edit: &PianoRollNoteEdit,
    root: &str,
    scale: &str,
    default_vel: f32,
) -> Result<Vec<PianoRollPitch>, String> {
    let (clean, tok_dur, tok_vel, _tok_prob, tok_locks) = extract_token_modifiers(&edit.note_name);
    if clean.is_empty() || matches!(clean.as_str(), "_" | "." | "~" | "-") {
        return Ok(Vec::new());
    }
    let velocity = edit.velocity.or(tok_vel).map(|v| v.clamp(0.01, 1.0));
    let duration_steps = edit
        .duration_steps
        .or(tok_dur)
        .map(|d| d.clamp(0.125, 128.0));
    let ratchet = edit.ratchet.map(|r| r.clamp(1, 8));
    let nudge_beats = edit.nudge_beats.map(|n| n.clamp(-0.45, 0.45));
    let mut param_locks = match (tok_locks, edit.param_locks.as_deref()) {
        (Some(a), Some(b)) => Some(merge_param_locks(Some(&a), b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b.to_string()),
        (None, None) => None,
    };
    if let Some(nb) = nudge_beats {
        param_locks = upsert_nudge_lock(param_locks.as_deref(), nb);
    }

    if let Some((from_s, to_s)) = clean.split_once("->") {
        let from_info = parse_note(from_s.trim())
            .ok_or_else(|| format!("Unrecognized glide source note in '{}'", edit.note_name))?;
        let to_info = parse_note(to_s.trim())
            .ok_or_else(|| format!("Unrecognized glide target note in '{}'", edit.note_name))?;
        return Ok(vec![PianoRollPitch {
            note_name: format!("{}->{}", from_info.name, to_info.name),
            midi: from_info.midi.round().clamp(0.0, 127.0) as u8,
            freq_hz: from_info.freq as f32,
            velocity: velocity.or(Some(default_vel)),
            duration_steps: duration_steps.or(Some(1.0)),
            ratchet,
            nudge_beats,
            param_locks,
        }]);
    }
    if let Some(info) = parse_note(&clean)
        && (info.midi < 108.0 || !is_chord_symbol(&clean))
    {
        return Ok(vec![PianoRollPitch {
            note_name: info.name,
            midi: info.midi.round().clamp(0.0, 127.0) as u8,
            freq_hz: info.freq as f32,
            velocity: velocity.or(Some(default_vel)),
            duration_steps: duration_steps.or(Some(1.0)),
            ratchet,
            nudge_beats,
            param_locks,
        }]);
    }
    if is_chord_symbol(&clean) {
        return Ok(resolve_chord_notes(&clean, root, scale)
            .into_iter()
            .map(|m| {
                let midi_u8 = m.round().clamp(0.0, 127.0) as u8;
                PianoRollPitch {
                    note_name: format_midi_for_key(midi_u8, root, scale),
                    midi: midi_u8,
                    freq_hz: midi_to_freq(m) as f32,
                    velocity: velocity.or(Some(default_vel)),
                    duration_steps: duration_steps.or(Some(1.0)),
                    ratchet,
                    nudge_beats,
                    param_locks: param_locks.clone(),
                }
            })
            .collect());
    }
    Err(format!(
        "Unrecognized note or chord name '{}'",
        edit.note_name
    ))
}

pub(super) fn ensure_step_capacity(
    seq: &mut MelodicSequenceLens,
    step_index: usize,
    baseline_vel: f32,
) {
    while seq.steps.len() <= step_index {
        let next_idx = seq.steps.len();
        seq.steps.push(PianoRollStep::rest(next_idx, baseline_vel));
    }
}

/// Replaces all notes at `step_index` with a polyphonic list of independent [`PianoRollNoteEdit`]s.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds or a note name is invalid.
pub fn sync_polyphonic_step(
    source: &str,
    seq_index: usize,
    step_index: usize,
    notes: &[PianoRollNoteEdit],
    probability: f32,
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
    ensure_step_capacity(seq, step_index, baseline_vel);

    let mut resolved_pitches = Vec::new();
    for edit in notes {
        for pitch in resolve_note_edit_to_pitches(edit, &root, &scale, baseline_vel)? {
            if let Some(existing) = resolved_pitches
                .iter_mut()
                .find(|p: &&mut PianoRollPitch| p.midi == pitch.midi)
            {
                *existing = pitch;
            } else {
                resolved_pitches.push(pitch);
            }
        }
    }

    if resolved_pitches.is_empty() {
        seq.steps[step_index] = PianoRollStep::rest(step_index, baseline_vel);
    } else {
        let lead = &resolved_pitches[0];
        let step_vel = lead.velocity.unwrap_or(baseline_vel);
        let step_dur = lead.duration_steps.unwrap_or(1.0);
        let step_rat = lead.ratchet.unwrap_or(1);
        let step_nudge = lead.nudge_beats.unwrap_or(0.0);
        let step_locks = if resolved_pitches.len() == 1 {
            lead.param_locks.clone()
        } else {
            None
        };
        seq.steps[step_index] = PianoRollStep {
            step_index,
            is_rest: false,
            is_tie: false,
            pitches: resolved_pitches,
            chord_symbol: None,
            velocity: step_vel,
            duration_steps: step_dur,
            probability: probability.clamp(0.0, 1.0),
            ratchet: step_rat,
            nudge_beats: step_nudge,
            param_locks: step_locks,
        };
    }

    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}

/// Inserts or updates a single polyphonic note at `step_index` WITHOUT overwriting or truncating
/// any sibling overlapping notes on that step or adjacent steps.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds or the note name is invalid.
pub fn upsert_polyphonic_note(
    source: &str,
    seq_index: usize,
    step_index: usize,
    note: PianoRollNoteEdit,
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
    ensure_step_capacity(seq, step_index, baseline_vel);

    let new_pitches = resolve_note_edit_to_pitches(&note, &root, &scale, baseline_vel)?;
    let step = &mut seq.steps[step_index];
    if step.is_rest || step.is_tie {
        step.is_rest = false;
        step.is_tie = false;
        step.pitches.clear();
        step.chord_symbol = None;
    } else {
        // Materialize existing sibling pitches' effective modifiers before adding/updating!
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
    }

    for np in new_pitches {
        if let Some(ex) = step.pitches.iter_mut().find(|p| p.midi == np.midi) {
            ex.note_name = np.note_name;
            ex.freq_hz = np.freq_hz;
            if note.velocity.is_some() {
                ex.velocity = np.velocity;
            }
            if note.duration_steps.is_some() {
                ex.duration_steps = np.duration_steps;
            }
            if note.ratchet.is_some() {
                ex.ratchet = np.ratchet;
            }
            if note.nudge_beats.is_some() {
                ex.nudge_beats = np.nudge_beats;
                ex.param_locks =
                    upsert_nudge_lock(ex.param_locks.as_deref(), np.nudge_beats.unwrap_or(0.0));
            }
            if let Some(ref extra_locks) = note.param_locks {
                ex.param_locks = Some(merge_param_locks(ex.param_locks.as_deref(), extra_locks));
            }
        } else {
            step.pitches.push(np);
        }
    }

    if let Some(first) = step.pitches.first() {
        step.velocity = first.effective_velocity(baseline_vel);
        step.duration_steps = first.effective_duration(1.0);
        step.ratchet = first.effective_ratchet(1);
        step.nudge_beats = first.effective_nudge(0.0);
    }

    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}

/// Edits a single pitch's duration, velocity, ratchet, or micro-timing nudge inside a polyphonic
/// step WITHOUT clobbering sibling notes on the same or overlapping steps.
///
/// # Errors
/// Returns an error if the sequence, step, or target pitch is not found.
pub fn update_polyphonic_note_fields(
    source: &str,
    seq_index: usize,
    step_index: usize,
    pitch_midi: u8,
    update: PolyphonicNoteFieldUpdate,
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
    let step = seq
        .steps
        .get_mut(step_index)
        .ok_or_else(|| format!("Step index {step_index} out of bounds"))?;
    if !step.pitches.iter().any(|p| p.midi == pitch_midi) {
        return Err(format!(
            "MIDI pitch {pitch_midi} not present on step {step_index}"
        ));
    }

    let base_vel = step.velocity;
    let base_dur = step.duration_steps;
    let base_rat = step.ratchet;
    let base_nudge = step.nudge_beats;
    let base_locks = step.param_locks.clone();
    step.chord_symbol = None;
    for p in &mut step.pitches {
        if p.velocity.is_none() {
            p.velocity = Some(base_vel);
        }
        if p.duration_steps.is_none() {
            p.duration_steps = Some(base_dur);
        }
        if p.ratchet.is_none() && base_rat > 1 {
            p.ratchet = Some(base_rat);
        }
        if p.nudge_beats.is_none() && base_nudge.abs() >= 0.001 {
            p.nudge_beats = Some(base_nudge);
        }
        if p.param_locks.is_none() && base_locks.is_some() {
            p.param_locks.clone_from(&base_locks);
        }
        if p.midi == pitch_midi {
            if let Some(v) = update.velocity {
                p.velocity = Some(v.clamp(0.01, 1.0));
            }
            if let Some(d) = update.duration_steps {
                p.duration_steps = Some(d.clamp(0.125, 128.0));
            }
            if let Some(r) = update.ratchet {
                p.ratchet = Some(r.clamp(1, 8));
            }
            if let Some(n) = update.nudge_beats {
                let clamped = n.clamp(-0.45, 0.45);
                p.nudge_beats = Some(clamped);
                p.param_locks = upsert_nudge_lock(p.param_locks.as_deref(), clamped);
            }
        }
    }
    if step.pitches.len() == 1 {
        let only = &step.pitches[0];
        step.velocity = only.effective_velocity(base_vel);
        step.duration_steps = only.effective_duration(base_dur);
        step.ratchet = only.effective_ratchet(base_rat);
        step.nudge_beats = only.effective_nudge(base_nudge);
        step.param_locks = only.param_locks.clone();
    }

    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}

/// Removes a single pitch from `step_index` without disturbing sibling notes.
///
/// # Errors
/// Returns an error if `seq_index` or `step_index` is out of bounds.
pub fn remove_polyphonic_note(
    source: &str,
    seq_index: usize,
    step_index: usize,
    pitch_midi: u8,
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
    let step = seq
        .steps
        .get_mut(step_index)
        .ok_or_else(|| format!("Step index {step_index} out of bounds"))?;
    step.chord_symbol = None;
    step.pitches.retain(|p| p.midi != pitch_midi);
    if step.pitches.is_empty() {
        *step = PianoRollStep::rest(step_index, baseline_vel);
    } else if step.pitches.len() == 1 {
        let only = &step.pitches[0];
        step.velocity = only.effective_velocity(step.velocity);
        step.duration_steps = only.effective_duration(step.duration_steps);
        step.ratchet = only.effective_ratchet(step.ratchet);
        step.nudge_beats = only.effective_nudge(step.nudge_beats);
        step.param_locks = only.param_locks.clone();
    }

    apply_sequence_note_edit(source, seq, site_copy, baseline_vel)
}
