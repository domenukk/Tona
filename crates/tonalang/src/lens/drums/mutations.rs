//! Surgical byte-span mutations for Percussion Matrix steps, Euclidean rhythms, and drum voices.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    DrumStepCell, DrumStepState, Lexer, MAX_DRUM_PATTERN_STEPS, SurgicalEditResult,
    apply_surgical_replacement, extract_drum_patterns, format_clean_number,
};
use crate::types::{Token, TokenType};

const DEFAULT_STEPS_PER_BAR: usize = 16;
const MIN_STEPS_PER_BAR: usize = 4;
const MAX_STEPS_PER_BAR: usize = 64;
const SIXTEENTHS_PER_WHOLE_NOTE: f64 = 16.0;

#[derive(Debug, Clone, Copy)]
struct BracketStepSpan {
    start_byte: usize,
    end_byte: usize,
    step_count: usize,
}

#[must_use]
fn detect_steps_per_bar(source: &str) -> usize {
    for line in source.lines() {
        let trimmed = line.trim_start();
        let rest = match trimmed
            .strip_prefix("meter:")
            .or_else(|| trimmed.strip_prefix("meter "))
        {
            Some(r) => r.split("//").next().map_or("", str::trim),
            None => continue,
        };
        let first_tok = rest.split_whitespace().next().unwrap_or("");
        if let Some((num_s, den_s)) = first_tok.split_once('/')
            && let (Ok(num), Ok(den)) = (num_s.trim().parse::<u32>(), den_s.trim().parse::<u32>())
            && num >= 1
            && den >= 1
        {
            let steps =
                (SIXTEENTHS_PER_WHOLE_NOTE * f64::from(num) / f64::from(den)).round() as usize;
            return steps.clamp(MIN_STEPS_PER_BAR, MAX_STEPS_PER_BAR);
        }
    }
    DEFAULT_STEPS_PER_BAR
}

#[must_use]
fn consume_balanced_group(
    tokens: &[Token],
    mut idx: usize,
    open: TokenType,
    close: TokenType,
) -> usize {
    let mut depth = 1usize;
    idx += 1;
    while idx < tokens.len() && depth > 0 {
        if tokens[idx].token_type == open {
            depth += 1;
        } else if tokens[idx].token_type == close {
            depth -= 1;
        }
        idx += 1;
    }
    idx
}

#[must_use]
fn consume_step_question_modifier(tokens: &[Token], idx: usize) -> usize {
    let mut next = idx + 1;
    if tokens
        .get(next)
        .is_some_and(|t| t.token_type == TokenType::Exclamation)
    {
        next += 1;
    }
    if let Some(arg) = tokens.get(next) {
        if arg.token_type == TokenType::Number {
            next += 1;
            if tokens
                .get(next)
                .is_some_and(|t| t.token_type == TokenType::Percent)
            {
                next += 1;
            } else if tokens
                .get(next)
                .is_some_and(|t| t.token_type == TokenType::Slash)
                && tokens
                    .get(next + 1)
                    .is_some_and(|t| t.token_type == TokenType::Number)
            {
                next += 2;
            }
        } else if arg.token_type == TokenType::Ident {
            next += 1;
        }
    }
    next
}

