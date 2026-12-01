//! Struct-style multi-line call layout and chained method formatting (`SPEC.md` §18).
//!
//! Enforces canonical call formatting:
//! - Calls with more than [`MAX_INLINE_CALL_ARGS`] (`3`) arguments format struct-style with
//!   4-space indentation and trailing commas on every argument.
//! - Calls with `<= 3` arguments collapse to one compact line when every argument fits inline
//!   within [`MAX_LINE_WIDTH`] (`100` characters) and contains no inner newlines or comments.
//! - Nested calls format recursively at `indent + 4` spaces per level.
//! - Chained `.method(...)` calls split onto `base_indent + 4` continuation lines whenever the
//!   base call or any chained call spans multiple lines, the chain has `>= 3` chained calls, or
//!   the single-line statement exceeds [`MAX_LINE_WIDTH`].

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::scan::{TripleQuoteKind, is_escaped_quote, split_code_and_comment, triple_quote_at};

/// Maximum number of top-level arguments formatted inline on one line (`SPEC.md` §18).
pub const MAX_INLINE_CALL_ARGS: usize = 3;
/// Maximum canonical line width in characters (`SPEC.md` §18 Rule 2).
pub const MAX_LINE_WIDTH: usize = 100;
/// Indentation width in spaces (`SPEC.md` §18 Rule 2).
pub const INDENT_SPACES: usize = 4;
/// Minimum chained `.method(...)` count on a single declaration line that triggers chain splitting.
const MIN_SPLIT_CHAIN_DOTS: usize = 3;

/// Keywords that introduce block or control-flow headers whose `(...)` must stay inline.
const SKIP_LINE_KEYWORDS: [&str; 12] = [
    "fn", "macro", "synth", "section", "sec", "if", "while", "for", "song", "mix", "live", "kit",
];

/// Callee identifiers whose `(...)` are control-flow or block headers rather than struct calls.
const SKIP_CALLEE_KEYWORDS: [&str; 14] = [
    "fn", "macro", "synth", "section", "sec", "if", "while", "for", "return", "match", "every",
    "last", "after", "when",
];

/// Returns `true` when `code_trimmed` starts a chained `.method(...)` continuation line
/// (and not a leading-dot float literal like `.5`).
#[must_use]
pub(crate) fn is_dot_method_continuation(code_trimmed: &str) -> bool {
    let bytes = code_trimmed.as_bytes();
    bytes.first() == Some(&b'.')
        && bytes
            .get(1)
            .is_some_and(|next| next.is_ascii_alphabetic() || *next == b'_')
}

/// Joins comment-free, brace-free multi-line `(...)` call bodies into single logical lines prior
/// to per-line normalization so `normalize_singular_units`, `prune_default_arguments`, and
/// [`format_line_calls`] behave identically on single-line and multi-line inputs.
#[must_use]
pub(crate) fn join_multiline_calls_for_reformat(ordered: &str) -> Vec<String> {
    let raw_lines: Vec<&str> = ordered.lines().collect();
    let mut out = Vec::with_capacity(raw_lines.len());
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut bracket_depth = 0usize;
    let mut i = 0usize;

    while i < raw_lines.len() {
        let line = raw_lines[i];
        if active_triple.is_some() || bracket_depth > 0 {
            out.push(line.to_string());
            advance_line_delims(line, &mut active_triple, &mut bracket_depth);
            i += 1;
            continue;
        }

        if let Some((joined, end_idx)) = try_join_call_span(&raw_lines, i) {
            out.push(joined);
            i = end_idx + 1;
            continue;
        }

        out.push(line.to_string());
        advance_line_delims(line, &mut active_triple, &mut bracket_depth);
        i += 1;
    }

    out
}

fn advance_line_delims(
    line: &str,
    active_triple: &mut Option<TripleQuoteKind>,
    bracket_depth: &mut usize,
) {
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
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        } else if b == b'[' {
            *bracket_depth += 1;
        } else if b == b']' {
            *bracket_depth = bracket_depth.saturating_sub(1);
        } else if b == b'{' || b == b'}' {
            *bracket_depth = 0;
        }
        i += 1;
    }
}

