//! Pattern and step formatting for `Tona` (SPEC.md §18 Rule 3).
//!
//! Formatting rules:
//! - 1 space between steps, 2 spaces between beat groups (4 steps).
//! - 16 steps per line for multiline patterns; continuation lines align under opening step.
//! - Rests are always `_` (never `.`).
//! - Preserves 2 spaces between beat groups / multi-bar chords.

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Debug, Clone)]
pub(crate) struct PatternToken {
    pub(crate) text: String,
    pub(crate) preceding_double_space: bool,
}

/// Default steps per bar on the formatter's 16th-note line grid in 4/4 (SPEC §5.3).
const STEPS_PER_BAR: usize = 16;
/// Default grid denominator (16th notes).
const DEFAULT_GRID_DENOM: u32 = 16;
/// Default time signature `(4, 4)`.
const DEFAULT_METER: (u32, u32) = (4, 4);
/// Sigil that introduces a step length (`C3:4`, `_:12`, `Fm9:2bars`; SPEC §5.2).
const STEP_LENGTH_SIGIL: char = ':';
/// Steps per beat group, separated by two spaces (SPEC §18.3).
pub(crate) const STEPS_PER_BEAT: usize = 4;

/// Cross-line layout state of an open multi-line `[...]` pattern (SPEC §18.3).
#[derive(Debug, Clone, Copy)]
pub struct PatternLayoutState {
    /// Open `[` nesting depth carried to the next source line.
    pub bracket_depth: usize,
    /// Active time signature `(numerator, denominator)` from top-level or section `meter:`.
    meter: (u32, u32),
    /// Exact bar-wrap step threshold for the currently open pattern, or `None` when irrational.
    active_steps_per_bar: Option<usize>,
    /// Plain steps since the last bar line of the open pattern, or `None` once a step with an
    /// explicit length (`:dur`, inline Euclidean, parameter lock) makes the bar position unknown.
    steps_since_bar: Option<usize>,
}

impl Default for PatternLayoutState {
    fn default() -> Self {
        Self {
            bracket_depth: 0,
            meter: DEFAULT_METER,
            active_steps_per_bar: Some(STEPS_PER_BAR),
            steps_since_bar: Some(0),
        }
    }
}

impl PatternLayoutState {
    /// Resets any open pattern while retaining the active time signature.
    pub fn reset(&mut self) {
        self.bracket_depth = 0;
        self.active_steps_per_bar = compute_wrap_steps_per_bar(self.meter, None);
        self.steps_since_bar = self.active_steps_per_bar.map(|_| 0);
    }

    /// Updates the active time signature `(numerator, denominator)` (`meter: 3/4`, `meter: 7/8`).
    pub fn set_meter(&mut self, num: u32, den: u32) {
        if num >= 1 && den >= 1 {
            self.meter = (num, den);
            if self.bracket_depth == 0 {
                self.active_steps_per_bar = compute_wrap_steps_per_bar(self.meter, None);
            }
        }
    }

    fn begin_pattern(&mut self, grid_suffix: Option<(u32, bool)>) {
        self.bracket_depth = 1;
        self.active_steps_per_bar = compute_wrap_steps_per_bar(self.meter, grid_suffix);
        self.steps_since_bar = self.active_steps_per_bar.map(|_| 0);
    }
}

fn parse_u32_checked(text: &str) -> Option<u32> {
    match text.parse::<u32>() {
        Ok(val) => Some(val),
        Err(err) => {
            tracing::trace!(token = text, error = %err, "Ignoring non-u32 pattern grid/meter token");
            None
        }
    }
}

/// Parses a `meter: N/D` setting from a top-level line or a `#section ..., meter: N/D {` header.
#[must_use]
pub fn extract_meter_from_line(code_trimmed: &str) -> Option<(u32, u32)> {
    let idx = code_trimmed.find("meter:")?;
    if idx > 0 {
        let prev = code_trimmed.as_bytes()[idx - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return None;
        }
    }
    let after = code_trimmed[idx + "meter:".len()..].trim_start();
    let token_end = after
        .find(|c: char| !(c.is_ascii_digit() || c == '/'))
        .unwrap_or(after.len());
    let (n_str, d_str) = after[..token_end].split_once('/')?;
    let num = parse_u32_checked(n_str)?;
    let den = parse_u32_checked(d_str)?;
    (num >= 1 && den >= 1).then_some((num, den))
}

