//! Re-joining of pattern rows that are wrapped over several source lines (`SPEC.md` §18 Rule 3).
//!
//! A line break inside a bar carries no meaning, so a continuation line inside `[...]` that does
//! not start with a bar line `|` belongs to the row above it. Two kinds of blocks are joined back
//! into one logical row per bar before they are laid out again by [`super::row_wrap`]:
//!
//! - Blocks the formatter wrapped itself. They open with `[` followed by a space, which the
//!   formatter writes only for multi-line patterns:
//!
//!   ```text
//!   lead = [ E5@0.86 ~ G5@0.8 A5@0.82  B5@0.9 ~ A5@0.78 G5@0.76
//!            E5@0.84 ~ D5@0.74 E5@0.78  G5@0.88 ~ ~ _ ]
//!   ```
//!
//! - Hand-wrapped blocks (`name = [` on its own line, or `[C3 ...` with continuation lines) that
//!   still have a line wider than the limit after formatting.
//!
//! A hand-wrapped block whose lines all fit is never joined, so it keeps the layout its author
//! chose. Rows that contain string literals, braces or comma-separated list items are left alone,
//! and so are rows separated from their continuation by a comment or a blank line.

extern crate alloc;

use alloc::{string::String, vec::Vec};

use super::{
    bar_align::BEAT_GAP,
    call_layout::MAX_LINE_WIDTH,
    scan::{TripleQuoteKind, is_escaped_quote, triple_quote_at},
};

/// Bar line that starts a new row inside a multi-bar pattern.
const BAR_LINE: char = '|';
/// Opening delimiter of a pattern.
const PATTERN_OPEN: char = '[';
/// Closing delimiter of a pattern.
const PATTERN_CLOSE: char = ']';
/// Byte that follows the opening `[` of a pattern the formatter wrapped over several lines.
const WRAPPED_OPEN_MARK: u8 = b' ';
/// Line separator of formatted source text.
const LINE_BREAK: &str = "\n";

/// Which multi-line pattern blocks get their wrapped rows joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowJoinPolicy {
    /// Blocks the formatter wrapped itself (opening `[` followed by a space).
    FormatterWrapped,
    /// Hand-wrapped blocks that have a line wider than the canonical limit.
    OverwideHandWrapped,
}

/// What one source line means for row joining.
struct RowLineScan {
    /// Open `[` depth after the line.
    end_depth: usize,
    /// Width in columns of the line without its `//` comment.
    code_width: usize,
    /// The line has code before any `//` comment.
    has_code: bool,
    /// The line ends in a `//` comment.
    has_comment: bool,
    /// The line holds a string literal, a brace or a list comma and is never joined.
    is_opaque: bool,
    /// The code starts with a bar line `|`.
    starts_with_bar_line: bool,
    /// The code starts with the closing `]` and a comment follows, which keeps the line apart.
    is_commented_close: bool,
    /// The outermost `[` left open by the line is followed by a space and a step.
    opens_formatter_wrapped: bool,
}

impl RowLineScan {
    /// Returns `true` when the line continues the row above it.
    const fn is_continuation_chunk(&self) -> bool {
        self.has_code && !self.is_opaque && !self.starts_with_bar_line && !self.is_commented_close
    }

    /// Returns `true` when a following continuation line may be appended to this line.
    const fn accepts_continuation(&self) -> bool {
        self.end_depth > 0 && self.has_code && !self.is_opaque && !self.has_comment
    }
}

