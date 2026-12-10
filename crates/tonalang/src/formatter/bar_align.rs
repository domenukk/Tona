//! Multi-bar pattern step-column alignment (`SPEC.md` §18 Rule 3).
//!
//! Aligns `|`-separated multi-bar `[ ... | ... ]` patterns so:
//! - Bar 1 starts with `[ ` and bars `2..N` start with `| ` directly under `[`, placing step 0
//!   of every bar at exact `col('[') + 2`.
//! - When every bar has the same non-zero step count and contains no quoted lyric strings, nested
//!   brackets, or commas, each step column `j` is right-padded to the widest token in column `j`
//!   (with 1 space between steps, 2 spaces between 4-step beat groups, zero trailing whitespace
//!   on non-final bars, and ` ]` closing cleanly after the last bar's final column).
//! - Irregular bars (different step counts, lyrics, nested subdivisions) still align `[ ` with
//!   `| ` cleanly without breaking their inner spacing.
//! - Single-bar patterns remain compact (`[X _ _ _  _ _ x _  X _ _ _  _ _ _ _]`).
//! - When a bar line is wider than the line limit, every bar of the pattern is split at the same
//!   beat boundaries (halves of the bar first, then finer); each further chunk starts under the
//!   first step of its bar and the columns align per chunk across bars (see [`super::row_wrap`]).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::ops::Range;

use super::{
    pattern::{PatternToken, STEPS_PER_BEAT, tokenize_pattern_inner},
    row_join::is_rejoinable_row_code,
    row_wrap::{
        choose_groups_per_line, group_ranges, line_ranges, overflow_columns, render_token_range,
    },
    scan::{TripleQuoteKind, is_escaped_quote, split_code_and_comment, triple_quote_at},
};

/// Opening multi-bar bracket prefix (`[` followed by one space).
pub(super) const MULTIBAR_OPEN: &str = "[ ";
/// Continuation bar line prefix (`|` followed by one space, aligned under `[`).
const MULTIBAR_PIPE: &str = "| ";
/// Indent of a wrapped bar chunk relative to `[`, placing it under the first step of the bar.
const MULTIBAR_CHUNK_INDENT: &str = "  ";
/// Closing multi-bar bracket suffix (one space followed by `]`).
pub(super) const MULTIBAR_CLOSE: &str = " ]";
/// Separator between steps within the same beat group.
pub(super) const STEP_GAP: &str = " ";
/// Separator between 4-step beat groups (`SPEC.md` §18 Rule 3).
pub(super) const BEAT_GAP: &str = "  ";
/// Gap between a code line and its trailing `//` comment.
const COMMENT_GAP: &str = "  ";

enum BarBlockEntry {
    Bar(BarLineData),
    Passthrough(String),
}

struct BarLineData {
    inner_raw: String,
    tokens: Vec<String>,
    /// Which tokens start a beat group (follow a two-space gap) in `inner_raw`.
    group_starts: Vec<bool>,
    /// The source line can be wrapped and joined again (no strings, braces or list commas).
    is_rewrappable: bool,
    trailing_after_close: Option<String>,
    comment: String,
}

impl BarLineData {
    /// Builds the bar found in `inner_raw`; `is_rewrappable` describes its whole source line.
    fn new(inner_raw: &str, is_rewrappable: bool, comment: &str) -> Self {
        let (pattern_tokens, _) = tokenize_pattern_inner(inner_raw);
        let group_starts = pattern_tokens
            .iter()
            .enumerate()
            .map(|(idx, token)| idx == 0 || token.preceding_double_space)
            .collect();
        Self {
            inner_raw: inner_raw.to_string(),
            tokens: pattern_tokens
                .into_iter()
                .map(|token: PatternToken| token.text)
                .collect(),
            group_starts,
            is_rewrappable,
            trailing_after_close: None,
            comment: comment.trim().to_string(),
        }
    }

    /// Token ranges of the beat groups: every [`STEPS_PER_BEAT`] columns when the block is
    /// column-aligned, otherwise the two-space groups of the source row.
    fn beat_groups(&self, is_columnar: bool) -> Vec<Range<usize>> {
        if is_columnar {
            (0..self.tokens.len())
                .step_by(STEPS_PER_BEAT)
                .map(|start| start..(start + STEPS_PER_BEAT).min(self.tokens.len()))
                .collect()
        } else {
            group_ranges(&self.group_starts)
        }
    }

    /// Returns `true` when writing the tokens in canonical spacing reproduces the source row.
    fn is_canonically_spaced(&self) -> bool {
        render_token_range(&self.tokens, &self.group_starts, 0..self.tokens.len()) == self.inner_raw
    }
}