#[must_use]
fn scan_drum_bracket_step_spans(
    source: &str,
    call_start: usize,
    call_end: usize,
) -> Option<Vec<BracketStepSpan>> {
    let slice = source.get(call_start..call_end)?;
    let open_rel = slice.find('[')?;
    let close_rel = slice.rfind(']')?;
    if close_rel <= open_rel {
        return None;
    }
    let abs_inner_start = call_start + open_rel + 1;
    let inner_src = source.get(abs_inner_start..call_start + close_rel)?;
    let tokens = match Lexer::new(inner_src).tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Failed tokenizing drum bracket body for surgical step edit");
            return None;
        }
    };
    let has_legacy_dot_rest = tokens.iter().any(|t| t.token_type == TokenType::Dot);
    let has_rich_syntax = tokens.iter().any(|t| {
        matches!(
            t.token_type,
            TokenType::BarLine | TokenType::PipeChar | TokenType::LParen | TokenType::Question
        )
    });
    if has_legacy_dot_rest && !has_rich_syntax {
        return None;
    }
    let mut spans = Vec::new();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let tok = &tokens[idx];
        if tok.token_type == TokenType::Eof {
            break;
        }
        if matches!(
            tok.token_type,
            TokenType::Comma | TokenType::BarLine | TokenType::PipeChar
        ) {
            idx += 1;
            continue;
        }
        let step_start = abs_inner_start + tok.start.offset;
        let mut step_count = 1usize;
        let mut cur = if tok.token_type == TokenType::LBracket {
            consume_balanced_group(&tokens, idx, TokenType::LBracket, TokenType::RBracket)
        } else {
            if tok.token_type == TokenType::Ident {
                let v = tok.value.as_str();
                if v.starts_with('_') && v.len() > 1 && v[1..].chars().all(|c| c.is_ascii_digit()) {
                    step_count = match v[1..].parse::<usize>() {
                        Ok(n) => n.clamp(1, 32),
                        Err(err) => {
                            tracing::debug!(token = v, error = %err, "Invalid multi-rest count");
                            1
                        }
                    };
                } else if v.len() > 1
                    && v.chars()
                        .all(|c| matches!(c, 'x' | 'X' | 'o' | 'O' | '.' | '_' | '~' | '-'))
                {
                    // Compact glyph run like `x_x_` — fall back to structured re-emission.
                    return None;
                }
            }
            // Reject Euclidean `ident(k, n)` (e.g. `x(3, 8)`, `kick(5, 8)`) from single-step
            // patching so it expands cleanly.
            if tok.token_type == TokenType::Ident
                && tokens
                    .get(idx + 1)
                    .is_some_and(|t| t.token_type == TokenType::LParen)
                && tokens
                    .get(idx + 2)
                    .is_some_and(|t| t.token_type == TokenType::Number)
                && tokens
                    .get(idx + 3)
                    .is_some_and(|t| t.token_type == TokenType::Comma)
            {
                return None;
            }
            idx + 1
        };
        while cur < tokens.len() {
            match tokens[cur].token_type {
                TokenType::Colon => {
                    if let Some((next_cur, repeat_steps)) =
                        super::step_tokens::parse_colon_repeat_steps(&tokens, cur)
                    {
                        step_count = repeat_steps;
                        cur = next_cur;
                    } else {
                        break;
                    }
                }
                TokenType::Star => {
                    if tokens
                        .get(cur + 1)
                        .is_some_and(|t| t.token_type == TokenType::Number)
                    {
                        cur += 2;
                    } else {
                        break;
                    }
                }
                TokenType::At => {
                    if tokens
                        .get(cur + 1)
                        .is_some_and(|t| t.token_type == TokenType::Number)
                    {
                        cur += 2;
                        if tokens
                            .get(cur)
                            .is_some_and(|t| t.token_type == TokenType::Percent)
                        {
                            cur += 1;
                        }
                    } else {
                        break;
                    }
                }
                TokenType::Question => {
                    cur = consume_step_question_modifier(&tokens, cur);
                }
                TokenType::LParen => {
                    cur =
                        consume_balanced_group(&tokens, cur, TokenType::LParen, TokenType::RParen);
                }
                _ => break,
            }
        }
        let step_end = abs_inner_start + tokens[cur - 1].end.offset;
        spans.push(BracketStepSpan {
            start_byte: step_start,
            end_byte: step_end,
            step_count,
        });
        idx = cur;
    }
    (!spans.is_empty()).then_some(spans)
}

#[must_use]
fn extract_preserved_step_suffixes(raw_step: &str, preserve_cond: bool) -> String {
    let mut suffix = String::new();
    if preserve_cond && let Some(q_pos) = raw_step.find('?') {
        let tail = &raw_step[q_pos + 1..];
        let cond_end = tail.find(['(', '@', '*', ':']).unwrap_or(tail.len());
        let cond_tok = tail[..cond_end].trim();
        let is_plain_num = !cond_tok.is_empty()
            && cond_tok
                .trim_end_matches('%')
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.');
        if !cond_tok.is_empty() && !is_plain_num {
            suffix.push('?');
            suffix.push_str(cond_tok);
        }
    }
    if let Some(lp) = raw_step.find('(')
        && let Some(rp) = raw_step.rfind(')')
        && rp > lp
    {
        suffix.push_str(&raw_step[lp..=rp]);
    }
    suffix
}

