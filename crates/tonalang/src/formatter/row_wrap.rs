//! Wrapping of pattern rows wider than the canonical line limit (`SPEC.md` §18 Rule 3).
//!
//! A row that fits in [`MAX_LINE_WIDTH`] columns is never touched. A wider row is split at beat
//! boundaries, the two-space gaps between beat groups:
//!
//! - Rows on a step grid use the coarsest even split that fits: two halves of the bar first, then
//!   quarters, down to one beat group per line. Every bar of a multi-bar pattern uses the same
//!   split (see [`super::bar_align`]). When no split fits, the one that overflows the limit by
//!   the fewest columns is used.
//! - A single row whose step lengths are not known from its text (`Fm9:1bar`) has no grid and is
//!   filled greedily, as many beat groups per line as fit.
//!
//! The first chunk stays on the opening line, every further chunk starts under the first step,
//! and the closing ` ]` with its suffix stays on the last line. A wrapped single row is written
//! with spaced brackets (`[ ... ]`), which is how [`super::row_join`] recognises it again:
//!
//! ```text
//! hats = [ C5@0.84 C5@0.7 C5@0.92 C5@0.74  C5@0.82 C5@0.7 C5@0.94 C5@0.76
//!          C5@0.84 C5@0.7 C5@0.92 C5@0.74  C5@0.86 C5@0.74 C5@0.94 C5@0.8 ] * 4
//! ```
//!
//! A beat group is never split, so a group that alone is wider than the limit stays as it is.

extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use core::ops::Range;

use super::{
    bar_align::{BEAT_GAP, MULTIBAR_CLOSE, MULTIBAR_OPEN, STEP_GAP},
    call_layout::MAX_LINE_WIDTH,
    pattern::{known_step_length, tokenize_pattern_inner},
    row_join::is_rejoinable_row_code,
    scan::{self, TripleQuoteKind, split_code_and_comment},
};

/// Bar line token; a row that still contains one is not a single row.
const BAR_LINE_TOKEN: &str = "|";
/// Operator that starts an operand line of a wrapped concatenation (`+ [...]`).
const CONCAT_OPERATOR: char = '+';
/// Gap between a code line and its trailing `//` comment.
const COMMENT_GAP: &str = "  ";

/// Returns the width of `text` in columns.
#[must_use]
pub(super) fn display_width(text: &str) -> usize {
    text.chars().count()
}

/// Returns by how many columns the code line `code` exceeds the canonical limit.
#[must_use]
pub(super) fn overflow_columns(code: &str) -> usize {
    display_width(code).saturating_sub(MAX_LINE_WIDTH)
}

/// Picks how many beat groups share one line: the coarsest even split of `max_groups` groups
/// (all, half, quarter, ... one) with the smallest overflow.
///
/// `overflow` reports the summed [`overflow_columns`] of all lines for a candidate group count.
#[must_use]
pub(super) fn choose_groups_per_line(
    max_groups: usize,
    overflow: impl Fn(usize) -> usize,
) -> usize {
    let mut best_groups = max_groups;
    let mut best_overflow = overflow(max_groups);
    let mut groups = max_groups;
    while best_overflow > 0 && groups > 1 {
        groups = groups.div_ceil(2);
        let candidate_overflow = overflow(groups);
        if candidate_overflow < best_overflow {
            best_groups = groups;
            best_overflow = candidate_overflow;
        }
    }
    best_groups
}

/// Returns the token index range of every beat group, given which tokens start a group.
#[must_use]
pub(super) fn group_ranges(group_starts: &[bool]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (idx, &starts_group) in group_starts.iter().enumerate() {
        match ranges.last_mut() {
            Some(open) if !starts_group => open.end = idx + 1,
            _ => ranges.push(idx..idx + 1),
        }
    }
    ranges
}

/// Returns the token index range of every line when `groups_per_line` beat groups share a line.
#[must_use]
pub(super) fn line_ranges(groups: &[Range<usize>], groups_per_line: usize) -> Vec<Range<usize>> {
    groups
        .chunks(groups_per_line.max(1))
        .filter_map(|chunk| Some(chunk.first()?.start..chunk.last()?.end))
        .collect()
}

/// Writes the tokens of `range` with one space inside a beat group and two between groups.
#[must_use]
pub(super) fn render_token_range(
    tokens: &[String],
    group_starts: &[bool],
    range: Range<usize>,
) -> String {
    let mut out = String::new();
    for idx in range.clone() {
        if idx > range.start {
            let starts_group = group_starts.get(idx).copied() == Some(true);
            out.push_str(if starts_group { BEAT_GAP } else { STEP_GAP });
        }
        if let Some(token) = tokens.get(idx) {
            out.push_str(token);
        }
    }
    out
}

