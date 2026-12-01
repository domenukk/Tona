//! Column alignment for declarations, patterns, and blocks (SPEC.md §18 Rule 4).
//!
//! Aligns:
//! - `=` on consecutive single-line track declarations within a paragraph.
//! - Chained `.device(...)` calls indented by 4 spaces.
//! - Opening `[` on consecutive pattern calls in sections.
//! - Columns in `mix { }`, `song { }`, and `live { }` blocks.

extern crate alloc;

use alloc::{format, string::String, vec::Vec};

pub use super::song_alignment::{align_live_block, align_song_block};
use super::{
    scan::{self, TripleQuoteKind},
    song_alignment::{is_default_prop, tokenize_props_line},
};

struct DeclLine {
    line_idx: usize,
    indent: String,
    name: String,
    rhs: String,
    comment: String,
}

struct PatternCall {
    line_idx: usize,
    indent: String,
    track: String,
    rest: String,
    comment: String,
}

struct MixRow {
    track: String,
    gain: String,
    props: Vec<String>,
    comment: String,
}

enum MixLine {
    Comment(String),
    Row(MixRow),
    Empty,
}

/// Aligns `=` on consecutive single-line declarations in a paragraph and indents chained `.device(...)` calls.
#[must_use]
pub fn align_declarations_paragraph(lines: &[String]) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }

    let mut line_start_depths = Vec::with_capacity(lines.len());
    let mut line_end_depths = Vec::with_capacity(lines.len());
    let mut line_start_triple = Vec::with_capacity(lines.len());
    let mut line_end_triple = Vec::with_capacity(lines.len());
    let mut running_depth = 0isize;
    let mut in_triple: Option<TripleQuoteKind> = None;
    for line in lines {
        line_start_depths.push(running_depth);
        line_start_triple.push(in_triple.is_some());
        running_depth =
            (running_depth + count_open_close_delims_with_triple(line, &mut in_triple)).max(0);
        line_end_depths.push(running_depth);
        line_end_triple.push(in_triple.is_some());
    }

    let mut decls = Vec::new();
    let mut out = lines.to_vec();

    for (i, line) in lines.iter().enumerate() {
        if line_start_depths[i] > 0 || line_start_triple[i] {
            continue;
        }
        let (code, comment) = if line_end_triple[i] {
            (line.as_str(), "")
        } else {
            split_line_and_comment(line)
        };
        let trimmed = code.trim();
        let indent_len = code.len() - code.trim_start().len();
        let indent = code[..indent_len].to_string();

        if let Some(eq_pos) = find_assignment_eq(trimmed) {
            let name = trimmed[..eq_pos].trim();
            if is_valid_ident(name) {
                let rhs = trimmed[eq_pos + 1..].trim();
                let next_is_chained_dot = lines.get(i + 1).is_some_and(|next| {
                    let next_trim = next.trim_start();
                    line_end_depths[i] == 0
                        && !line_end_triple[i]
                        && (next_trim.starts_with('.') || next_trim.starts_with('>'))
                });
                let is_single_line_decl =
                    line_end_depths[i] == 0 && !line_end_triple[i] && !next_is_chained_dot;
                if is_single_line_decl {
                    decls.push(DeclLine {
                        line_idx: i,
                        indent,
                        name: name.to_string(),
                        rhs: rhs.to_string(),
                        comment: comment.to_string(),
                    });
                } else {
                    let formatted_code = format!("{indent}{name} = {rhs}");
                    out[i] = if comment.is_empty() {
                        formatted_code
                    } else {
                        format!("{formatted_code}  {comment}")
                    };
                }
            }
        }
    }

    // Group contiguous single-line declaration lines
    let mut chunk_start = 0;
    while chunk_start < decls.len() {
        let mut chunk_end = chunk_start + 1;
        while chunk_end < decls.len()
            && decls[chunk_end].line_idx == decls[chunk_end - 1].line_idx + 1
            && decls[chunk_end].indent == decls[chunk_start].indent
        {
            chunk_end += 1;
        }

        let chunk = &decls[chunk_start..chunk_end];
        let max_name_len = chunk.iter().map(|d| d.name.len()).fold(0usize, usize::max);
        let target_col = max_name_len + 1;

        for d in chunk {
            let padded_name = format!("{:<col$}", d.name, col = target_col);
            let formatted_code = format!("{}{padded_name}= {}", d.indent, d.rhs);
            let final_line = if d.comment.is_empty() {
                formatted_code
            } else {
                format!("{formatted_code}  {}", d.comment)
            };
            out[d.line_idx] = final_line;
        }

        chunk_start = chunk_end;
    }

    indent_chained_decl_continuations(&mut out, &line_start_depths, &line_start_triple);
    out
}