fn try_surgical_drum_step_edit(
    source: &str,
    call_start: usize,
    call_end: usize,
    is_bare: bool,
    step_index: usize,
    cell: &DrumStepCell,
) -> Option<Result<SurgicalEditResult, String>> {
    let call_slice = source.get(call_start..call_end)?;
    let open_rel = call_slice.find('[')?;
    let close_rel = call_slice.rfind(']')?;
    if close_rel <= open_rel {
        return None;
    }
    // If bare pattern has a trailing `* N` repeat (e.g. `[x _ _ _] * 4`), expand via structured
    // re-emission so editing a single step does not duplicate across all repeats.
    if is_bare && !call_slice[close_rel + 1..].trim().is_empty() {
        return None;
    }
    let spans = scan_drum_bracket_step_spans(source, call_start, call_end)?;
    let mut cursor = 0usize;
    for sp in spans {
        if step_index >= cursor && step_index < cursor + sp.step_count {
            let raw_existing = source.get(sp.start_byte..sp.end_byte)?;
            let mut formatted = format_single_drum_cell(cell);
            if cell.state != DrumStepState::Off && sp.step_count == 1 {
                let preserve_cond = (cell.probability - 1.0).abs() <= 0.01;
                formatted.push_str(&extract_preserved_step_suffixes(
                    raw_existing,
                    preserve_cond,
                ));
            }
            let step_replacement = if sp.step_count == 1 {
                formatted
            } else {
                let local_idx = step_index - cursor;
                let trimmed_existing = raw_existing.trim_start();
                let base_is_rest = trimmed_existing.starts_with(['_', '.', '~'])
                    || trimmed_existing.starts_with("rest");
                let leading_head = if !base_is_rest && local_idx > 0 {
                    Some(
                        trimmed_existing
                            .split(':')
                            .next()
                            .unwrap_or("_")
                            .trim()
                            .to_string(),
                    )
                } else {
                    None
                };
                let mut expanded = Vec::with_capacity(sp.step_count);
                for k in 0..sp.step_count {
                    if k == local_idx {
                        expanded.push(formatted.clone());
                    } else if k == 0
                        && let Some(ref head) = leading_head
                    {
                        expanded.push(head.clone());
                    } else {
                        expanded.push("_".to_string());
                    }
                }
                expanded.join(" ")
            };
            if is_bare {
                return Some(apply_surgical_replacement(
                    source,
                    sp.start_byte,
                    sp.end_byte,
                    step_replacement,
                ));
            }
            // Upgrade legacy `.step([...])` / `.play([...])` calls to canonical bare ` [...]`
            // while preserving every other step and modifier inside the bracket verbatim.
            let bracket_start = call_start + open_rel;
            let bracket_end = call_start + close_rel + 1;
            let rel_start = sp.start_byte.checked_sub(bracket_start)?;
            let rel_end = sp.end_byte.checked_sub(bracket_start)?;
            let mut upgraded_bracket = source.get(bracket_start..bracket_end)?.to_string();
            upgraded_bracket.replace_range(rel_start..rel_end, &step_replacement);
            return Some(apply_surgical_replacement(
                source,
                call_start,
                call_end,
                format!(" {upgraded_bracket}"),
            ));
        }
        cursor += sp.step_count;
    }
    None
}

fn format_single_drum_cell(cell: &DrumStepCell) -> String {
    if cell.state == DrumStepState::Off {
        return "_".to_string();
    }
    let (base_glyph, default_vel) = match cell.state {
        DrumStepState::Off => ("_", 0.0f32),
        DrumStepState::Hit | DrumStepState::Roll2 | DrumStepState::Roll4 => ("x", 0.8f32),
        DrumStepState::Accent => ("X", 1.0f32),
        DrumStepState::Ghost => ("o", 0.35f32),
    };
    let mut item = base_glyph.to_string();
    if (cell.velocity - default_vel).abs() > 0.02 && cell.velocity > 0.0 {
        item.push('@');
        item.push_str(&format_clean_number(f64::from(
            cell.velocity.clamp(0.01, 1.0),
        )));
    }
    let sub = if cell.subdivision > 1 {
        cell.subdivision
    } else if cell.state == DrumStepState::Roll2 {
        2
    } else if cell.state == DrumStepState::Roll4 {
        4
    } else {
        1
    };
    if sub > 1 {
        item.push('*');
        item.push_str(&sub.to_string());
    }
    if (cell.probability - 1.0).abs() > 0.01 {
        item.push('?');
        item.push_str(&format_clean_number(f64::from(
            cell.probability.clamp(0.0, 1.0),
        )));
    }
    if cell.is_flam {
        format!("[o@0.4 {item}]")
    } else {
        item
    }
}

