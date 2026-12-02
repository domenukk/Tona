//! Per-author selective text undo/redo with exact UTF-8 Span-OT rebasing (`P0-3`).
//!
//! When collaborating in a multi-user room, remote peer edits arrive via `load_script`
//! (`is_remote: true`). Recording local edits as minimal UTF-8 byte spans and rebasing
//! them across remote edits ensures `Ctrl+Z` / `Ctrl+Shift+Z` reverts *only* the local
//! author's own mutations without rolling back or clobbering concurrent peer edits.

use alloc::{string::String, vec::Vec};

const MAX_SELECTIVE_UNDO_ENTRIES: usize = 128;
const MAX_LCS_DIFF_LINES: usize = 512;

/// Minimal UTF-8 char-boundary diff between two document strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinimalUtf8TextDiff {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub old_text: String,
    pub new_text: String,
}

/// Computes a minimal UTF-8 char-boundary-aligned diff `(start_byte, old_end_byte, old_text, new_text)`.
#[must_use]
pub fn compute_minimal_utf8_text_diff(prev: &str, next: &str) -> Option<MinimalUtf8TextDiff> {
    if prev == next {
        return None;
    }
    let prev_bytes = prev.as_bytes();
    let next_bytes = next.as_bytes();
    let min_len = prev_bytes.len().min(next_bytes.len());
    let mut prefix = 0;
    while prefix < min_len && prev_bytes[prefix] == next_bytes[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!prev.is_char_boundary(prefix) || !next.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let mut suffix = 0;
    while suffix < (prev_bytes.len() - prefix)
        && suffix < (next_bytes.len() - prefix)
        && prev_bytes[prev_bytes.len() - 1 - suffix] == next_bytes[next_bytes.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && (!prev.is_char_boundary(prev_bytes.len() - suffix)
            || !next.is_char_boundary(next_bytes.len() - suffix))
    {
        suffix -= 1;
    }
    let old_end = prev_bytes.len() - suffix;
    let new_end = next_bytes.len() - suffix;
    Some(MinimalUtf8TextDiff {
        start_byte: prefix,
        old_end_byte: old_end,
        old_text: String::from(&prev[prefix..old_end]),
        new_text: String::from(&next[prefix..new_end]),
    })
}

fn compute_multi_hunk_utf8_diffs(prev: &str, next: &str) -> Vec<MinimalUtf8TextDiff> {
    if prev == next {
        return Vec::new();
    }
    let prev_lines: Vec<&str> = prev.split_inclusive('\n').collect();
    let next_lines: Vec<&str> = next.split_inclusive('\n').collect();
    let mut lead = 0usize;
    while lead < prev_lines.len() && lead < next_lines.len() && prev_lines[lead] == next_lines[lead]
    {
        lead += 1;
    }
    let mut trail = 0usize;
    while trail < (prev_lines.len() - lead)
        && trail < (next_lines.len() - lead)
        && prev_lines[prev_lines.len() - 1 - trail] == next_lines[next_lines.len() - 1 - trail]
    {
        trail += 1;
    }
    let mid_prev = &prev_lines[lead..prev_lines.len() - trail];
    let mid_next = &next_lines[lead..next_lines.len() - trail];
    if mid_prev.len() > MAX_LCS_DIFF_LINES || mid_next.len() > MAX_LCS_DIFF_LINES {
        return compute_minimal_utf8_text_diff(prev, next)
            .into_iter()
            .collect();
    }
    let m = mid_prev.len();
    let n = mid_next.len();
    let stride = n + 1;
    let mut dp = alloc::vec![0u32; (m + 1) * stride];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * stride + j] = if mid_prev[i] == mid_next[j] {
                dp[(i + 1) * stride + (j + 1)] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }
    let mut anchors = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < m && j < n {
        if mid_prev[i] == mid_next[j] {
            anchors.push((i, j));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    anchors.push((m, n));

    let mut prev_offsets = Vec::with_capacity(m + 1);
    let mut cur_prev_byte: usize = prev_lines[..lead].iter().map(|s| s.len()).sum();
    prev_offsets.push(cur_prev_byte);
    for line in mid_prev {
        cur_prev_byte += line.len();
        prev_offsets.push(cur_prev_byte);
    }
    let mut next_offsets = Vec::with_capacity(n + 1);
    let mut cur_next_byte: usize = next_lines[..lead].iter().map(|s| s.len()).sum();
    next_offsets.push(cur_next_byte);
    for line in mid_next {
        cur_next_byte += line.len();
        next_offsets.push(cur_next_byte);
    }

    let mut hunks = Vec::new();
    let mut running_delta: isize = 0;
    let (mut pi_start, mut nj_start) = (0usize, 0usize);
    for (pi_end, nj_end) in anchors {
        if pi_start < pi_end || nj_start < nj_end {
            let old_slice = &prev[prev_offsets[pi_start]..prev_offsets[pi_end]];
            let new_slice = &next[next_offsets[nj_start]..next_offsets[nj_end]];
            if let Some(local_diff) = compute_minimal_utf8_text_diff(old_slice, new_slice) {
                let base_in_live =
                    (prev_offsets[pi_start] as isize + running_delta).max(0) as usize;
                let h_start = base_in_live + local_diff.start_byte;
                let h_old_end = base_in_live + local_diff.old_end_byte;
                let h_delta = local_diff.new_text.len() as isize
                    - (local_diff.old_end_byte as isize - local_diff.start_byte as isize);
                running_delta += h_delta;
                hunks.push(MinimalUtf8TextDiff {
                    start_byte: h_start,
                    old_end_byte: h_old_end,
                    old_text: local_diff.old_text,
                    new_text: local_diff.new_text,
                });
            }
        }
        pi_start = pi_end + 1;
        nj_start = nj_end + 1;
    }
    hunks
}

/// Single local text edit entry whose span `[start_byte..end_byte]` locates `new_text`
/// inside the live document and is kept OT-rebased across intervening remote edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectiveTextUndoEntry {
    pub start_byte: usize,
    pub end_byte: usize,
    pub old_text: String,
    pub new_text: String,
    pub conflicted: bool,
}

impl SelectiveTextUndoEntry {
    fn rebase_against(&mut self, r_start: usize, r_end: usize, r_rep_len: usize) {
        if self.conflicted {
            return;
        }
        let r_delta = r_rep_len as isize - (r_end as isize - r_start as isize);
        if r_end <= self.start_byte {
            self.start_byte = (self.start_byte as isize + r_delta).max(0) as usize;
            self.end_byte =
                (self.end_byte as isize + r_delta).max(self.start_byte as isize) as usize;
        } else if r_start >= self.end_byte {
            // Remote edit occurred strictly after our span: our span is untouched.
        } else {
            // Remote edit overlapped bytes inside our local span: mark conflicted so undo never
            // clobbers the collaborator's overwriting edit.
            self.conflicted = true;
        }
    }
}

fn rebase_stack_against_remote(
    stack: &mut [SelectiveTextUndoEntry],
    mut r_start: usize,
    mut r_end: usize,
    mut r_rep_len: usize,
) {
    for entry in stack.iter_mut().rev() {
        if entry.conflicted {
            continue;
        }
        let orig_start = entry.start_byte;
        let orig_end = entry.end_byte;
        let inv_delta = entry.old_text.len() as isize - (orig_end as isize - orig_start as isize);

        entry.rebase_against(r_start, r_end, r_rep_len);

        if entry.conflicted {
            let union_start = orig_start.min(r_start);
            let union_end = orig_end.max(r_end);
            let r_delta = r_rep_len as isize - (r_end as isize - r_start as isize);
            let union_new_len = ((union_end - union_start) as isize + r_delta).max(0) as usize;
            let union_old_end = (union_end as isize + inv_delta).max(union_start as isize) as usize;
            r_start = union_start;
            r_end = union_old_end;
            r_rep_len = union_new_len;
        } else if r_start >= orig_end {
            r_start = (r_start as isize + inv_delta).max(0) as usize;
            r_end = (r_end as isize + inv_delta).max(r_start as isize) as usize;
        }
    }
}

/// Per-author selective text undo/redo tracker maintained alongside [`tona_studio_core::StudioCore`].
#[derive(Debug, Clone, Default)]
pub struct SelectiveTextUndoHistory {
    undo_stack: Vec<SelectiveTextUndoEntry>,
    redo_stack: Vec<SelectiveTextUndoEntry>,
    has_remote_edits: bool,
}

impl SelectiveTextUndoHistory {
    /// Clears all selective undo/redo entries and resets remote-collab mode (e.g. on project switch).
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.has_remote_edits = false;
    }

    /// Returns `true` once any remote collaborative edit has been synced into this project.
    #[must_use]
    pub const fn has_remote_edits(&self) -> bool {
        self.has_remote_edits
    }

    /// Records a local author mutation `prev -> next` in strict LIFO order without self-conflicting
    /// stacked overlapping edits (`C4`).
    pub fn record_local_edit(&mut self, prev: &str, next: &str) {
        let Some(diff) = compute_minimal_utf8_text_diff(prev, next) else {
            return;
        };
        let new_end = diff.start_byte + diff.new_text.len();
        if self.undo_stack.len() >= MAX_SELECTIVE_UNDO_ENTRIES {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(SelectiveTextUndoEntry {
            start_byte: diff.start_byte,
            end_byte: new_end,
            old_text: diff.old_text,
            new_text: diff.new_text,
            conflicted: false,
        });
        self.redo_stack.clear();
    }

    /// Rebases all stored local undo/redo spans across an incoming remote edit `prev -> next`.
    pub fn observe_remote_edit(&mut self, prev: &str, next: &str) {
        self.has_remote_edits = true;
        for diff in compute_multi_hunk_utf8_diffs(prev, next) {
            let rep_len = diff.new_text.len();
            rebase_stack_against_remote(
                &mut self.undo_stack,
                diff.start_byte,
                diff.old_end_byte,
                rep_len,
            );
            rebase_stack_against_remote(
                &mut self.redo_stack,
                diff.start_byte,
                diff.old_end_byte,
                rep_len,
            );
        }
    }

    /// Keeps selective stacks synchronized when solo `StudioCore::undo` / `redo` executes.
    pub fn mirror_solo_step(&mut self, is_redo: bool) {
        if is_redo {
            if let Some(entry) = self.redo_stack.pop() {
                self.undo_stack.push(SelectiveTextUndoEntry {
                    start_byte: entry.start_byte,
                    end_byte: entry.start_byte + entry.old_text.len(),
                    old_text: entry.new_text,
                    new_text: entry.old_text,
                    conflicted: entry.conflicted,
                });
            }
        } else if let Some(entry) = self.undo_stack.pop() {
            self.redo_stack.push(SelectiveTextUndoEntry {
                start_byte: entry.start_byte,
                end_byte: entry.start_byte + entry.old_text.len(),
                old_text: entry.new_text,
                new_text: entry.old_text,
                conflicted: entry.conflicted,
            });
        }
    }

    /// Pops the newest non-conflicted local edit and applies its inverse directly onto `current_code`,
    /// preserving all concurrent remote edits. Returns the updated source string if an op was applied.
    pub fn apply_selective_step(&mut self, current_code: &str, is_redo: bool) -> Option<String> {
        let source_stack = if is_redo {
            &mut self.redo_stack
        } else {
            &mut self.undo_stack
        };
        while let Some(entry) = source_stack.pop() {
            if entry.conflicted {
                continue;
            }
            if entry.start_byte > entry.end_byte || entry.end_byte > current_code.len() {
                continue;
            }
            if !current_code.is_char_boundary(entry.start_byte)
                || !current_code.is_char_boundary(entry.end_byte)
            {
                continue;
            }
            if &current_code[entry.start_byte..entry.end_byte] != entry.new_text.as_str() {
                continue;
            }
            let mut next_code = String::with_capacity(
                current_code.len() - (entry.end_byte - entry.start_byte) + entry.old_text.len(),
            );
            next_code.push_str(&current_code[..entry.start_byte]);
            next_code.push_str(&entry.old_text);
            next_code.push_str(&current_code[entry.end_byte..]);

            let applied_start = entry.start_byte;
            let applied_rep_len = entry.old_text.len();

            let inverse_entry = SelectiveTextUndoEntry {
                start_byte: applied_start,
                end_byte: applied_start + applied_rep_len,
                old_text: entry.new_text,
                new_text: entry.old_text,
                conflicted: false,
            };
            let dest_stack = if is_redo {
                &mut self.undo_stack
            } else {
                &mut self.redo_stack
            };
            if dest_stack.len() >= MAX_SELECTIVE_UNDO_ENTRIES {
                dest_stack.remove(0);
            }
            dest_stack.push(inverse_entry);
            return Some(next_code);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selective_undo_reverts_only_local_author_edit_preserving_remote_utf8_edit() {
        let base = r#"bpm: 120
kick [x _ x _]
bass [C2 _ G1 _]
"#;
        let after_local = r#"bpm: 120
kick [x x x x]
bass [C2 _ G1 _]
"#;
        let after_remote = r#"// 🎹 groove
bpm: 120
kick [x x x x]
bass [C2 E2 G1 B1]
"#;

        let mut hist = SelectiveTextUndoHistory::default();
        hist.record_local_edit(base, after_local);
        // Remote peer prepends multibyte UTF-8 comment AND edits bass line below kick.
        let after_remote_top = r#"// 🎹 groove
bpm: 120
kick [x x x x]
bass [C2 _ G1 _]
"#;
        hist.observe_remote_edit(after_local, after_remote_top);
        hist.observe_remote_edit(after_remote_top, after_remote);

        let undone = hist
            .apply_selective_step(after_remote, false)
            .expect("local kick edit must selectively undo");
        assert_eq!(
            undone,
            r#"// 🎹 groove
bpm: 120
kick [x _ x _]
bass [C2 E2 G1 B1]
"#
        );
        // Second undo must NOT revert remote peer's comment or bass edit!
        assert!(hist.apply_selective_step(&undone, false).is_none());

        // Redo must restore ONLY local kick edit while still keeping remote edits!
        let redone = hist
            .apply_selective_step(&undone, true)
            .expect("local kick edit must selectively redo");
        assert_eq!(redone, after_remote);
    }

    #[test]
    fn selective_undo_skips_conflicted_span_overwritten_by_remote_peer() {
        let base = "bpm: 120\n";
        let after_local = "bpm: 128\n";
        let after_remote = "bpm: 140\n";

        let mut hist = SelectiveTextUndoHistory::default();
        hist.record_local_edit(base, after_local);
        hist.observe_remote_edit(after_local, after_remote);
        assert!(hist.apply_selective_step(after_remote, false).is_none());
    }

    #[test]
    fn gate_r_c4_stacked_overlapping_local_edits_undo_and_redo_cleanly_across_remote_edits() {
        let s0 = r#"bpm: 120
lead = Saw()
"#;
        let s1 = r#"bpm: 124
lead = Saw()
"#;
        let s2 = r#"bpm: 128
lead = Saw()
"#;
        let s2_remote = r#"// peer
bpm: 128
lead = Saw()
"#;

        let mut hist = SelectiveTextUndoHistory::default();
        hist.record_local_edit(s0, s1);
        hist.record_local_edit(s1, s2);
        hist.observe_remote_edit(s2, s2_remote);

        let u1 = hist
            .apply_selective_step(s2_remote, false)
            .expect("first stacked local undo must succeed");
        assert_eq!(
            u1,
            r#"// peer
bpm: 124
lead = Saw()
"#
        );
        let u2 = hist
            .apply_selective_step(&u1, false)
            .expect("second stacked local undo must succeed without self-conflict");
        assert_eq!(
            u2,
            r#"// peer
bpm: 120
lead = Saw()
"#
        );
        assert!(hist.apply_selective_step(&u2, false).is_none());

        let r1 = hist
            .apply_selective_step(&u2, true)
            .expect("first redo must restore 124");
        assert_eq!(
            r1,
            r#"// peer
bpm: 124
lead = Saw()
"#
        );
        let r2 = hist
            .apply_selective_step(&r1, true)
            .expect("second redo must restore 128");
        assert_eq!(r2, s2_remote);
    }

    #[test]
    fn gate_r_c4_disjoint_length_changing_edits_and_conflicted_top_preserve_older_local_undo() {
        let s0 = r#"bpm: 120
lead = Saw()
"#;
        let s1 = r#"bpm: 120
lead = PolySynth()
"#;
        let s2 = r#"bpm: 128.5
lead = PolySynth()
"#;
        let s2_remote_overwrite_bpm = r#"bpm: 140.25
lead = PolySynth()
"#;

        let mut hist = SelectiveTextUndoHistory::default();
        hist.record_local_edit(s0, s1);
        hist.record_local_edit(s1, s2);
        // Remote overwrites top local edit (bpm: 128.5 -> 140.25) with a different byte length!
        hist.observe_remote_edit(s2, s2_remote_overwrite_bpm);

        // Undo skips conflicted BPM edit and cleanly reverts the older PolySynth -> Saw edit!
        let undone = hist
            .apply_selective_step(s2_remote_overwrite_bpm, false)
            .expect("older non-conflicted edit must undo cleanly after conflicted top is skipped");
        assert_eq!(
            undone,
            r#"bpm: 140.25
lead = Saw()
"#
        );
        assert!(hist.apply_selective_step(&undone, false).is_none());
    }
}