/// Parses a trailing pattern grid division suffix (`/...` immediately after `]`, e.g. `/8`, `/32`, `/8t`).
#[must_use]
pub fn parse_grid_suffix_after_rbracket(tail: &str) -> Option<(u32, bool)> {
    let trimmed = tail.trim_start();
    let after_slash = trimmed.strip_prefix('/')?.trim_start();
    let digits_len = after_slash.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    let after_digits = &after_slash[digits_len..];
    // Reject decimal divisors like `/0.5` — those are numeric beat ratios, not grid suffixes.
    if after_digits.starts_with('.') {
        return None;
    }
    let denom = parse_u32_checked(&after_slash[..digits_len])?;
    if denom == 0 {
        return None;
    }
    let (is_triplet, rest) = if let Some(r) = after_digits.strip_prefix("triplet") {
        (true, r)
    } else if let Some(r) = after_digits
        .strip_prefix('t')
        .or_else(|| after_digits.strip_prefix('T'))
    {
        (true, r)
    } else {
        (false, after_digits)
    };
    if rest
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    Some((denom, is_triplet))
}

/// Scans `following_lines` to locate the grid division suffix attached to the closing `]` of a
/// multi-line pattern opened at `initial_depth`.
#[must_use]
pub fn peek_multiline_grid_suffix(
    following_lines: &[&str],
    mut depth: usize,
) -> Option<(u32, bool)> {
    for line in following_lines {
        if let Some(close_idx) = find_closing_bracket_at_depth(line, 0, &mut depth) {
            return parse_grid_suffix_after_rbracket(&line[close_idx + 1..]);
        }
    }
    None
}

#[must_use]
fn compute_wrap_steps_per_bar(
    meter: (u32, u32),
    grid_suffix: Option<(u32, bool)>,
) -> Option<usize> {
    let (num, den) = (u64::from(meter.0), u64::from(meter.1));
    if num == 0 || den == 0 {
        return None;
    }
    let (grid_denom, is_triplet) = grid_suffix.unwrap_or((DEFAULT_GRID_DENOM, false));
    let g = u64::from(grid_denom);
    let (numer, denom) = if is_triplet {
        (3 * g * num, 2 * den)
    } else {
        (g * num, den)
    };
    if !numer.is_multiple_of(denom) {
        return None;
    }
    let exact_bar_steps = match usize::try_from(numer / denom) {
        Ok(steps) if steps >= 1 => steps,
        _ => return None,
    };
    // Preserve compact multi-bar single lines on coarse binary grids (`/8`, `/4`, `/2`, `/1`) in
    // 4/4 where 16 steps is an exact whole-bar multiple (`2, 4, 8, 16` bars, zero BarLineMisplaced).
    if !is_triplet && meter == DEFAULT_METER && STEPS_PER_BAR.is_multiple_of(exact_bar_steps) {
        Some(STEPS_PER_BAR)
    } else {
        Some(exact_bar_steps)
    }
}

/// Formats step patterns `[...]` in the given code string.
#[must_use]
pub fn format_patterns(code: &str) -> String {
    let mut state = PatternLayoutState::default();
    format_patterns_with_depth(code, &mut state)
}

/// Formats step patterns `[...]` on a single line while tracking the open pattern's bracket depth,
/// meter, and bar position across lines.
pub fn format_patterns_with_depth(code: &str, state: &mut PatternLayoutState) -> String {
    format_patterns_with_lookahead(code, &[], state)
}