fn format_drum_step_call_with_meter(
    cells: &[DrumStepCell],
    is_bare: bool,
    steps_per_bar: usize,
) -> String {
    let bar_steps = steps_per_bar.max(MIN_STEPS_PER_BAR);
    let glyphs: Vec<String> = cells.iter().map(format_single_drum_cell).collect();
    let use_bar_lines = glyphs.len() > bar_steps && glyphs.len().is_multiple_of(bar_steps);
    let mut joined = String::new();
    for (i, glyph) in glyphs.iter().enumerate() {
        if i > 0 {
            if use_bar_lines && i % bar_steps == 0 {
                joined.push_str("\n         | ");
            } else {
                joined.push_str(if i % 4 == 0 { "  " } else { " " });
            }
        }
        joined.push_str(glyph);
    }
    if is_bare {
        format!("[{joined}]")
    } else {
        format!(" [{joined}]")
    }
}

fn format_drum_step_call(cells: &[DrumStepCell], is_bare: bool) -> String {
    format_drum_step_call_with_meter(cells, is_bare, DEFAULT_STEPS_PER_BAR)
}

/// Surgically updates a single step cell in a drum pattern with full control over state, velocity, probability, and subdivision.
///
/// # Errors
/// Returns an error if the pattern or step index is out of bounds.
pub fn update_drum_step_cell(
    source: &str,
    pattern_index: usize,
    step_index: usize,
    state: DrumStepState,
    velocity: f32,
    probability: f32,
    subdivision: u8,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let mut patterns = extract_drum_patterns(source, &tokens);
    let patterns_len = patterns.len();
    let pat = patterns.get_mut(pattern_index).ok_or_else(|| {
        format!("Drum pattern index {pattern_index} out of bounds (len {patterns_len})")
    })?;
    if step_index >= MAX_DRUM_PATTERN_STEPS {
        return Err(format!(
            "Drum step_index {step_index} exceeds maximum {MAX_DRUM_PATTERN_STEPS}"
        ));
    }
    while pat.cells.len() <= step_index {
        let idx = pat.cells.len();
        pat.cells.push(DrumStepCell {
            step_index: idx,
            state: DrumStepState::Off,
            velocity: 0.0,
            subdivision: 1,
            probability: 1.0,
            is_flam: false,
        });
    }
    pat.cells[step_index].state = state;
    pat.cells[step_index].velocity = if state == DrumStepState::Off {
        0.0
    } else {
        velocity.clamp(0.01, 1.0)
    };
    if state == DrumStepState::Off {
        pat.cells[step_index].is_flam = false;
    }
    pat.cells[step_index].probability = probability.clamp(0.0, 1.0);
    pat.cells[step_index].subdivision = subdivision.clamp(1, 8);
    if let Some(res) = try_surgical_drum_step_edit(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        pat.method_name == "bare",
        step_index,
        &pat.cells[step_index],
    ) {
        return res;
    }
    let steps_per_bar = detect_steps_per_bar(source);
    let replacement =
        format_drum_step_call_with_meter(&pat.cells, pat.method_name == "bare", steps_per_bar);
    apply_surgical_replacement(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        replacement,
    )
}