/// One over-wide line that holds a single complete `[...]` pattern row.
struct SingleRow<'a> {
    /// Code before the opening `[`.
    head: &'a str,
    /// Code after the closing `]` (`* 2`, `/8`, `.vel(...)`).
    suffix: &'a str,
    /// Step tokens of the row.
    tokens: Vec<String>,
    /// Which tokens start a beat group.
    group_starts: Vec<bool>,
    /// Every step has a length known from its text, so the row sits on a step grid.
    has_step_grid: bool,
}

impl SingleRow<'_> {
    /// Column of the first step once the row is written with spaced brackets.
    fn step_column(&self) -> usize {
        display_width(self.head) + MULTIBAR_OPEN.len()
    }

    /// Writes the row with one line per entry of `ranges`.
    fn render(&self, ranges: &[Range<usize>]) -> Vec<String> {
        let indent = " ".repeat(self.step_column());
        let last = ranges.len().saturating_sub(1);
        ranges
            .iter()
            .enumerate()
            .map(|(line_idx, range)| {
                let steps = render_token_range(&self.tokens, &self.group_starts, range.clone());
                let lead = if line_idx == 0 {
                    format!("{}{MULTIBAR_OPEN}", self.head)
                } else {
                    indent.clone()
                };
                if line_idx == last {
                    format!("{lead}{steps}{MULTIBAR_CLOSE}{}", self.suffix)
                } else {
                    format!("{lead}{steps}")
                }
            })
            .collect()
    }

    /// Fills each line with as many chunks as fit; a chunk never shares a line it overflows.
    fn greedy_line_ranges(&self, groups: &[Range<usize>]) -> Vec<Range<usize>> {
        let step_column = self.step_column();
        let closing_width = MULTIBAR_CLOSE.len() + display_width(self.suffix);
        let last = groups.len().saturating_sub(1);
        let mut lines: Vec<Range<usize>> = Vec::new();
        let mut line_width = step_column;
        for (group_idx, group) in groups.iter().enumerate() {
            let steps = render_token_range(&self.tokens, &self.group_starts, group.clone());
            let group_width = display_width(&steps);
            let reserved = if group_idx == last { closing_width } else { 0 };
            let sep_len = if self.group_starts.get(group.start) == Some(&true) {
                BEAT_GAP.len()
            } else {
                STEP_GAP.len()
            };
            let joined_width = line_width + sep_len + group_width;
            match lines.last_mut() {
                Some(open) if joined_width + reserved <= MAX_LINE_WIDTH => {
                    open.end = group.end;
                    line_width = joined_width;
                }
                _ => {
                    lines.push(group.clone());
                    line_width = step_column + group_width;
                }
            }
        }
        lines
    }

    /// Returns the wrapped lines of the row, or `None` when it stays on one line.
    fn wrap(&self) -> Option<Vec<String>> {
        let groups = group_ranges(&self.group_starts);
        let ranges = if self.has_step_grid {
            let overflow = |groups_per_line: usize| {
                self.render(&line_ranges(&groups, groups_per_line))
                    .iter()
                    .map(|line| overflow_columns(line))
                    .sum()
            };
            let groups_per_line = choose_groups_per_line(groups.len(), overflow);
            line_ranges(&groups, groups_per_line)
        } else {
            let by_group = self.greedy_line_ranges(&groups);
            let needs_token_wrap = by_group.len() <= 1
                || self
                    .render(&by_group)
                    .iter()
                    .any(|line| overflow_columns(line) > 0);
            if needs_token_wrap {
                let single_tokens: Vec<Range<usize>> =
                    (0..self.tokens.len()).map(|idx| idx..idx + 1).collect();
                self.greedy_line_ranges(&single_tokens)
            } else {
                by_group
            }
        };
        (ranges.len() > 1).then(|| self.render(&ranges))
    }
}

/// Returns `true` when the byte before a `[` makes it a postfix index or slice (`a[0]`).
const fn is_postfix_open(prev: u8) -> bool {
    prev.is_ascii_alphanumeric() || matches!(prev, b'_' | b')' | b']')
}

/// Returns `true` when `head` (the code before `[`) is just a name (`lead`, `drums.snare`) or
/// the `+` of a wrapped concatenation, an optional `=` and opening parentheses, so the pattern
/// is the first operand of its line.
fn is_leading_pattern_head(head: &str) -> bool {
    let subject = head.trim_start();
    let after_subject = subject.strip_prefix(CONCAT_OPERATOR).unwrap_or_else(|| {
        subject.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
    });
    after_subject.len() < subject.len()
        && after_subject.ends_with([' ', '('])
        && after_subject.chars().all(|c| matches!(c, ' ' | '=' | '('))
        && after_subject.matches('=').count() <= 1
}