/// Scans `line`, which starts at pattern depth `start_depth`, updating `active_triple`.
fn scan_row_line(
    line: &str,
    start_depth: usize,
    active_triple: &mut Option<TripleQuoteKind>,
) -> RowLineScan {
    let bytes = line.as_bytes();
    let mut depth = start_depth;
    let mut paren_depth = 0usize;
    // Parenthesis depth at which each open `[` started; a comma at that depth separates list
    // items, a comma deeper down belongs to a call such as `x(3, 8)`.
    let mut bracket_paren_bases: Vec<usize> = alloc::vec![0; start_depth];
    let mut outermost_open: Option<usize> = None;
    let mut quote_char: Option<u8> = None;
    let mut is_opaque = active_triple.is_some();
    let mut code_end = bytes.len();
    let mut i = 0usize;

    while i < bytes.len() {
        if let Some(kind) = *active_triple {
            if triple_quote_at(bytes, i).is_some_and(|found| found.same_kind(kind)) {
                *active_triple = None;
                i += kind.delimiter().len();
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(quote) = quote_char {
            if bytes[i] == quote && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(kind) = triple_quote_at(bytes, i) {
            *active_triple = Some(kind);
            is_opaque = true;
            i += kind.delimiter().len();
            continue;
        }
        match bytes[i] {
            b'"' | b'\'' if !is_escaped_quote(bytes, i) => {
                quote_char = Some(bytes[i]);
                is_opaque = true;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                code_end = i;
                break;
            }
            b'[' => {
                if depth == 0 {
                    outermost_open = Some(i);
                }
                depth += 1;
                bracket_paren_bases.push(paren_depth);
            }
            b']' => {
                depth = depth.saturating_sub(1);
                bracket_paren_bases.truncate(depth);
            }
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'{' | b'}' => {
                is_opaque = true;
                depth = 0;
                bracket_paren_bases.clear();
            }
            b',' if bracket_paren_bases.last() == Some(&paren_depth) => is_opaque = true,
            _ => {}
        }
        i += 1;
    }

    let code = line[..code_end].trim_end();
    let has_comment = code_end < bytes.len();
    let opens_formatter_wrapped = depth > 0
        && outermost_open.is_some_and(|open| {
            bytes.get(open + 1) == Some(&WRAPPED_OPEN_MARK) && open + 2 < code.len()
        });
    RowLineScan {
        end_depth: depth,
        code_width: code.chars().count(),
        has_code: !code.trim_start().is_empty(),
        has_comment,
        is_opaque,
        starts_with_bar_line: code.trim_start().starts_with(BAR_LINE),
        is_commented_close: has_comment && code.trim_start().starts_with(PATTERN_CLOSE),
        opens_formatter_wrapped,
    }
}

/// Returns `true` when a row whose code is `code` (starting at pattern depth `start_depth`) is
/// joined back together after it has been wrapped, so wrapping it keeps formatting idempotent.
#[must_use]
pub(super) fn is_rejoinable_row_code(code: &str, start_depth: usize) -> bool {
    let mut active_triple = None;
    let scan = scan_row_line(code, start_depth, &mut active_triple);
    !scan.is_opaque && active_triple.is_none()
}

/// Appends the continuation line `chunk_line` to `row`, separated like two beat groups.
fn append_chunk(row: &mut String, chunk_line: &str) {
    let chunk = chunk_line.trim();
    row.truncate(row.trim_end().len());
    if !row.ends_with(PATTERN_OPEN) && !chunk.starts_with(PATTERN_CLOSE) {
        row.push_str(BEAT_GAP);
    }
    row.push_str(chunk);
}

/// Appends the lines of one pattern block to `out`, joining each continuation line that does not
/// start with `|` onto its row.
fn push_joined_block(out: &mut Vec<String>, block: &[&str], scans: &[RowLineScan]) {
    let mut row_accepts_continuation = false;
    for (line, scan) in block.iter().zip(scans) {
        let open_row = out
            .last_mut()
            .filter(|_| row_accepts_continuation && scan.is_continuation_chunk());
        if let Some(row) = open_row {
            append_chunk(row, line);
            row_accepts_continuation = scan.end_depth > 0 && !scan.has_comment;
        } else {
            out.push(String::from(*line));
            row_accepts_continuation = scan.accepts_continuation();
        }
    }
}

/// Returns `true` when `policy` selects the block whose lines scanned to `scans`.
fn policy_selects_block(policy: RowJoinPolicy, scans: &[RowLineScan]) -> bool {
    let is_formatter_wrapped = scans
        .first()
        .is_some_and(|open_line| open_line.opens_formatter_wrapped);
    match policy {
        RowJoinPolicy::FormatterWrapped => is_formatter_wrapped,
        RowJoinPolicy::OverwideHandWrapped => {
            !is_formatter_wrapped && scans.iter().any(|scan| scan.code_width > MAX_LINE_WIDTH)
        }
    }
}

/// Joins the wrapped rows of every multi-line pattern block that `policy` selects.
fn join_selected_blocks(lines: &[&str], policy: RowJoinPolicy) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut start = 0usize;

    while let Some(open_line) = lines.get(start) {
        let mut scans = alloc::vec![scan_row_line(open_line, 0, &mut active_triple)];
        let mut end = start + 1;
        while let Some(line) = lines.get(end)
            && let Some(depth) = scans.last().map(|scan| scan.end_depth)
            && depth > 0
        {
            scans.push(scan_row_line(line, depth, &mut active_triple));
            end += 1;
        }
        let block = &lines[start..end];
        if block.len() > 1 && policy_selects_block(policy, &scans) {
            push_joined_block(&mut out, block, &scans);
        } else {
            out.extend(block.iter().map(|line| String::from(*line)));
        }
        start = end;
    }

    out
}

/// Joins the rows of every pattern block that the formatter wrapped itself, so the rest of the
/// formatter sees one line per bar whatever the block looked like before.
#[must_use]
pub(super) fn join_formatter_wrapped_rows(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    join_selected_blocks(&lines, RowJoinPolicy::FormatterWrapped)
}

/// Joins the rows of every hand-wrapped pattern block of the formatted text `formatted` that has
/// a line wider than the limit. Returns `None` when there is no such block to join.
#[must_use]
pub(super) fn join_overwide_hand_wrapped_blocks(formatted: &str) -> Option<String> {
    let lines: Vec<&str> = formatted.lines().collect();
    let joined = join_selected_blocks(&lines, RowJoinPolicy::OverwideHandWrapped);
    (joined.len() < lines.len()).then(|| {
        let mut text = joined.join(LINE_BREAK);
        text.push_str(LINE_BREAK);
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_rows_of_formatter_wrapped_blocks_only() {
        assert_eq!(
            join_formatter_wrapped_rows(
                "lead = [ a b\n         c d\n       | e f\n         g h ]/8"
            ),
            ["lead = [ a b  c d", "       | e f  g h ]/8"]
        );
        let hand_wrapped = "lead = [\n        a b\n        c d\n        ]/8";
        assert_eq!(
            join_formatter_wrapped_rows(hand_wrapped),
            hand_wrapped.lines().collect::<Vec<_>>()
        );
    }

    #[test]
    fn keeps_rows_apart_across_comments_blank_lines_and_opaque_content() {
        for source in [
            "lead = [ a b  // first half\n         c d ]",
            "lead = [ a b\n\n         c d ]",
            "notes = [ C3, D3,\n          E3 ]",
            "lead = [ a b\n         \"la\" d ]",
        ] {
            assert_eq!(
                join_formatter_wrapped_rows(source),
                source.lines().collect::<Vec<_>>()
            );
        }
        assert_eq!(
            join_formatter_wrapped_rows("hats = [ x(3, 8) _\n         x _ ]"),
            ["hats = [ x(3, 8) _  x _ ]"]
        );
    }

    #[test]
    fn joins_hand_wrapped_blocks_only_when_a_line_is_too_wide() {
        let narrow = "lead = [\n        a b\n       | c d\n        ]\n";
        assert_eq!(join_overwide_hand_wrapped_blocks(narrow), None);
        let wide_step = "x@0.5 ".repeat(MAX_LINE_WIDTH);
        let wide = alloc::format!("lead = [\n        {wide_step}\n        a b\n        ]\n");
        let joined = alloc::format!("lead = [{}  a b]\n", wide_step.trim_end());
        assert_eq!(join_overwide_hand_wrapped_blocks(&wide), Some(joined));
    }
}