/// Formats step patterns `[...]` on `code`, peeking into `following_lines` when a multi-line `[`
/// opens so a trailing `]/32` or `]/8t` suffix governs line wrapping from line 1.
pub fn format_patterns_with_lookahead(
    code: &str,
    following_lines: &[&str],
    state: &mut PatternLayoutState,
) -> String {
    let mut out = String::with_capacity(code.len() + 16);
    let mut i = 0;
    let bytes = code.as_bytes();

    if state.bracket_depth > 0 {
        if let Some(close_idx) = find_closing_bracket_at_depth(code, 0, &mut state.bracket_depth) {
            let inner = &code[..close_idx];
            out.push_str(&format_pattern_line_segment(inner, state, true));
            out.push(']');
            i = close_idx + 1;
        } else {
            return format_pattern_line_segment(code, state, true);
        }
    }

    while i < bytes.len() {
        if bytes[i] == b'"' {
            // String literal
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' && !crate::formatter::is_escaped_quote(bytes, i) {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push_str(&code[start..i]);
            continue;
        }

        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            // Comment to end of line
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push_str(&code[start..i]);
            continue;
        }

        if bytes[i] == b'[' {
            let is_postfix_index_or_slice = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric()
                    || matches!(bytes[i - 1], b'_' | b')' | b']'));
            if is_postfix_index_or_slice {
                let mut idx_depth = 1usize;
                if let Some(rbracket_idx) =
                    find_closing_bracket_at_depth(code, i + 1, &mut idx_depth)
                {
                    out.push_str(&code[i..=rbracket_idx]);
                    i = rbracket_idx + 1;
                    continue;
                }
            }
            let mut probe_depth = 1usize;
            if let Some(rbracket_idx) = find_closing_bracket_at_depth(code, i + 1, &mut probe_depth)
            {
                let suffix = parse_grid_suffix_after_rbracket(&code[rbracket_idx + 1..]);
                state.begin_pattern(suffix);
                state.bracket_depth = 0;
                let inner = &code[i + 1..rbracket_idx];
                let formatted_pattern = format_pattern_line_segment(inner, state, false);
                out.push('[');
                out.push_str(&formatted_pattern);
                out.push(']');
                i = rbracket_idx + 1;
                continue;
            }
            let suffix = peek_multiline_grid_suffix(following_lines, probe_depth);
            state.begin_pattern(suffix);
            state.bracket_depth = probe_depth;
            let inner = &code[i + 1..];
            let formatted_pattern = format_pattern_line_segment(inner, state, false);
            out.push('[');
            out.push_str(&formatted_pattern);
            return out;
        }

        if let Some(ch) = code[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

fn find_closing_bracket_at_depth(code: &str, start_idx: usize, depth: &mut usize) -> Option<usize> {
    let mut in_string = false;
    let bytes = code.as_bytes();
    for (j, &b) in bytes.iter().enumerate().skip(start_idx) {
        if b == b'"' && !crate::formatter::is_escaped_quote(bytes, j) {
            in_string = !in_string;
        } else if !in_string {
            if b == b'/' && j + 1 < bytes.len() && bytes[j + 1] == b'/' {
                break;
            }
            if b == b'[' {
                *depth += 1;
            } else if b == b']' {
                *depth = depth.saturating_sub(1);
                if *depth == 0 {
                    return Some(j);
                }
            }
        }
    }
    None
}

fn format_pattern_line_segment(
    inner: &str,
    state: &mut PatternLayoutState,
    is_continuation: bool,
) -> String {
    let (tokens, has_any_double_space) = tokenize_pattern_inner(inner);
    if tokens.is_empty() {
        return String::new();
    }
    render_tokens_line(&tokens, has_any_double_space, state, is_continuation)
}

/// True for a token whose length is not one plain grid step: an explicit `:dur`, an inline
/// Euclidean `x(k, n)` or a parameter-locked step (SPEC §5.2), a glued inline subdivision
/// `x[...]` (which parses as `x` followed by `[...]`), or an item of a legacy comma list
/// (Appendix B), all of which make the bar position unknown.
fn has_unknown_step_length(token: &str) -> bool {
    known_step_length(token).is_none()
}

/// Grid steps a token occupies when that is knowable from its text alone: `1` for a plain step
/// and `n` for a step with a unitless integer length (`_:12`, `~:7`, `C3:4@0.8`). Unit lengths
/// (`:1bar`), detached length suffixes (`[a b c] :4`), Euclidean steps, parameter locks, glued
/// subdivisions and comma-list items return `None` (see [`has_unknown_step_length`]).
pub(crate) fn known_step_length(token: &str) -> Option<usize> {
    if token.contains(['(', ','])
        || token.starts_with(STEP_LENGTH_SIGIL)
        || (!token.starts_with('[') && token.contains('['))
    {
        return None;
    }
    let Some((_, after_colon)) = token.split_once(STEP_LENGTH_SIGIL) else {
        return Some(1);
    };
    let digits_end = after_colon
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after_colon.len());
    let (digits, rest) = after_colon.split_at(digits_end);
    let is_unitless = rest.is_empty() || rest.starts_with(['@', '?', '*', '-', '^']);
    if digits.is_empty() || !is_unitless || rest.contains(STEP_LENGTH_SIGIL) {
        return None;
    }
    let mut value: usize = 0;
    for byte in digits.bytes() {
        value = value
            .checked_mul(10)?
            .checked_add(usize::from(byte - b'0'))?;
    }
    (value > 0).then_some(value)
}