fn indent_chained_decl_continuations(
    out: &mut [String],
    line_start_depths: &[isize],
    line_start_triple: &[bool],
) {
    let mut decl_indent = String::new();
    for i in 0..out.len() {
        if line_start_depths[i] > 0 || line_start_triple[i] {
            continue;
        }
        let trimmed = out[i].trim_start();
        if trimmed.starts_with('.') || trimmed.starts_with('>') {
            out[i] = format!("{decl_indent}    {trimmed}");
        } else if !trimmed.is_empty() {
            let indent_len = out[i].len() - trimmed.len();
            decl_indent = out[i][..indent_len].to_string();
        }
    }
}

/// Aligns opening `[` on consecutive pattern calls in sections.
#[must_use]
pub fn align_pattern_lines(lines: &[String]) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }

    let mut line_start_depths = Vec::with_capacity(lines.len());
    let mut running_depth = 0isize;
    let mut in_triple: Option<TripleQuoteKind> = None;
    for line in lines {
        line_start_depths.push(running_depth);
        running_depth =
            (running_depth + count_open_close_delims_with_triple(line, &mut in_triple)).max(0);
    }

    let mut calls = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line_start_depths[i] > 0 {
            continue;
        }
        let (code, comment) = split_line_and_comment(line);
        let trimmed = code.trim();
        let indent_len = code.len() - code.trim_start().len();
        let indent = code[..indent_len].to_string();

        if let Some(bracket_idx) = trimmed.find('[') {
            let track = trimmed[..bracket_idx].trim();
            if is_valid_ident(track) && !trimmed.contains('=') {
                let rest = trimmed[bracket_idx..].to_string();
                calls.push(PatternCall {
                    line_idx: i,
                    indent,
                    track: track.to_string(),
                    rest,
                    comment: comment.to_string(),
                });
            }
        }
    }

    let mut out = lines.to_vec();

    // Group contiguous pattern calls
    let mut chunk_start = 0;
    while chunk_start < calls.len() {
        let mut chunk_end = chunk_start + 1;
        while chunk_end < calls.len()
            && calls[chunk_end].line_idx == calls[chunk_end - 1].line_idx + 1
            && calls[chunk_end].indent == calls[chunk_start].indent
        {
            chunk_end += 1;
        }

        let chunk = &calls[chunk_start..chunk_end];
        let chunk_indent = &chunk[0].indent;
        let max_indent_track_len = max_track_len_at_indent(lines, &line_start_depths, chunk_indent);
        let chunk_max_track = chunk.iter().map(|c| c.track.len()).fold(0usize, usize::max);
        let target_col = chunk_max_track.max(max_indent_track_len) + 1;

        for c in chunk {
            let padded_track = format!("{:<col$}", c.track, col = target_col);
            let formatted_code = format!("{}{padded_track}{}", c.indent, c.rest);
            let final_line = if c.comment.is_empty() {
                formatted_code
            } else {
                format!("{formatted_code}  {}", c.comment)
            };
            out[c.line_idx] = final_line;
        }

        chunk_start = chunk_end;
    }

    out
}