/// Fixed parts of one multi-bar block's layout.
struct BlockFrame<'a> {
    /// Code before the opening `[`.
    prefix_before_bracket: &'a str,
    /// Spaces up to the column of `[`.
    pipe_indent: String,
    /// Per-column widths when every bar has the same columnar steps.
    col_widths: Option<Vec<usize>>,
}

/// Lines of one laid-out block and by how many columns in total they exceed the line limit.
struct RenderedBlock {
    lines: Vec<String>,
    overflow: usize,
}

/// Aligns all `|`-separated multi-bar `[ ... | ... ]` patterns in `lines`.
#[must_use]
pub(crate) fn align_multibar_patterns(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = 0usize;

    while i < lines.len() {
        let line = &lines[i];
        if active_triple.is_some() {
            out.push(line.clone());
            advance_triple_only(line, &mut active_triple);
            i += 1;
            continue;
        }

        if let Some((aligned, end_idx)) = try_align_multibar_block(lines, i) {
            out.extend(aligned);
            i = end_idx + 1;
            continue;
        }

        out.push(line.clone());
        advance_triple_only(line, &mut active_triple);
        i += 1;
    }

    out
}

fn advance_triple_only(line: &str, active_triple: &mut Option<TripleQuoteKind>) {
    let bytes = line.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = *active_triple {
            if triple_quote_at(bytes, i).is_some_and(|found| found.same_kind(tk)) {
                *active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            *active_triple = Some(tk);
            i += 3;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(bytes[i]);
        } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        }
        i += 1;
    }
}

/// Finds the byte index of the first unclosed pattern `[` on `code` (ignoring postfix indexing
/// `arr[...]`, strings, triple quotes, and comments).
fn find_unclosed_pattern_lbracket(code: &str) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut open_stack: Vec<usize> = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if triple_quote_at(bytes, i).is_some_and(|found| found.same_kind(tk)) {
                active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'[' {
            open_stack.push(i);
        } else if b == b']' {
            let next_len = open_stack.len().saturating_sub(1);
            open_stack.truncate(next_len);
        } else if b == b'{' || b == b'}' {
            return None;
        }
        i += 1;
    }

    if active_triple.is_some() || open_stack.len() != 1 {
        return None;
    }
    let open_idx = open_stack[0];
    let is_postfix_index = open_idx > 0
        && (bytes[open_idx - 1].is_ascii_alphanumeric()
            || matches!(bytes[open_idx - 1], b'_' | b')' | b']'));
    (!is_postfix_index).then_some(open_idx)
}

enum CloseBracketScan {
    NotClosed,
    ClosedAt(usize),
    Aborted,
}