/// Surgically toggles or sets a grace-note flam (`[o@0.4 <hit>]`) on a drum step cell.
///
/// # Errors
/// Returns an error if the pattern or step index is out of bounds.
pub fn set_drum_step_flam(
    source: &str,
    pattern_index: usize,
    step_index: usize,
    is_flam: bool,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let mut patterns = extract_drum_patterns(source, &tokens);
    let patterns_len = patterns.len();
    let pat = patterns.get_mut(pattern_index).ok_or_else(|| {
        format!("Drum pattern index {pattern_index} out of bounds (len {patterns_len})")
    })?;
    if step_index >= MAX_DRUM_PATTERN_STEPS {
        return Err(format!(
            "Drum step_index {step_index} exceeds maximum {MAX_DRUM_PATTERN_STEPS}"
        ));
    }
    while pat.cells.len() <= step_index {
        let idx = pat.cells.len();
        pat.cells.push(DrumStepCell {
            step_index: idx,
            state: DrumStepState::Off,
            velocity: 0.0,
            subdivision: 1,
            probability: 1.0,
            is_flam: false,
        });
    }
    if is_flam && pat.cells[step_index].state == DrumStepState::Off {
        pat.cells[step_index].state = DrumStepState::Hit;
        pat.cells[step_index].velocity = 0.8;
    }
    pat.cells[step_index].is_flam = is_flam;
    if let Some(res) = try_surgical_drum_step_edit(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        pat.method_name == "bare",
        step_index,
        &pat.cells[step_index],
    ) {
        return res;
    }
    let steps_per_bar = detect_steps_per_bar(source);
    let replacement =
        format_drum_step_call_with_meter(&pat.cells, pat.method_name == "bare", steps_per_bar);
    apply_surgical_replacement(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        replacement,
    )
}

/// Resizes a drum pattern to `bars` bars (`1..=8`), preserving existing steps and padding
/// new bars with canonical `_` rests respecting the active meter.
///
/// # Errors
/// Returns an error if `bars` is outside `1..=8` or `pattern_index` is out of bounds.
pub fn set_drum_pattern_bars(
    source: &str,
    pattern_index: usize,
    bars: usize,
) -> Result<SurgicalEditResult, String> {
    if !(1..=8).contains(&bars) {
        return Err(format!("Drum pattern bar count ({bars}) must be in 1..=8"));
    }
    let steps_per_bar = detect_steps_per_bar(source);
    let target_steps = (bars * steps_per_bar).min(MAX_DRUM_PATTERN_STEPS);
    let tokens = Lexer::new(source).tokenize()?;
    let mut patterns = extract_drum_patterns(source, &tokens);
    let patterns_len = patterns.len();
    let pat = patterns.get_mut(pattern_index).ok_or_else(|| {
        format!("Drum pattern index {pattern_index} out of bounds (len {patterns_len})")
    })?;
    if pat.cells.len() > target_steps {
        pat.cells.truncate(target_steps);
    } else {
        while pat.cells.len() < target_steps {
            let idx = pat.cells.len();
            pat.cells.push(DrumStepCell {
                step_index: idx,
                state: DrumStepState::Off,
                velocity: 0.0,
                subdivision: 1,
                probability: 1.0,
                is_flam: false,
            });
        }
    }
    let replacement =
        format_drum_step_call_with_meter(&pat.cells, pat.method_name == "bare", steps_per_bar);
    apply_surgical_replacement(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        replacement,
    )
}

/// Surgically updates a single step cell in a drum pattern.
///
/// # Errors
/// Returns an error if the pattern or step index is out of bounds.
pub fn set_drum_step_cell(
    source: &str,
    pattern_index: usize,
    step_index: usize,
    state: DrumStepState,
    velocity: f32,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let patterns = extract_drum_patterns(source, &tokens);
    let ex = patterns
        .get(pattern_index)
        .and_then(|p| p.cells.get(step_index));
    let sub = match state {
        DrumStepState::Roll2 => 2,
        DrumStepState::Roll4 => 4,
        DrumStepState::Off => 1,
        _ => ex.map_or(1, |c| c.subdivision),
    };
    update_drum_step_cell(
        source,
        pattern_index,
        step_index,
        state,
        velocity,
        ex.map_or(1.0, |c| c.probability),
        sub,
    )
}

