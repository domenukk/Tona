//! Multi-line layout for long top-level pattern concatenations (`SPEC.md` §18 Rule 3).
//!
//! A top-level binding `name = a + b + c` that is wider than [`MAX_LINE_WIDTH`] is written one
//! operand per line with each `+` directly under the `=`, so the operands (usually one bar each)
//! line up in a column:
//!
//! ```text
//! hook = [D5 _ A4 D5  _ F5 E5 D5]
//!      + [A4 _ _ F4  A4 _ D5 _]
//! ```
//!
//! Formatting joins such continuation lines back into one logical line first, so the layout is
//! idempotent and a concatenation that fits on one line is always written on one line.

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{call_layout::MAX_LINE_WIDTH, scan::split_code_and_comment};

/// Binary concatenation operator that starts a continuation line.
const CONCAT_OPERATOR: u8 = b'+';
/// Concatenation operator with its canonical surrounding spaces.
const SPACED_CONCAT_OPERATOR: &str = " + ";
/// Prefix of a continuation line (`+ operand`).
const CONTINUATION_PREFIX: &str = "+ ";

/// Top-level structure of one comment-free, quote-free code line.
struct TopLevelScan {
    /// Byte offset of the first depth-0 binding `=`.
    binding_eq: Option<usize>,
    /// Byte offsets of every depth-0 ` + ` (offset of the leading space).
    concat_ops: Vec<usize>,
}

/// Scans `code` for its depth-0 binding `=` and depth-0 ` + ` operators.
///
/// Returns `None` when the line has unbalanced delimiters or contains string literals, in which
/// case it is never joined or split.
fn scan_top_level(code: &str) -> Option<TopLevelScan> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut binding_eq = None;
    let mut concat_ops = Vec::new();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' | b'\'' => return None,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b'=' if depth == 0 && binding_eq.is_none() => {
                let prev = i.checked_sub(1).map(|p| bytes[p]);
                let next = bytes.get(i + 1).copied();
                let is_comparison = matches!(prev, Some(b'=' | b'!' | b'<' | b'>'))
                    || matches!(next, Some(b'=' | b'>'));
                if !is_comparison {
                    binding_eq = Some(i);
                }
            }
            CONCAT_OPERATOR
                if depth == 0
                    && i > 0
                    && bytes[i - 1] == b' '
                    && bytes.get(i + 1) == Some(&b' ') =>
            {
                concat_ops.push(i - 1);
            }
            _ => {}
        }
    }
    (depth == 0).then_some(TopLevelScan {
        binding_eq,
        concat_ops,
    })
}

/// Returns `true` when `line` is a `+ operand` continuation of the statement above it.
#[must_use]
pub(super) fn is_concat_continuation(line: &str) -> bool {
    let (code, comment) = split_code_and_comment(line.trim());
    comment.is_empty() && code.starts_with(CONTINUATION_PREFIX) && scan_top_level(code).is_some()
}

/// Returns `true` when `line` ends in a dangling `+`, so the next line continues it.
#[must_use]
pub(super) fn has_trailing_concat_operator(line: &str) -> bool {
    let (code, comment) = split_code_and_comment(line.trim());
    let code = code.trim_end();
    comment.is_empty() && code.ends_with(" +") && code.len() > 2
}

/// Returns `true` when `line` is an unindented binding that concatenation lines may continue.
fn is_joinable_binding_head(line: &str) -> bool {
    if line.starts_with([' ', '\t']) {
        return false;
    }
    let (code, comment) = split_code_and_comment(line);
    let code = code.trim_end();
    if !comment.is_empty() || code.is_empty() {
        return false;
    }
    let scan_target = code.strip_suffix(" +").unwrap_or(code);
    scan_top_level(scan_target).is_some_and(|scan| scan.binding_eq.is_some())
}

/// Joins `+ operand` continuation lines (and lines after a dangling `+`) onto their top-level
/// binding so the per-line formatter sees one logical statement.
#[must_use]
pub(super) fn join_concat_continuations(lines: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for line in lines {
        let joined = out.last().and_then(|head| {
            if !is_joinable_binding_head(head) {
                return None;
            }
            let head_code = head.trim_end();
            let tail = line.trim();
            let should_join = is_concat_continuation(tail)
                || (has_trailing_concat_operator(head_code)
                    && !tail.is_empty()
                    && !tail.starts_with("//")
                    && scan_top_level(tail).is_some());
            should_join.then(|| format!("{head_code} {tail}"))
        });
        match joined {
            Some(merged) => {
                if let Some(last) = out.last_mut() {
                    *last = merged;
                }
            }
            None => out.push(line),
        }
    }
    out
}

/// Splits one over-wide top-level `name = a + b + ...` line into one operand per line.
fn split_concat_line(line: &str) -> Option<Vec<String>> {
    if line.starts_with([' ', '\t']) || line.chars().count() <= MAX_LINE_WIDTH {
        return None;
    }
    let (code, comment) = split_code_and_comment(line);
    if !comment.is_empty() {
        return None;
    }
    let scan = scan_top_level(code)?;
    let eq_idx = scan.binding_eq?;
    let ops: Vec<usize> = scan
        .concat_ops
        .into_iter()
        .filter(|&op| op > eq_idx)
        .collect();
    if ops.is_empty() {
        return None;
    }
    let pad = " ".repeat(code[..eq_idx].chars().count());
    let mut out = Vec::with_capacity(ops.len() + 1);
    out.push(code[..ops[0]].trim_end().to_string());
    for (idx, &op) in ops.iter().enumerate() {
        let start = op + SPACED_CONCAT_OPERATOR.len();
        let end = ops.get(idx + 1).copied().unwrap_or(code.len());
        let operand = code[start..end].trim();
        out.push(format!("{pad}{CONTINUATION_PREFIX}{operand}"));
    }
    Some(out)
}

/// Writes every over-wide top-level concatenation one operand per line.
#[must_use]
pub(super) fn split_long_concat_lines(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        match split_concat_line(&line) {
            Some(parts) => out.extend(parts),
            None => out.push(line),
        }
    }
    out
}