struct ParenLineScan {
    end_paren_depth: usize,
    underflowed: bool,
    bracket_delta: isize,
    first_unclosed_paren: Option<usize>,
    closing_zero_paren: Option<usize>,
    has_comment_before_zero: bool,
    has_triple_quote: bool,
    has_brace: bool,
}

fn scan_paren_line(line: &str, start_paren_depth: usize) -> ParenLineScan {
    let bytes = line.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut depth = start_paren_depth;
    let mut underflowed = false;
    let mut bracket_delta = 0isize;
    let mut first_unclosed_stack: Vec<usize> = Vec::new();
    let mut closing_zero_paren = None;
    let mut has_comment_before_zero = false;
    let mut has_triple_quote = false;
    let mut has_brace = false;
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
            has_triple_quote = true;
            break;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            if depth > 0 || closing_zero_paren.is_none() {
                has_comment_before_zero = true;
            }
            break;
        } else if b == b'{' || b == b'}' {
            has_brace = true;
        } else if b == b'[' {
            bracket_delta += 1;
        } else if b == b']' {
            bracket_delta -= 1;
        } else if b == b'(' {
            if start_paren_depth == 0 {
                first_unclosed_stack.push(i);
            }
            depth += 1;
        } else if b == b')' {
            if start_paren_depth == 0 {
                let next_len = first_unclosed_stack.len().saturating_sub(1);
                first_unclosed_stack.truncate(next_len);
            }
            if let Some(next_d) = depth.checked_sub(1) {
                depth = next_d;
                if depth == 0 && start_paren_depth > 0 && closing_zero_paren.is_none() {
                    closing_zero_paren = Some(i);
                }
            } else {
                underflowed = true;
                break;
            }
        }
        i += 1;
    }

    ParenLineScan {
        end_paren_depth: depth,
        underflowed,
        bracket_delta,
        first_unclosed_paren: first_unclosed_stack.first().copied(),
        closing_zero_paren,
        has_comment_before_zero,
        has_triple_quote,
        has_brace,
    }
}

fn try_join_call_span(lines: &[&str], start_idx: usize) -> Option<(String, usize)> {
    let first = lines[start_idx];
    let first_trimmed = first.trim();
    if first_trimmed.is_empty()
        || first_trimmed.starts_with("//")
        || starts_with_any_keyword(first_trimmed, &SKIP_LINE_KEYWORDS)
    {
        return None;
    }

    let first_scan = scan_paren_line(first, 0);
    if first_scan.underflowed
        || first_scan.end_paren_depth == 0
        || first_scan.bracket_delta != 0
        || first_scan.has_comment_before_zero
        || first_scan.has_triple_quote
        || first_scan.has_brace
    {
        return None;
    }

    let open_idx = first_scan.first_unclosed_paren?;
    if !is_call_paren_at(first, open_idx) {
        return None;
    }

    let mut paren_depth = first_scan.end_paren_depth;
    let mut end_idx = None;

    for (j, &line) in lines.iter().enumerate().skip(start_idx + 1) {
        let scan = scan_paren_line(line, paren_depth);
        if scan.underflowed || scan.has_triple_quote || scan.has_brace || scan.bracket_delta != 0 {
            return None;
        }
        if scan.end_paren_depth == 0 {
            if scan.has_comment_before_zero {
                return None;
            }
            let close_pos = scan.closing_zero_paren?;
            if line[close_pos + 1..].trim_start().starts_with("=>") {
                return None;
            }
            end_idx = Some(j);
            break;
        }
        if scan.has_comment_before_zero {
            return None;
        }
        paren_depth = scan.end_paren_depth;
    }

    let end_idx = end_idx?;

    let mut joined = first.trim_end().to_string();
    for &line in &lines[start_idx + 1..=end_idx] {
        let seg = line.trim();
        if seg.is_empty() {
            continue;
        }
        if seg.starts_with(')') && joined.ends_with(',') {
            joined.pop();
        }
        let glue_directly = joined.ends_with('(')
            || joined.ends_with('[')
            || seg.starts_with(')')
            || seg.starts_with(']')
            || seg.starts_with(',')
            || seg.starts_with('.');
        if !glue_directly {
            joined.push(' ');
        }
        joined.push_str(seg);
    }

    Some((joined, end_idx))
}