fn render_tokens_line(
    tokens: &[PatternToken],
    has_any_double_space: bool,
    state: &mut PatternLayoutState,
    is_continuation: bool,
) -> String {
    let mut line = String::new();
    let has_quoted_string = tokens.iter().any(|t| t.text.starts_with('"'));
    let has_pipe = tokens.iter().any(|t| t.text == "|");
    let has_comma_token = tokens.iter().any(|t| t.text.ends_with(','));
    if has_comma_token {
        state.steps_since_bar = None;
    }
    let starts_with_pipe = tokens.first().is_some_and(|t| t.text == "|");
    let wrap_steps = state.active_steps_per_bar;
    // SPEC §18.3: a continuation line that begins on a bar boundary starts with `|`.
    let continues_on_bar_boundary = is_continuation
        && !starts_with_pipe
        && !has_quoted_string
        && wrap_steps.is_some_and(|spb| {
            state
                .steps_since_bar
                .is_some_and(|steps| steps > 0 && steps.is_multiple_of(spb))
        });
    if continues_on_bar_boundary {
        line.push_str("| ");
        state.steps_since_bar = Some(0);
    }
    let mut step_idx_in_bar = if is_continuation {
        match (state.steps_since_bar, wrap_steps) {
            (Some(steps), Some(spb)) => steps % spb,
            _ => 0,
        }
    } else {
        0
    };

    let can_auto_wrap_single_line = !is_continuation
        && state.bracket_depth == 0
        && !has_pipe
        && !has_quoted_string
        && !has_comma_token
        && tokens.iter().all(|t| !has_unknown_step_length(&t.text))
        && wrap_steps.is_some_and(|spb| {
            let total_steps: usize = tokens
                .iter()
                .filter_map(|t| known_step_length(&t.text))
                .sum();
            total_steps > spb
                && total_steps.is_multiple_of(spb)
                && tokens.iter().all(|t| known_step_length(&t.text) == Some(1))
        });

    for (idx, tok) in tokens.iter().enumerate() {
        let is_pipe = tok.text == "|";
        let prev_was_pipe = idx > 0 && tokens[idx - 1].text == "|";

        let wrapped_bar = state.steps_since_bar.is_some()
            && !has_quoted_string
            && !has_pipe
            && idx > 0
            && (is_continuation || state.bracket_depth > 0 || can_auto_wrap_single_line)
            && wrap_steps.is_some_and(|spb| step_idx_in_bar == spb);
        if wrapped_bar {
            line.push('\n');
            line.push('|');
            line.push(' ');
            step_idx_in_bar = 0;
            state.steps_since_bar = state.steps_since_bar.map(|_| 0);
        } else if idx > 0 {
            if is_pipe {
                line.push('\n');
            } else {
                // SPEC §18.3: two spaces between beats. While the bar position is known the beat
                // grid decides (so wrapped and re-wrapped bars space identically); otherwise the
                // author's double spaces (e.g. between multi-bar chords) are kept.
                let on_beat = step_idx_in_bar > 0 && step_idx_in_bar.is_multiple_of(STEPS_PER_BEAT);
                let use_double = if prev_was_pipe {
                    false
                } else if has_quoted_string {
                    tok.preceding_double_space
                } else if state.steps_since_bar.is_some()
                    || (!has_comma_token && !has_any_double_space)
                {
                    on_beat
                } else {
                    tok.preceding_double_space
                };
                if use_double {
                    line.push_str("  ");
                } else {
                    line.push(' ');
                }
            }
        }
        line.push_str(&tok.text);
        if is_pipe {
            step_idx_in_bar = 0;
            state.steps_since_bar = Some(0);
        } else if let Some(len) = known_step_length(&tok.text) {
            step_idx_in_bar += len;
            state.steps_since_bar = state.steps_since_bar.map(|steps| steps + len);
        } else {
            step_idx_in_bar += 1;
            state.steps_since_bar = None;
        }
    }
    line
}