/// Returns the byte index of the `]` that closes the `[` at `open`.
fn matching_close(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

/// Returns `true` when `suffix` (the code after the closing `]`) holds another pattern at the
/// same nesting level, as in a concatenation `[a] + [b]`; such lines are not wrapped.
fn has_sibling_pattern(suffix: &str) -> bool {
    let bytes = suffix.as_bytes();
    let mut paren_depth = 0isize;
    for (idx, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => paren_depth += 1,
            b')' => paren_depth -= 1,
            b'[' if paren_depth <= 0 => {
                let is_postfix = idx
                    .checked_sub(1)
                    .and_then(|prev| bytes.get(prev))
                    .is_none_or(|&prev| is_postfix_open(prev));
                if !is_postfix {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Parses the comment-free code line `code` as a single over-wide pattern row.
fn parse_single_row(code: &str) -> Option<SingleRow<'_>> {
    if overflow_columns(code) == 0 || !is_rejoinable_row_code(code, 0) {
        return None;
    }
    let open = code.find('[')?;
    let head = &code[..open];
    if !is_leading_pattern_head(head) {
        return None;
    }
    let close = matching_close(code, open)?;
    let inner = &code[open + 1..close];
    let suffix = &code[close + 1..];
    if has_sibling_pattern(suffix) {
        return None;
    }
    let (pattern_tokens, _) = tokenize_pattern_inner(inner);
    if pattern_tokens.is_empty() || pattern_tokens.iter().any(|t| t.text == BAR_LINE_TOKEN) {
        return None;
    }
    let has_step_grid = pattern_tokens
        .iter()
        .all(|t| known_step_length(&t.text).is_some());
    let group_starts: Vec<bool> = pattern_tokens
        .iter()
        .enumerate()
        .map(|(idx, t)| idx == 0 || t.preceding_double_space)
        .collect();
    let tokens: Vec<String> = pattern_tokens.into_iter().map(|t| t.text).collect();
    // Wrapping may only change white space: the row must already be in canonical spacing.
    if render_token_range(&tokens, &group_starts, 0..tokens.len()) != inner {
        return None;
    }
    Some(SingleRow {
        head,
        suffix,
        tokens,
        group_starts,
        has_step_grid,
    })
}

/// Wraps `line` when it is a stand-alone single pattern row wider than the limit.
fn wrap_single_row_line(line: &str) -> Option<Vec<String>> {
    let (code, comment) = split_code_and_comment(line);
    let mut wrapped = parse_single_row(code.trim_end())?.wrap()?;
    if !comment.is_empty()
        && let Some(last_line) = wrapped.last_mut()
    {
        last_line.push_str(COMMENT_GAP);
        last_line.push_str(comment);
    }
    Some(wrapped)
}

/// Wraps every stand-alone single-row pattern line that is wider than the canonical limit.
///
/// Lines inside a multi-line `(...)` or `[...]` expression or a triple-quoted string, lines with
/// several patterns (`[a] + [b]`), and patterns that are not the first operand of their line
/// (call arguments, later concatenation operands) are left as they are.
#[must_use]
pub(super) fn wrap_wide_single_row_patterns(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut open_delims = 0isize;

    for line in lines {
        let starts_nested = open_delims > 0 || active_triple.is_some();
        let net_delims = scan::count_delims_with_triple(line, &mut active_triple, false);
        open_delims = (open_delims + net_delims).max(0);
        let is_stand_alone = !starts_nested && net_delims == 0 && active_triple.is_none();
        let wrapped = if is_stand_alone {
            wrap_single_row_line(line)
        } else {
            None
        };
        match wrapped {
            Some(parts) => out.extend(parts),
            None => out.push(line.clone()),
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_coarsest_even_split_with_the_smallest_overflow() {
        assert_eq!(choose_groups_per_line(4, |_| 0), 4);
        assert_eq!(
            choose_groups_per_line(4, |groups| usize::from(groups > 2)),
            2
        );
        assert_eq!(
            choose_groups_per_line(4, |groups| usize::from(groups > 1)),
            1
        );
        // No split helps: keep the row whole.
        assert_eq!(choose_groups_per_line(4, |_| 1), 4);
        assert_eq!(
            choose_groups_per_line(3, |groups| usize::from(groups > 2)),
            2
        );
        // Nothing fits: the finest split overflows least.
        assert_eq!(choose_groups_per_line(4, |groups| groups), 1);
    }

    #[test]
    fn recognises_heads_whose_pattern_is_the_first_operand() {
        for head in ["lead = ", "    drums.snare ", "bass ((", "     + ", "x = ("] {
            assert!(is_leading_pattern_head(head), "{head:?}");
        }
        for head in ["bass.follow(harmony, ", "x = (theme + ", "arr", ""] {
            assert!(!is_leading_pattern_head(head), "{head:?}");
        }
    }

    #[test]
    fn groups_tokens_by_their_group_starts() {
        let starts = [true, false, true, false, false];
        assert_eq!(group_ranges(&starts), [0..2, 2..5]);
        assert_eq!(line_ranges(&group_ranges(&starts), 1), [0..2, 2..5]);
        assert_eq!(
            line_ranges(&group_ranges(&starts), 2).as_slice(),
            std::slice::from_ref(&(0..5))
        );
        let tokens: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
        assert_eq!(render_token_range(&tokens, &starts, 1..4), "b  c d");
    }
}