fn max_track_len_at_indent(
    lines: &[String],
    line_start_depths: &[isize],
    target_indent: &str,
) -> usize {
    let mut max_len = 0usize;
    for (i, line) in lines.iter().enumerate() {
        if line_start_depths.get(i).is_some_and(|&d| d > 0) {
            continue;
        }
        let (code, _) = split_line_and_comment(line);
        let trimmed = code.trim();
        let indent_len = code.len() - code.trim_start().len();
        let indent = &code[..indent_len];
        if indent != target_indent {
            continue;
        }
        if !trimmed.starts_with("//")
            && !trimmed.starts_with('#')
            && !trimmed.starts_with('.')
            && !trimmed.starts_with('>')
        {
            let first_word = trimmed.split_whitespace().next().unwrap_or("");
            let clean_word = first_word.trim_end_matches('[').trim();
            if is_valid_ident(clean_word) {
                max_len = max_len.max(clean_word.len());
            }
        }
    }
    max_len
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MultilineDelimStyle {
    /// Inline-opened `[...]` or `(...)` with tokens on the opening line: align continuation lines
    /// under `open_col + 1` (and `|` directly under `[`).
    AlignUnderOpen { open_ch: char, align_col: usize },
    /// Struct-style `(` at end of code (only optional `//` comment follows): preserve standard
    /// 4-space struct indentation (`base_indent + 4` for args, `base_indent` for closing `)`).
    PreserveStructIndent { open_ch: char },
}

impl MultilineDelimStyle {
    const fn open_ch(self) -> char {
        match self {
            Self::AlignUnderOpen { open_ch, .. } | Self::PreserveStructIndent { open_ch } => {
                open_ch
            }
        }
    }
}

/// Aligns continuation lines inside inline-opened multi-line `[...]` and `(...)` expressions
/// under `open_col + 1`, while preserving 4-space struct indentation for struct-style `(` calls.
#[must_use]
pub fn align_multiline_delimiters(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut delim_stack: Vec<MultilineDelimStyle> = Vec::new();
    let mut active_triple: Option<TripleQuoteKind> = None;

    for line in lines {
        let trimmed = line.trim_start();
        let starts_triple = trimmed.starts_with("\"\"\"") || trimmed.starts_with("'''");
        let aligned_line = if active_triple.is_some() {
            line.clone()
        } else if let Some(&style) = delim_stack.last() {
            match style {
                MultilineDelimStyle::PreserveStructIndent { .. } => line.clone(),
                MultilineDelimStyle::AlignUnderOpen { open_ch, align_col } => {
                    if trimmed.is_empty() {
                        String::new()
                    } else if starts_triple {
                        line.clone()
                    } else {
                        let prefix_spaces = if trimmed.starts_with('|') && open_ch == '[' {
                            align_col.saturating_sub(1)
                        } else {
                            align_col
                        };
                        let prefix = " ".repeat(prefix_spaces);
                        format!("{prefix}{trimmed}")
                    }
                }
            }
        } else {
            line.clone()
        };

        let chars: Vec<char> = aligned_line.chars().collect();
        let mut quote_char: Option<char> = None;
        let mut col = 0usize;
        while col < chars.len() {
            let ch = chars[col];
            if let Some(tk) = active_triple {
                if scan::triple_quote_char_at(&chars, col) == Some(tk) {
                    active_triple = None;
                    col += 3;
                    continue;
                }
                col += 1;
                continue;
            }
            if let Some(q) = quote_char {
                if ch == q && !scan::is_escaped_char_quote(&chars, col) {
                    quote_char = None;
                }
                col += 1;
                continue;
            }
            if let Some(tk) = scan::triple_quote_char_at(&chars, col) {
                active_triple = Some(tk);
                col += 3;
                continue;
            }
            if matches!(ch, '"' | '\'') && !scan::is_escaped_char_quote(&chars, col) {
                quote_char = Some(ch);
            } else if col + 1 < chars.len() && ch == '/' && chars[col + 1] == '/' {
                break;
            } else if ch == '[' {
                delim_stack.push(MultilineDelimStyle::AlignUnderOpen {
                    open_ch: '[',
                    align_col: col + 1,
                });
            } else if ch == '(' {
                if super::call_layout::is_struct_style_open_paren(&aligned_line, col) {
                    delim_stack.push(MultilineDelimStyle::PreserveStructIndent { open_ch: '(' });
                } else {
                    delim_stack.push(MultilineDelimStyle::AlignUnderOpen {
                        open_ch: '(',
                        align_col: col + 1,
                    });
                }
            } else if ch == ']' {
                if let Some(pos) = delim_stack.iter().rposition(|d| d.open_ch() == '[') {
                    delim_stack.truncate(pos);
                }
            } else if ch == ')' {
                if let Some(pos) = delim_stack.iter().rposition(|d| d.open_ch() == '(') {
                    delim_stack.truncate(pos);
                }
            } else if ch == '{' || ch == '}' {
                delim_stack.clear();
            }
            col += 1;
        }

        out.push(aligned_line);
    }

    out
}

#[must_use]
pub(crate) const fn count_open_close_delims_with_triple(
    code: &str,
    active_triple: &mut Option<TripleQuoteKind>,
) -> isize {
    scan::count_delims_with_triple(code, active_triple, false)
}

/// Aligns columns in `mix { }` block: track, gain, properties.
#[must_use]
pub fn align_mix_block(lines: &[String]) -> Vec<String> {
    let mut parsed = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            parsed.push(MixLine::Empty);
            continue;
        }
        let (code, comment) = split_line_and_comment(line);
        let code_trimmed = code.trim();
        if code_trimmed.is_empty() {
            parsed.push(MixLine::Comment(line.clone()));
            continue;
        }

        let raw_tokens = tokenize_props_line(code_trimmed);
        if raw_tokens.is_empty() {
            parsed.push(MixLine::Empty);
            continue;
        }

        let track = raw_tokens[0].clone();
        let gain = if raw_tokens.len() > 1 && is_gain_or_number(&raw_tokens[1]) {
            raw_tokens[1].clone()
        } else {
            String::new()
        };

        let start_prop_idx = if gain.is_empty() { 1 } else { 2 };
        let mut props = Vec::new();
        for tok in &raw_tokens[start_prop_idx..] {
            if !is_default_prop(tok) {
                props.push(tok.clone());
            }
        }

        parsed.push(MixLine::Row(MixRow {
            track,
            gain,
            props,
            comment: comment.to_string(),
        }));
    }

    let max_track_len = parsed
        .iter()
        .filter_map(|l| match l {
            MixLine::Row(r) => Some(r.track.len()),
            _ => None,
        })
        .fold(0usize, usize::max);

    let max_gain_len = parsed
        .iter()
        .filter_map(|l| match l {
            MixLine::Row(r) if !r.gain.is_empty() => Some(r.gain.len()),
            _ => None,
        })
        .fold(0usize, usize::max);

    let track_w = (max_track_len + 2).max(8);
    let gain_w = (max_gain_len + 1).max(8);

    let max_props_count = parsed
        .iter()
        .filter_map(|l| match l {
            MixLine::Row(r) => Some(r.props.len()),
            _ => None,
        })
        .fold(0usize, usize::max);

    let mut max_prop_w = alloc::vec![0usize; max_props_count];
    for (col, slot) in max_prop_w.iter_mut().enumerate() {
        let max_w = parsed
            .iter()
            .filter_map(|l| match l {
                MixLine::Row(r) if r.props.len() > col + 1 => Some(r.props[col].len()),
                _ => None,
            })
            .fold(0usize, usize::max);
        *slot = if max_w > 0 { max_w + 2 } else { 0 };
    }

    let mut out = Vec::new();
    for l in parsed {
        match l {
            MixLine::Empty => out.push(String::new()),
            MixLine::Comment(c) => out.push(format!("    {c}")),
            MixLine::Row(r) => {
                let code_part = if r.props.is_empty() {
                    if r.gain.is_empty() {
                        format!("    {}", r.track)
                    } else {
                        format!("    {:<track_w$}{}", r.track, r.gain)
                    }
                } else {
                    let mut props_part = String::new();
                    for (idx, prop) in r.props.iter().enumerate() {
                        if idx < r.props.len() - 1 && max_prop_w[idx] > 0 {
                            let pad = max_prop_w[idx].saturating_sub(prop.len()).max(2);
                            props_part.push_str(prop);
                            for _ in 0..pad {
                                props_part.push(' ');
                            }
                        } else if idx < r.props.len() - 1 {
                            props_part.push_str(prop);
                            props_part.push_str("  ");
                        } else {
                            props_part.push_str(prop);
                        }
                    }

                    if r.gain.is_empty() {
                        format!("    {:<track_w$}{props_part}", r.track)
                    } else {
                        format!("    {:<track_w$}{:<gain_w$}{props_part}", r.track, r.gain)
                    }
                };
                if r.comment.is_empty() {
                    out.push(code_part);
                } else {
                    out.push(format!("{code_part}  {}", r.comment));
                }
            }
        }
    }

    out
}

fn is_gain_or_number(s: &str) -> bool {
    s.strip_suffix(".db").is_some()
        || s.strip_suffix("db").is_some()
        || s.parse::<f64>().is_ok()
        || s.starts_with('+')
        || s.starts_with('-')
}

pub(crate) fn is_pos_token(s: &str) -> bool {
    s.parse::<f64>().is_ok_and(|n| n >= 0.0)
}

fn find_assignment_eq(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if scan::triple_quote_at(bytes, i) == Some(tk) {
                active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !scan::is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = scan::triple_quote_at(bytes, i) {
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !scan::is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        } else if b == b'=' {
            let prev = if i > 0 { bytes[i - 1] } else { b'\0' };
            let next = bytes.get(i + 1).copied().unwrap_or(b'\0');
            if prev != b'='
                && prev != b'!'
                && prev != b'<'
                && prev != b'>'
                && next != b'='
                && next != b'>'
            {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

pub(crate) fn split_line_and_comment(line: &str) -> (&str, &str) {
    scan::split_code_and_comment(line)
}

pub(crate) fn is_valid_ident(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
}