#[must_use]
const fn scan_trailing_step_modifiers(bytes: &[u8], mut i: usize) -> usize {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut in_str = false;
    while i < bytes.len() {
        if bytes[i] == b'"' && !crate::formatter::is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str {
            if bytes[i] == b'(' {
                paren_depth += 1;
            } else if bytes[i] == b')' {
                paren_depth = paren_depth.saturating_sub(1);
                if paren_depth == 0
                    && bracket_depth == 0
                    && i + 1 < bytes.len()
                    && (crate::parser::is_glyph_run_char(bytes[i + 1] as char)
                        || bytes[i + 1] == b'[')
                {
                    return i + 1;
                }
            } else if bytes[i] == b'[' {
                bracket_depth += 1;
            } else if bytes[i] == b']' {
                bracket_depth = bracket_depth.saturating_sub(1);
            } else if (bytes[i].is_ascii_whitespace() || bytes[i] == b'|')
                && paren_depth == 0
                && bracket_depth == 0
            {
                break;
            }
        }
        i += 1;
    }
    i
}

pub(crate) fn tokenize_pattern_inner(inner: &str) -> (Vec<PatternToken>, bool) {
    let mut tokens = Vec::new();
    let bytes = inner.as_bytes();
    let mut i = 0;
    let mut space_count = 0usize;
    let mut found_any_double_space = false;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            space_count += 1;
            i += 1;
            continue;
        }

        let is_double_space = space_count >= 2;
        if is_double_space {
            found_any_double_space = true;
        }
        space_count = 0;

        if b == b'|' {
            i += 1;
            tokens.push(PatternToken {
                text: "|".to_string(),
                preceding_double_space: is_double_space,
            });
            continue;
        }

        if b == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' && !crate::formatter::is_escaped_quote(bytes, i) {
                    i += 1;
                    break;
                }
                i += 1;
            }
            i = scan_trailing_step_modifiers(bytes, i);
            tokens.push(PatternToken {
                text: inner[start..i].to_string(),
                preceding_double_space: is_double_space,
            });
            continue;
        }

        if b == b'<' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'>' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            i = scan_trailing_step_modifiers(bytes, i);
            tokens.push(PatternToken {
                text: inner[start..i].to_string(),
                preceding_double_space: is_double_space,
            });
            continue;
        }

        if b == b'[' {
            let (sub_text, next_i) = scan_pattern_subbracket(inner, bytes, i);
            i = next_i;
            tokens.push(PatternToken {
                text: sub_text,
                preceding_double_space: is_double_space,
            });
            continue;
        }

        let start = i;
        i = scan_trailing_step_modifiers(bytes, i);
        // Split before a glued sub-bracket (`__x_[xx]__` -> `__x_`, `[xx]`, `__`) when the prefix
        // is a multi-char/rest compact glyph run or a glyph tail follows `]`, while keeping
        // standalone inline subdivisions (`x[XX]`, `x[X _ X]`) intact.
        if let Some(rel_b) = inner[start..i].find('[')
            && rel_b > 0
            && should_split_glued_glyph_subbracket(&inner[start..i], rel_b)
        {
            i = start + rel_b;
        }
        let raw_token = &inner[start..i];
        if let Some(expanded) = try_expand_compact_glyph_run(raw_token) {
            for (g_idx, glyph) in expanded.into_iter().enumerate() {
                tokens.push(PatternToken {
                    text: glyph,
                    preceding_double_space: g_idx == 0 && is_double_space,
                });
            }
            continue;
        }
        let normalized = normalize_step_token(raw_token);

        tokens.push(PatternToken {
            text: normalized,
            preceding_double_space: is_double_space,
        });
    }

    (tokens, found_any_double_space)
}

#[must_use]
fn scan_pattern_subbracket(inner: &str, bytes: &[u8], start: usize) -> (String, usize) {
    let mut sub_depth = 1usize;
    let mut in_str = false;
    let mut i = start + 1;
    while i < bytes.len() && sub_depth > 0 {
        if bytes[i] == b'"' && !crate::formatter::is_escaped_quote(bytes, i) {
            in_str = !in_str;
        } else if !in_str {
            if bytes[i] == b'[' {
                sub_depth += 1;
            } else if bytes[i] == b']' {
                sub_depth -= 1;
            }
        }
        i += 1;
    }
    let bracket_end = i;
    let has_glued_glyph_tail = bracket_end < bytes.len()
        && (crate::parser::is_glyph_run_char(bytes[bracket_end] as char)
            || bytes[bracket_end] == b'[');
    if !has_glued_glyph_tail {
        i = scan_trailing_step_modifiers(bytes, i);
    }
    let sub_raw = &inner[start..bracket_end];
    let suffix = &inner[bracket_end..i];
    let sub_text = if sub_raw.starts_with('[') && sub_raw.ends_with(']') && sub_raw.len() >= 2 {
        let (sub_toks, _) = tokenize_pattern_inner(&sub_raw[1..sub_raw.len() - 1]);
        let joined = sub_toks
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        format!("[{joined}]{suffix}")
    } else {
        format!("{sub_raw}{suffix}")
    };
    (sub_text, i)
}