fn is_call_paren_at(text: &str, open_idx: usize) -> bool {
    if open_idx == 0 {
        return false;
    }
    let bytes = text.as_bytes();
    let prev = bytes[open_idx - 1];
    if !(prev.is_ascii_alphanumeric() || prev == b'_') {
        return false;
    }
    let mut start = open_idx;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    let callee = &text[start..open_idx];
    if SKIP_CALLEE_KEYWORDS.contains(&callee) {
        return false;
    }
    // Reject `preset name(params...) = ...` parameter headers on the LHS of a preset declaration.
    let before_callee = text[..start].trim_end();
    before_callee != "preset"
}

fn starts_with_any_keyword(code: &str, keywords: &[&str]) -> bool {
    keywords
        .iter()
        .any(|kw| super::starts_with_keyword(code, kw))
}

/// Formats calls and chained `.method(...)` expressions on a single normalized code line.
///
/// Returns `Some(lines)` whenever the line contains call expressions that were laid out (either
/// struct-style multi-line, chain-split, or inline-normalized), or `None` when the line should be
/// emitted by the default single-line path.
#[must_use]
pub(crate) fn format_line_calls(
    code: &str,
    base_prefix: &str,
    comment_part: &str,
    is_continuation_line: bool,
) -> Option<Vec<String>> {
    if !code.contains('(')
        || code.starts_with('|')
        || has_depth_zero_brace(code)
        || scan_paren_line(code, 0).end_paren_depth > 0
    {
        return None;
    }
    if starts_with_any_keyword(code, &SKIP_LINE_KEYWORDS) {
        return None;
    }

    let base_indent = base_prefix.chars().count();
    let chain_indent = if is_continuation_line {
        base_indent
    } else {
        base_indent + INDENT_SPACES
    };

    let (lhs_prefix_owned, rhs) = match split_top_level_assignment(code) {
        Some((lhs, rhs)) => (format!("{lhs} = "), rhs),
        None => (String::new(), code),
    };

    let dot_positions = find_chain_dot_positions(rhs);
    let mut rendered_lines = if dot_positions.is_empty() {
        let first_line_prefix_len = base_indent + lhs_prefix_owned.chars().count();
        let formatted_rhs = format_expr_calls(rhs, base_indent, first_line_prefix_len, 0);
        let full = format!("{base_prefix}{lhs_prefix_owned}{formatted_rhs}");
        full.lines().map(ToString::to_string).collect()
    } else {
        format_chained_segments(
            &lhs_prefix_owned,
            rhs,
            &dot_positions,
            base_indent,
            chain_indent,
        )
    };

    if !comment_part.is_empty()
        && let Some(last_line) = rendered_lines.last_mut()
    {
        last_line.push_str("  ");
        last_line.push_str(comment_part);
    }

    Some(rendered_lines)
}

fn format_chained_segments(
    lhs_prefix: &str,
    rhs: &str,
    dot_positions: &[usize],
    base_indent: usize,
    chain_indent: usize,
) -> Vec<String> {
    let base_pad = " ".repeat(base_indent);
    let chain_pad = " ".repeat(chain_indent);

    let mut raw_segments = Vec::with_capacity(1 + dot_positions.len());
    raw_segments.push(rhs[..dot_positions[0]].trim_end());
    for (idx, &start) in dot_positions.iter().enumerate() {
        let end = dot_positions.get(idx + 1).copied().unwrap_or(rhs.len());
        raw_segments.push(rhs[start..end].trim());
    }

    let mut split_segments = Vec::with_capacity(raw_segments.len());
    let seg0 = format_expr_calls(
        raw_segments[0],
        base_indent,
        base_indent + lhs_prefix.chars().count(),
        0,
    );
    split_segments.push(seg0);
    for &seg in &raw_segments[1..] {
        split_segments.push(format_expr_calls(seg, chain_indent, chain_indent, 0));
    }

    let any_multiline = split_segments.iter().any(|s| s.contains('\n'));
    let single_line_rhs: String = split_segments.iter().map(String::as_str).collect();
    let unsplit_width = base_indent + lhs_prefix.chars().count() + single_line_rhs.chars().count();
    let should_split_chain = any_multiline
        || dot_positions.len() >= MIN_SPLIT_CHAIN_DOTS
        || unsplit_width > MAX_LINE_WIDTH;

    if !should_split_chain {
        return alloc::vec![format!("{base_pad}{lhs_prefix}{single_line_rhs}")];
    }

    let mut out = Vec::with_capacity(split_segments.len());
    let first_block = format!("{base_pad}{lhs_prefix}{}", split_segments[0]);
    out.extend(first_block.lines().map(ToString::to_string));
    for seg in &split_segments[1..] {
        let seg_block = format!("{chain_pad}{seg}");
        out.extend(seg_block.lines().map(ToString::to_string));
    }
    out
}