/// Finds the byte index of the `]` in `code` that brings `depth` down to 0, returning
/// [`CloseBracketScan::Aborted`] if the line contains triple quotes or braces.
const fn find_matching_close_on_line(code: &str, depth: &mut usize) -> CloseBracketScan {
    let bytes = code.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut i = 0usize;

    while i < bytes.len() {
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if triple_quote_at(bytes, i).is_some() {
            return CloseBracketScan::Aborted;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'{' || b == b'}' {
            return CloseBracketScan::Aborted;
        } else if b == b'[' {
            *depth += 1;
        } else if b == b']' {
            *depth = depth.saturating_sub(1);
            if *depth == 0 {
                return CloseBracketScan::ClosedAt(i);
            }
        }
        i += 1;
    }
    CloseBracketScan::NotClosed
}

fn try_align_multibar_block(lines: &[String], start_idx: usize) -> Option<(Vec<String>, usize)> {
    let (first_code, first_comment) = split_code_and_comment(&lines[start_idx]);
    let open_byte = find_unclosed_pattern_lbracket(first_code)?;
    let prefix_before_bracket = &first_code[..open_byte];
    let bracket_col = prefix_before_bracket.chars().count();
    let first_inner_raw = first_code[open_byte + 1..].trim();
    if first_inner_raw.is_empty() {
        return None;
    }

    let first_bar = BarLineData::new(
        first_inner_raw,
        is_rejoinable_row_code(first_code, 0),
        first_comment,
    );
    if first_bar.tokens.is_empty() {
        return None;
    }

    let mut entries = Vec::new();
    entries.push(BarBlockEntry::Bar(first_bar));

    let mut depth = 1usize;
    let mut pipe_bar_count = 0usize;
    let mut end_idx = None;
    let mut lone_close_tail: Option<(String, String)> = None;

    for (j, line) in lines.iter().enumerate().skip(start_idx + 1) {
        let (code, comment) = split_code_and_comment(line);
        let trimmed = code.trim();

        if trimmed.is_empty() {
            entries.push(BarBlockEntry::Passthrough(line.clone()));
            continue;
        }

        let is_rewrappable = is_rejoinable_row_code(code, depth);
        let close_opt = match find_matching_close_on_line(code, &mut depth) {
            CloseBracketScan::ClosedAt(idx) => Some(idx),
            CloseBracketScan::NotClosed => None,
            CloseBracketScan::Aborted => return None,
        };

        if let Some(close_byte) = close_opt {
            let before_close = code[..close_byte].trim();
            let after_close = code[close_byte + 1..].trim_end();
            if before_close.is_empty() {
                // The suffix after a lone `]` ends up on the last bar's line.
                if !is_rewrappable && let Some(BarBlockEntry::Bar(last_bar)) = entries.last_mut() {
                    last_bar.is_rewrappable = false;
                }
                lone_close_tail = Some((after_close.to_string(), comment.trim().to_string()));
            } else {
                let after_pipe = before_close.strip_prefix('|')?;
                let mut closing_bar = BarLineData::new(after_pipe.trim(), is_rewrappable, comment);
                closing_bar.trailing_after_close = Some(after_close.to_string());
                pipe_bar_count += 1;
                entries.push(BarBlockEntry::Bar(closing_bar));
            }
            end_idx = Some(j);
            break;
        }

        let after_pipe = trimmed.strip_prefix('|')?;
        pipe_bar_count += 1;
        entries.push(BarBlockEntry::Bar(BarLineData::new(
            after_pipe.trim(),
            is_rewrappable,
            comment,
        )));
    }

    let end_idx = end_idx?;
    if pipe_bar_count == 0 {
        return None;
    }

    // Fold a comment-free lone closing `]` line onto the final bar line so ` ]` stays canonical.
    let mut keep_lone_close: Option<(String, String)> = None;
    if let Some((after_close, close_comment)) = lone_close_tail {
        let last_is_bar = matches!(entries.last(), Some(BarBlockEntry::Bar(_)));
        let can_fold = last_is_bar
            && close_comment.is_empty()
            && match entries.last() {
                Some(BarBlockEntry::Bar(b)) => b.comment.is_empty(),
                _ => false,
            };
        if can_fold {
            if let Some(BarBlockEntry::Bar(last_bar)) = entries.last_mut() {
                last_bar.trailing_after_close = Some(after_close);
            }
        } else {
            keep_lone_close = Some((after_close, close_comment));
        }
    }

    let frame = BlockFrame {
        prefix_before_bracket,
        pipe_indent: " ".repeat(bracket_col),
        col_widths: compute_uniform_column_widths(&entries),
    };
    let mut out = render_fitting_block(&entries, &frame).lines;

    if let Some((after_close, close_comment)) = keep_lone_close {
        let mut close_line = format!("{}]{after_close}", frame.pipe_indent);
        if !close_comment.is_empty() {
            close_line.push_str(COMMENT_GAP);
            close_line.push_str(&close_comment);
        }
        out.push(close_line);
    }

    Some((out, end_idx))
}

/// Lays the block out one bar per line, or with every bar split at the same beat boundaries when
/// a bar line is wider than the line limit and a split overflows it by fewer columns.
fn render_fitting_block(entries: &[BarBlockEntry], frame: &BlockFrame<'_>) -> RenderedBlock {
    let unsplit = render_block(entries, frame, None);
    if unsplit.overflow == 0 {
        return unsplit;
    }
    let is_columnar = frame.col_widths.is_some();
    let mut max_groups = 0usize;
    for entry in entries {
        let BarBlockEntry::Bar(bar) = entry else {
            continue;
        };
        if !bar.is_rewrappable || !(is_columnar || bar.is_canonically_spaced()) {
            return unsplit;
        }
        max_groups = max_groups.max(bar.beat_groups(is_columnar).len());
    }
    let groups_per_line = choose_groups_per_line(max_groups, |groups| {
        if groups == max_groups {
            unsplit.overflow
        } else {
            render_block(entries, frame, Some(groups)).overflow
        }
    });
    if groups_per_line == max_groups {
        unsplit
    } else {
        render_block(entries, frame, Some(groups_per_line))
    }
}

/// Writes the block with `groups_per_line` beat groups per line (`None`: one whole bar per line).
fn render_block(
    entries: &[BarBlockEntry],
    frame: &BlockFrame<'_>,
    groups_per_line: Option<usize>,
) -> RenderedBlock {
    let mut lines = Vec::with_capacity(entries.len());
    let mut overflow = 0usize;
    let mut seen_bar = 0usize;

    for entry in entries {
        let bar = match entry {
            BarBlockEntry::Passthrough(raw) => {
                lines.push(raw.clone());
                continue;
            }
            BarBlockEntry::Bar(bar) => bar,
        };
        let chunks = bar_chunks(bar, frame.col_widths.as_deref(), groups_per_line);
        let last_chunk = chunks.len().saturating_sub(1);
        for (chunk_idx, chunk) in chunks.iter().enumerate() {
            let mut line_buf = if chunk_idx > 0 {
                format!("{}{MULTIBAR_CHUNK_INDENT}", frame.pipe_indent)
            } else if seen_bar == 0 {
                format!("{}{MULTIBAR_OPEN}", frame.prefix_before_bracket)
            } else {
                format!("{}{MULTIBAR_PIPE}", frame.pipe_indent)
            };
            line_buf.push_str(chunk);
            if chunk_idx == last_chunk {
                if let Some(after_close) = &bar.trailing_after_close {
                    line_buf.push_str(MULTIBAR_CLOSE);
                    line_buf.push_str(after_close);
                }
                overflow += overflow_columns(&line_buf);
                if !bar.comment.is_empty() {
                    line_buf.push_str(COMMENT_GAP);
                    line_buf.push_str(&bar.comment);
                }
            } else {
                overflow += overflow_columns(&line_buf);
            }
            lines.push(line_buf);
        }
        seen_bar += 1;
    }

    RenderedBlock { lines, overflow }
}

/// Writes the steps of `bar` as one text chunk per line.
fn bar_chunks(
    bar: &BarLineData,
    col_widths: Option<&[usize]>,
    groups_per_line: Option<usize>,
) -> Vec<String> {
    let closes_here = bar.trailing_after_close.is_some();
    let Some(groups_per_line) = groups_per_line else {
        return alloc::vec![col_widths.map_or_else(
            || bar.inner_raw.clone(),
            |widths| padded_bar_tokens(&bar.tokens, widths, 0..bar.tokens.len(), closes_here),
        )];
    };
    let ranges = line_ranges(&bar.beat_groups(col_widths.is_some()), groups_per_line);
    let last_range = ranges.len().saturating_sub(1);
    ranges
        .into_iter()
        .enumerate()
        .map(|(idx, range)| match col_widths {
            Some(widths) => {
                padded_bar_tokens(&bar.tokens, widths, range, closes_here && idx == last_range)
            }
            None => render_token_range(&bar.tokens, &bar.group_starts, range),
        })
        .collect()
}

fn compute_uniform_column_widths(entries: &[BarBlockEntry]) -> Option<Vec<usize>> {
    let mut expected_len: Option<usize> = None;
    let mut widths: Vec<usize> = Vec::new();

    for entry in entries {
        let BarBlockEntry::Bar(bar) = entry else {
            continue;
        };
        if bar.tokens.is_empty() {
            return None;
        }
        match expected_len {
            None => {
                expected_len = Some(bar.tokens.len());
                widths = alloc::vec![0usize; bar.tokens.len()];
            }
            Some(n) if n != bar.tokens.len() => return None,
            Some(_) => {}
        }
        for (col, tok) in bar.tokens.iter().enumerate() {
            if is_non_columnar_step_token(tok) {
                return None;
            }
            widths[col] = widths[col].max(tok.chars().count());
        }
    }

    expected_len.map(|_| widths)
}

fn is_non_columnar_step_token(tok: &str) -> bool {
    tok.contains('"') || tok.contains('[') || tok.contains(']') || tok.contains(',')
}

/// Writes the columns `range` of a bar, each right-padded to its column width; the last column
/// of the range is padded only when `pad_final_column` is set (a closing ` ]` follows).
fn padded_bar_tokens(
    tokens: &[String],
    widths: &[usize],
    range: Range<usize>,
    pad_final_column: bool,
) -> String {
    let mut out = String::new();
    let last_col = range.end.saturating_sub(1);
    for col in range.clone() {
        if col > range.start {
            if col.is_multiple_of(STEPS_PER_BEAT) {
                out.push_str(BEAT_GAP);
            } else {
                out.push_str(STEP_GAP);
            }
        }
        let tok = &tokens[col];
        out.push_str(tok);
        if col < last_col || pad_final_column {
            let pad = widths[col].saturating_sub(tok.chars().count());
            for _ in 0..pad {
                out.push(' ');
            }
        }
    }
    out
}