/// Surgically updates optional modifiers on a single step cell in a drum pattern.
///
/// # Errors
/// Returns an error if the pattern or step index is out of bounds.
pub fn set_drum_step_modifiers(
    source: &str,
    pattern_index: usize,
    step_index: usize,
    state: Option<DrumStepState>,
    velocity: Option<f32>,
    probability: Option<f32>,
    subdivision: Option<u8>,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let patterns = extract_drum_patterns(source, &tokens);
    let pat = patterns
        .get(pattern_index)
        .ok_or_else(|| format!("Drum pattern index {pattern_index} out of bounds"))?;
    let ex = pat.cells.get(step_index);
    update_drum_step_cell(
        source,
        pattern_index,
        step_index,
        state.unwrap_or_else(|| ex.map_or(DrumStepState::Hit, |c| c.state)),
        velocity.unwrap_or_else(|| ex.map_or(0.8, |c| c.velocity)),
        probability.unwrap_or_else(|| ex.map_or(1.0, |c| c.probability)),
        subdivision.unwrap_or_else(|| ex.map_or(1, |c| c.subdivision)),
    )
}

/// Optional field updates for a single drum step cell (`M39.8`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DrumStepModifierUpdate {
    pub state: Option<DrumStepState>,
    pub velocity: Option<f32>,
    pub probability: Option<f32>,
    pub subdivision: Option<u8>,
    pub is_flam: Option<bool>,
}

/// Surgically updates optional modifiers (including optional grace-note flam) on a single drum step cell.
///
/// # Errors
/// Returns an error if the pattern or step index is out of bounds.
pub fn set_drum_step_modifiers_with_flam(
    source: &str,
    pattern_index: usize,
    step_index: usize,
    update: DrumStepModifierUpdate,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let mut patterns = extract_drum_patterns(source, &tokens);
    let patterns_len = patterns.len();
    let pat = patterns.get_mut(pattern_index).ok_or_else(|| {
        format!("Drum pattern index {pattern_index} out of bounds (len {patterns_len})")
    })?;
    if step_index >= MAX_DRUM_PATTERN_STEPS {
        return Err(format!(
            "Drum step_index {step_index} exceeds maximum {MAX_DRUM_PATTERN_STEPS}"
        ));
    }
    while pat.cells.len() <= step_index {
        let idx = pat.cells.len();
        pat.cells.push(DrumStepCell {
            step_index: idx,
            state: DrumStepState::Off,
            velocity: 0.0,
            subdivision: 1,
            probability: 1.0,
            is_flam: false,
        });
    }
    let ex = pat.cells[step_index].clone();
    let mut next_state = update.state.unwrap_or(ex.state);
    let mut next_vel = update.velocity.unwrap_or(ex.velocity);
    let mut next_flam = update.is_flam.unwrap_or(ex.is_flam);
    if next_flam && next_state == DrumStepState::Off {
        next_state = DrumStepState::Hit;
        next_vel = 0.8;
    }
    if next_state == DrumStepState::Off {
        next_vel = 0.0;
        next_flam = false;
    }
    pat.cells[step_index] = DrumStepCell {
        step_index,
        state: next_state,
        velocity: if next_state == DrumStepState::Off {
            0.0
        } else {
            next_vel.clamp(0.01, 1.0)
        },
        subdivision: update.subdivision.unwrap_or(ex.subdivision).clamp(1, 8),
        probability: update.probability.unwrap_or(ex.probability).clamp(0.0, 1.0),
        is_flam: next_flam,
    };
    if let Some(res) = try_surgical_drum_step_edit(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        pat.method_name == "bare",
        step_index,
        &pat.cells[step_index],
    ) {
        return res;
    }
    let steps_per_bar = detect_steps_per_bar(source);
    let replacement =
        format_drum_step_call_with_meter(&pat.cells, pat.method_name == "bare", steps_per_bar);
    apply_surgical_replacement(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        replacement,
    )
}

/// Surgically rewrites a drum pattern call to `.euclid(hits, steps)` (or `[x(hits, steps)]` when bare).
///
/// # Errors
/// Returns an error if the pattern index or step count is out of bounds.
pub fn set_drum_euclidean(
    source: &str,
    pattern_index: usize,
    hits: usize,
    steps: usize,
) -> Result<SurgicalEditResult, String> {
    set_drum_euclidean_with_rotation(source, pattern_index, hits, steps, 0)
}