fn has_depth_zero_brace(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut depth = 0usize;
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
        } else if b == b'(' || b == b'[' {
            depth += 1;
        } else if b == b')' || b == b']' {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && (b == b'{' || b == b'}') {
            return true;
        }
        i += 1;
    }
    false
}

fn split_top_level_assignment(code: &str) -> Option<(&str, &str)> {
    let bytes = code.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut depth = 0usize;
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
        } else if matches!(b, b'(' | b'[' | b'{') {
            depth += 1;
        } else if matches!(b, b')' | b']' | b'}') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && b == b'=' {
            let prev = if i > 0 { bytes[i - 1] } else { b'\0' };
            let next = bytes.get(i + 1).copied().unwrap_or(b'\0');
            if !matches!(prev, b'=' | b'!' | b'<' | b'>') && !matches!(next, b'=' | b'>') {
                let lhs = code[..i].trim();
                let rhs = code[i + 1..].trim();
                if !lhs.is_empty() && !rhs.is_empty() {
                    return Some((lhs, rhs));
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

fn find_chain_dot_positions(rhs: &str) -> Vec<usize> {
    let bytes = rhs.as_bytes();
    let mut positions = Vec::new();
    let mut depth = 0usize;
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut prev_non_ws: Option<u8> = None;
    let mut i = 0usize;

    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if triple_quote_at(bytes, i).is_some_and(|found| found.same_kind(tk)) {
                active_triple = None;
                prev_non_ws = Some(b'"');
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
                prev_non_ws = Some(q);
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
            i += 1;
            continue;
        }
        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                prev_non_ws = Some(b);
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                prev_non_ws = Some(b);
            }
            b'.' if depth == 0
                && i > 0
                && matches!(prev_non_ws, Some(b')' | b'}'))
                && is_dot_followed_by_call(bytes, i) =>
            {
                positions.push(i);
                prev_non_ws = Some(b'.');
            }
            _ => {
                if !b.is_ascii_whitespace() {
                    prev_non_ws = Some(b);
                }
            }
        }
        i += 1;
    }
    positions
}

fn is_dot_followed_by_call(bytes: &[u8], dot_idx: usize) -> bool {
    let mut j = dot_idx + 1;
    if !bytes
        .get(j)
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
    {
        return false;
    }
    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    bytes.get(j) == Some(&b'(')
}