/// Returns `true` when a token with a drum-glyph prefix before `[` is a compact glyph run
/// (`__x_[xx]__`, `_[xx]`, `x[xx]_`) rather than a single-hit inline subdivision (`x[XX]`).
#[must_use]
fn should_split_glued_glyph_subbracket(token: &str, open_idx: usize) -> bool {
    let prefix = &token[..open_idx];
    if !prefix.chars().all(crate::parser::is_glyph_run_char) {
        return false;
    }
    if prefix.len() > 1 || prefix.starts_with('_') {
        return true;
    }
    let mut depth = 1usize;
    let Some(close_idx) = find_closing_bracket_at_depth(token, open_idx + 1, &mut depth) else {
        return false;
    };
    token[close_idx + 1..]
        .chars()
        .next()
        .is_some_and(|ch| crate::parser::is_glyph_run_char(ch) || ch == '[')
}

/// Expands a compact drum glyph run (`x__x__x_` -> `["x", "_", "_", "x", "_", "_", "x", "_"]`,
/// `SPEC.md` §5.2) when every character is a drum hit/rest glyph (`X`, `x`, `o`, `_`).
#[must_use]
fn try_expand_compact_glyph_run(raw_token: &str) -> Option<Vec<String>> {
    if raw_token.len() < 2 || !raw_token.chars().all(crate::parser::is_glyph_run_char) {
        return None;
    }
    Some(raw_token.chars().map(|c| c.to_string()).collect())
}

fn normalize_step_token(raw_token: &str) -> String {
    if raw_token.starts_with('"') {
        return raw_token.to_string();
    }
    if !raw_token.starts_with('[')
        && let Some(open_idx) = raw_token.find('[')
    {
        let mut depth = 1usize;
        if let Some(close_idx) = find_closing_bracket_at_depth(raw_token, open_idx + 1, &mut depth)
        {
            let prefix = normalize_step_token_atom(&raw_token[..open_idx]);
            let sub_inner = &raw_token[open_idx + 1..close_idx];
            let suffix = &raw_token[close_idx + 1..];
            let formatted_inner = if sub_inner.bytes().any(|b| b.is_ascii_whitespace()) {
                let (sub_toks, _) = tokenize_pattern_inner(sub_inner);
                sub_toks
                    .iter()
                    .map(|t| t.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                sub_inner.to_string()
            };
            return format!("{prefix}[{formatted_inner}]{suffix}");
        }
    }
    normalize_step_token_atom(raw_token)
}

fn normalize_step_token_atom(raw_token: &str) -> String {
    if raw_token == "." {
        return "_".to_string();
    }
    if let Some(dur) = raw_token.strip_prefix(".:") {
        return format!("_:{dur}");
    }
    for cond in [
        "1st", "2nd", "3rd", "4th", "last", "not_1st", "odd", "even", "fill", "2of4",
    ] {
        let legacy_suf = format!(":{cond}");
        if let Some(prefix) = raw_token.strip_suffix(&legacy_suf)
            && !prefix.is_empty()
        {
            return format!("{prefix}?{cond}");
        }
    }
    raw_token.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_inline_subdivisions_and_expands_compact_glyph_runs() {
        assert_eq!(format_patterns("hats [x[XX] _ x _]"), "hats [x[XX] _ x _]");
        assert_eq!(
            format_patterns("hats [x[XX] _ x[X _ X] _]"),
            "hats [x[XX] _ x[X _ X] _]"
        );
        assert_eq!(
            format_patterns("kick [x__x__x_]"),
            "kick [x _ _ x  _ _ x _]"
        );
        assert_eq!(
            format_patterns("hats [__x_[xx]__]"),
            "hats [_ _ x _  [x x] _ _]"
        );
        assert_eq!(format_patterns("hats [x[xx]_]"), "hats [x [x x] _]");
    }
}