/// Surgically rewrites a drum pattern call with hits, steps, and rotation in place.
///
/// # Errors
/// Returns an error if the pattern index or step count is out of bounds.
pub fn set_drum_euclidean_with_rotation(
    source: &str,
    pattern_index: usize,
    hits: usize,
    steps: usize,
    rotation: usize,
) -> Result<SurgicalEditResult, String> {
    if steps == 0 || steps > 64 {
        return Err(format!("Euclidean steps ({steps}) must be in 1..=64"));
    }
    let clamped = hits.min(steps);
    let tokens = Lexer::new(source).tokenize()?;
    let patterns = extract_drum_patterns(source, &tokens);
    let pat = patterns
        .get(pattern_index)
        .ok_or_else(|| format!("Drum pattern index {pattern_index} out of bounds"))?;
    let rot = rotation % steps;
    let replacement = match (pat.method_name == "bare", rot > 0) {
        (true, true) => format!("[x({clamped}, {steps}, {rot})]"),
        (true, false) => format!("[x({clamped}, {steps})]"),
        (false, true) => format!(" [x({clamped}, {steps}, {rot})]"),
        (false, false) => format!(" [x({clamped}, {steps})]"),
    };
    apply_surgical_replacement(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        replacement,
    )
}

/// Surgically expands an existing Euclidean rhythm call into an explicit step array.
///
/// # Errors
/// Returns an error if the pattern index is out of bounds.
pub fn convert_drum_euclidean_to_steps(
    source: &str,
    pattern_index: usize,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let patterns = extract_drum_patterns(source, &tokens);
    let pat = patterns
        .get(pattern_index)
        .ok_or_else(|| format!("Drum pattern index {pattern_index} out of bounds"))?;
    let replacement = format_drum_step_call(&pat.cells, pat.method_name == "bare");
    apply_surgical_replacement(
        source,
        pat.call_span.start_byte,
        pat.call_span.end_byte,
        replacement,
    )
}

/// Resolves a drum voice identifier (e.g. `"clap"`, `"rim"`, `"hat_o"`, `"tom"`) to its
/// canonical `SPEC.md` `Drum(#tag)` variant tag.
#[must_use]
pub fn canonical_drum_voice_tag(voice_name: &str) -> &'static str {
    let lower = voice_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "kick" | "bd" | "bassdrum" => "#kick",
        "snare" | "sd" => "#snare",
        "clap" | "cp" => "#clap",
        "rim" | "rimshot" => "#rim",
        "tom" | "tom_lo" | "tom_mid" | "tom_hi" => "#tom",
        "cowbell" | "cb" => "#cowbell",
        "crash" => "#crash",
        "ride" => "#ride",
        "hat_open" | "open_hat" | "oh" | "hat_o" => "#hat_open",
        "hat_closed" | "closed_hat" | "ch" | "hat_c" | "hats" | "hat" | "hihat" => "#hat_closed",
        "shaker" => "#shaker",
        "clave" => "#clave",
        "conga_hi" => "#conga_hi",
        "conga_lo" => "#conga_lo",
        "conga" => "#conga",
        "bongo_hi" => "#bongo_hi",
        "bongo_lo" => "#bongo_lo",
        "bongo" => "#bongo",
        "perc" | "percussion" => "#perc",
        _ if lower.contains("snare") => "#snare",
        _ if lower.contains("clap") => "#clap",
        _ if lower.contains("rim") => "#rim",
        _ if lower.contains("tom") => "#tom",
        _ if lower.contains("cowbell") => "#cowbell",
        _ if lower.contains("crash") => "#crash",
        _ if lower.contains("ride") => "#ride",
        _ if lower.contains("open") && lower.contains("hat") => "#hat_open",
        _ if lower.contains("hat") => "#hat_closed",
        _ if lower.contains("shaker") => "#shaker",
        _ if lower.contains("clave") => "#clave",
        _ if lower.contains("conga") => "#conga",
        _ if lower.contains("bongo") => "#bongo",
        _ if lower.contains("kick") => "#kick",
        _ => "#perc",
    }
}

fn voice_is_declared_in_source(source: &str, voice_name: &str) -> bool {
    let lens = crate::lens::extract_document_lens(source);
    if lens
        .instruments
        .iter()
        .any(|inst| inst.instrument_id.eq_ignore_ascii_case(voice_name))
    {
        return true;
    }
    source.lines().any(|line| {
        let trimmed = line.trim_start();
        let stripped = trimmed.strip_prefix("let ").unwrap_or(trimmed).trim_start();
        stripped.split_once('=').is_some_and(|(lhs, rhs)| {
            !rhs.starts_with('=') && lhs.trim().eq_ignore_ascii_case(voice_name)
        })
    })
}