fn format_expr_calls(
    expr: &str,
    indent_spaces: usize,
    first_line_prefix_len: usize,
    trailing_suffix_len: usize,
) -> String {
    let bytes = expr.as_bytes();
    let mut out = String::with_capacity(expr.len() + 16);
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if triple_quote_at(bytes, i).is_some_and(|found| found.same_kind(tk)) {
                out.push_str(tk.delimiter());
                active_triple = None;
                i += 3;
                continue;
            }
            if let Some(ch) = expr[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            if let Some(ch) = expr[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            out.push_str(tk.delimiter());
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'[' {
            bracket_depth += 1;
            out.push('[');
            i += 1;
            continue;
        }
        if b == b']' {
            bracket_depth = bracket_depth.saturating_sub(1);
            out.push(']');
            i += 1;
            continue;
        }
        if b == b'{' {
            brace_depth += 1;
            out.push('{');
            i += 1;
            continue;
        }
        if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            out.push('}');
            i += 1;
            continue;
        }

        if b == b'('
            && bracket_depth == 0
            && brace_depth == 0
            && is_call_paren_at(expr, i)
            && let Some(close_idx) = find_matching_rparen(expr, i)
            && !expr[close_idx + 1..].trim_start().starts_with("=>")
        {
            let inner = &expr[i + 1..close_idx];
            let raw_args = split_top_level_call_args(inner);
            if raw_args.is_empty() {
                out.push_str("()");
                i = close_idx + 1;
                continue;
            }

            let child_indent = indent_spaces + INDENT_SPACES;
            let formatted_args: Vec<String> = raw_args
                .iter()
                .map(|arg| format_expr_calls(arg, child_indent, child_indent, 0))
                .collect();

            let any_arg_multiline = formatted_args.iter().any(|a| a.contains('\n'));
            let inline_call = format!("({})", formatted_args.join(", "));
            let col_before_paren = current_line_width(&out, first_line_prefix_len);
            let rest_len = expr[close_idx + 1..].chars().count() + trailing_suffix_len;
            let single_line_width = col_before_paren + inline_call.chars().count() + rest_len;

            let should_expand = formatted_args.len() > MAX_INLINE_CALL_ARGS
                || any_arg_multiline
                || (formatted_args.len() >= 2 && single_line_width > MAX_LINE_WIDTH);

            if should_expand {
                let arg_pad = " ".repeat(child_indent);
                let close_pad = " ".repeat(indent_spaces);
                out.push_str("(\n");
                for arg in &formatted_args {
                    out.push_str(&arg_pad);
                    out.push_str(arg);
                    out.push_str(",\n");
                }
                out.push_str(&close_pad);
                out.push(')');
            } else {
                out.push_str(&inline_call);
            }

            i = close_idx + 1;
            continue;
        }

        if let Some(ch) = expr[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

fn current_line_width(out: &str, first_line_prefix_len: usize) -> usize {
    match out.rfind('\n') {
        Some(nl_idx) => out[nl_idx + 1..].chars().count(),
        None => first_line_prefix_len + out.chars().count(),
    }
}

fn find_matching_rparen(text: &str, open_idx: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = open_idx;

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
        } else if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn split_top_level_call_args(inner: &str) -> Vec<&str> {
    let bytes = inner.as_bytes();
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut start = 0usize;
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
        } else if matches!(b, b'(' | b'[' | b'{') {
            depth += 1;
        } else if matches!(b, b')' | b']' | b'}') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && b == b',' {
            let trimmed = inner[start..i].trim();
            if !trimmed.is_empty() {
                args.push(trimmed);
            }
            start = i + 1;
        }
        i += 1;
    }

    let tail = inner[start..].trim();
    if !tail.is_empty() {
        args.push(tail);
    }
    args
}

/// Returns `true` when `line` opens a struct-style `(` at end of code (only optional `//`
/// comment follows), used by `alignment::align_multiline_delimiters` to preserve 4-space struct
/// indentation.
#[must_use]
pub(crate) fn is_struct_style_open_paren(line: &str, open_char_col: usize) -> bool {
    let (code, _) = split_code_and_comment(line);
    let mut chars = code.chars();
    for _ in 0..=open_char_col {
        if chars.next().is_none() {
            return false;
        }
    }
    chars.all(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_style_open_paren_detects_trailing_comment_and_rejects_inline_args() {
        assert!(is_struct_style_open_paren(
            "preset WarmPad = PolySynth(",
            26
        ));
        assert!(is_struct_style_open_paren(
            "preset WarmPad = PolySynth(  // pad",
            26
        ));
        assert!(!is_struct_style_open_paren(
            "preset WarmPad = PolySynth(voices: 10,",
            26
        ));
    }

    #[test]
    fn split_args_ignores_trailing_comma_and_nested_commas() {
        let args =
            split_top_level_call_args("resample(PolySynth(a: 1, b: 2), dur: 1bar), size: 160ms,");
        assert_eq!(
            args,
            alloc::vec!["resample(PolySynth(a: 1, b: 2), dur: 1bar)", "size: 160ms"]
        );
    }
}
