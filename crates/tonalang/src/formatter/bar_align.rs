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

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    pattern::{STEPS_PER_BEAT, tokenize_pattern_inner},
    scan::{TripleQuoteKind, is_escaped_quote, split_code_and_comment, triple_quote_at},
};

/// Opening multi-bar bracket prefix (`[` followed by one space).
const MULTIBAR_OPEN: &str = "[ ";
/// Continuation bar line prefix (`|` followed by one space, aligned under `[`).
const MULTIBAR_PIPE: &str = "| ";
/// Closing multi-bar bracket suffix (one space followed by `]`).
const MULTIBAR_CLOSE: &str = " ]";
/// Separator between steps within the same beat group.
const STEP_GAP: &str = " ";
/// Separator between 4-step beat groups (`SPEC.md` §18 Rule 3).
const BEAT_GAP: &str = "  ";

enum BarBlockEntry {
    Bar(BarLineData),
    Passthrough(String),
}

struct BarLineData {
    inner_raw: String,
    tokens: Vec<String>,
    trailing_after_close: Option<String>,
    comment: String,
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

    let (first_toks, _) = tokenize_pattern_inner(first_inner_raw);
    if first_toks.is_empty() {
        return None;
    }

    let mut entries = Vec::new();
    entries.push(BarBlockEntry::Bar(BarLineData {
        inner_raw: first_inner_raw.to_string(),
        tokens: first_toks.into_iter().map(|t| t.text).collect(),
        trailing_after_close: None,
        comment: first_comment.trim().to_string(),
    }));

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

        let close_opt = match find_matching_close_on_line(code, &mut depth) {
            CloseBracketScan::ClosedAt(idx) => Some(idx),
            CloseBracketScan::NotClosed => None,
            CloseBracketScan::Aborted => return None,
        };

        if let Some(close_byte) = close_opt {
            let before_close = code[..close_byte].trim();
            let after_close = code[close_byte + 1..].trim_end();
            if before_close.is_empty() {
                lone_close_tail = Some((after_close.to_string(), comment.trim().to_string()));
            } else {
                let after_pipe = before_close.strip_prefix('|')?;
                let inner_str = after_pipe.trim();
                let (toks, _) = tokenize_pattern_inner(inner_str);
                pipe_bar_count += 1;
                entries.push(BarBlockEntry::Bar(BarLineData {
                    inner_raw: inner_str.to_string(),
                    tokens: toks.into_iter().map(|t| t.text).collect(),
                    trailing_after_close: Some(after_close.to_string()),
                    comment: comment.trim().to_string(),
                }));
            }
            end_idx = Some(j);
            break;
        }

        let after_pipe = trimmed.strip_prefix('|')?;
        let inner_str = after_pipe.trim();
        let (toks, _) = tokenize_pattern_inner(inner_str);
        pipe_bar_count += 1;
        entries.push(BarBlockEntry::Bar(BarLineData {
            inner_raw: inner_str.to_string(),
            tokens: toks.into_iter().map(|t| t.text).collect(),
            trailing_after_close: None,
            comment: comment.trim().to_string(),
        }));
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

    let col_widths = compute_uniform_column_widths(&entries);
    let pipe_indent = " ".repeat(bracket_col);
    let mut out = Vec::with_capacity(entries.len() + usize::from(keep_lone_close.is_some()));
    let mut seen_bar = 0usize;

    for entry in &entries {
        match entry {
            BarBlockEntry::Passthrough(raw) => out.push(raw.clone()),
            BarBlockEntry::Bar(bar) => {
                let mut line_buf = if seen_bar == 0 {
                    format!("{prefix_before_bracket}{MULTIBAR_OPEN}")
                } else {
                    format!("{pipe_indent}{MULTIBAR_PIPE}")
                };
                let closes_here = bar.trailing_after_close.is_some();

                if let Some(widths) = &col_widths {
                    append_padded_bar_tokens(&mut line_buf, &bar.tokens, widths, closes_here);
                } else {
                    line_buf.push_str(&bar.inner_raw);
                }

                if let Some(after_close) = &bar.trailing_after_close {
                    line_buf.push_str(MULTIBAR_CLOSE);
                    line_buf.push_str(after_close);
                }

                if !bar.comment.is_empty() {
                    line_buf.push_str("  ");
                    line_buf.push_str(&bar.comment);
                }
                out.push(line_buf);
                seen_bar += 1;
            }
        }
    }

    if let Some((after_close, close_comment)) = keep_lone_close {
        let mut close_line = format!("{pipe_indent}]{after_close}");
        if !close_comment.is_empty() {
            close_line.push_str("  ");
            close_line.push_str(&close_comment);
        }
        out.push(close_line);
    }

    Some((out, end_idx))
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

fn append_padded_bar_tokens(
    out: &mut String,
    tokens: &[String],
    widths: &[usize],
    pad_final_column: bool,
) {
    let last_col = tokens.len().saturating_sub(1);
    for (col, tok) in tokens.iter().enumerate() {
        if col > 0 {
            if col.is_multiple_of(STEPS_PER_BEAT) {
                out.push_str(BEAT_GAP);
            } else {
                out.push_str(STEP_GAP);
            }
        }
        out.push_str(tok);
        if col < last_col || pad_final_column {
            let pad = widths[col].saturating_sub(tok.chars().count());
            for _ in 0..pad {
                out.push(' ');
            }
        }
    }
}