fn insert_drum_declaration_and_mix_row(source: &str, voice_name: &str) -> String {
    if voice_is_declared_in_source(source, voice_name) {
        return source.to_string();
    }
    let tag = canonical_drum_voice_tag(voice_name);
    let decl_line = format!("{voice_name} = Drum({tag})");
    let mut lines: Vec<String> = source.lines().map(ToString::to_string).collect();
    let insert_idx =
        crate::lens::mix::TopLevelScanState::find_top_level_decl_insert_line(&lines, true);
    lines.insert(insert_idx, decl_line);
    let mut working = lines.join("\n");
    if source.ends_with('\n') || !working.ends_with('\n') {
        working.push('\n');
    }
    if crate::lens::mix::find_mix_block_span(&working).is_some() {
        let already_in_mix =
            crate::lens::mix::get_mix_block_rows(&working).is_some_and(|(rows, _)| {
                rows.iter()
                    .any(|r| r.target.eq_ignore_ascii_case(voice_name))
            });
        if !already_in_mix {
            match crate::lens::mix::update_mix_row(
                &working,
                voice_name,
                &crate::lens::mix::TrackMixMutation::volume(0.0),
            ) {
                Ok(with_mix) => working = with_mix,
                Err(err) => {
                    tracing::warn!(
                        voice = voice_name,
                        error = %err,
                        "Failed to insert mix row for newly added drum voice"
                    );
                }
            }
        }
    }
    working
}

/// Adds a new drum voice row to a section or document.
///
/// Automatically declares `<voice_name> = Drum(#<tag>)` (and adds `<voice_name> 0db`
/// to `mix { }` when present) if the voice is not yet declared.
///
/// # Errors
/// Returns an error string if `voice_name` is invalid or empty.
pub fn add_drum_voice(
    source: &str,
    section_name: Option<&str>,
    voice_name: &str,
) -> Result<SurgicalEditResult, String> {
    let trimmed_voice = voice_name.trim();
    if trimmed_voice.is_empty() {
        return Err("Drum voice name cannot be empty".to_string());
    }
    let prepared = insert_drum_declaration_and_mix_row(source, trimmed_voice);
    let tokens = Lexer::new(&prepared).tokenize()?;
    let default_pattern = format!("    {trimmed_voice} [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n");
    let was_canonical = crate::formatter::tona_fmt(source) == source;
    if let Some(target_sec) = section_name {
        let clean_target = target_sec.trim().trim_start_matches('#');
        if !clean_target.is_empty() {
            let (sections, _) =
                super::super::arrangement_and_fx::extract_sections_and_routing(&prepared, &tokens);
            if let Some(sec) = sections.iter().find(|s| {
                s.name
                    .trim_start_matches('#')
                    .eq_ignore_ascii_case(clean_target)
            }) && sec.statement_span.end_byte <= prepared.len()
                && sec.statement_span.start_byte < sec.statement_span.end_byte
                && let Some(sec_slice) =
                    prepared.get(sec.statement_span.start_byte..sec.statement_span.end_byte)
                && let Some(rel_rbrace) = sec_slice.rfind('}')
            {
                let pos = sec.statement_span.start_byte + rel_rbrace;
                let prefix_nl = if pos > 0 && prepared.as_bytes()[pos - 1] != b'\n' {
                    "\n"
                } else {
                    ""
                };
                let edit = apply_surgical_replacement(
                    &prepared,
                    pos,
                    pos,
                    format!("{prefix_nl}{default_pattern}"),
                )?;
                let final_src = if was_canonical {
                    crate::formatter::tona_fmt(&edit.new_source)
                } else {
                    edit.new_source
                };
                return apply_surgical_replacement(source, 0, source.len(), final_src);
            }
        }
    }
    let prefix = if prepared.ends_with('\n') { "" } else { "\n" };
    let append_text = format!("{prefix}{trimmed_voice} [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n");
    let edit = apply_surgical_replacement(&prepared, prepared.len(), prepared.len(), append_text)?;
    let final_src = if was_canonical {
        crate::formatter::tona_fmt(&edit.new_source)
    } else {
        edit.new_source
    };
    apply_surgical_replacement(source, 0, source.len(), final_src)
}
