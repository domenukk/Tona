//! Pure `no_std` client-side Span-OT Diamond rebasing and `op_id` echo verification (`M40.2`).
//!
//! Shared as the single authoritative Rust SSOT across `tonalang::collab::span_ot_dag`,
//! Native FFI (`rebase_client_pending_edits`), and `wasm32` Web Worker (`tona_studio_wasm`).

use alloc::{string::String, vec, vec::Vec};

use serde::{Deserialize, Serialize};

type ByteSpan = (usize, usize);
type RemoteSpanOp = (usize, usize, usize);
type DiamondResiduals = [Option<RemoteSpanOp>; 2];

#[inline]
fn clean_rel_path(path: &str) -> &str {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        "main.tona"
    } else {
        trimmed
    }
}

fn default_pending_rel_path() -> String {
    String::from("main.tona")
}

/// Client-side unacknowledged surgical edit waiting for server ack (`M39.10`, `M40.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingLocalEdit {
    /// Client-assigned unique operation identifier.
    pub op_id: String,
    /// Relative workspace file path (e.g. `"main.tona"` or `"tracks/lead.tona"`).
    #[serde(default = "default_pending_rel_path")]
    pub relative_path: String,
    /// Document revision against which `start_byte..end_byte` was originally computed.
    #[serde(default)]
    pub base_revision: u64,
    /// Inclusive UTF-8 start byte offset.
    pub start_byte: usize,
    /// Exclusive UTF-8 end byte offset.
    pub end_byte: usize,
    /// Local replacement snippet.
    pub replacement_text: String,
}

/// Result of rebasing a client's unacknowledged edit queue and cursor against a remote edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientRebaseOutcome {
    /// Local cursor byte offset transformed against the incoming remote edit.
    pub rebased_cursor_byte: usize,
    /// Remaining unacknowledged local edits with spans rebased onto `remote_revision`.
    pub rebased_pending_edits: Vec<PendingLocalEdit>,
    /// Operation IDs acknowledged and retired by the incoming event.
    pub acked_op_ids: Vec<String>,
    /// Authoritative remote source with all remaining unacknowledged local edits re-applied.
    pub composed_source: String,
}

/// Input describing an incoming authoritative remote edit for client-side OT rebasing (`M39.10`).
#[derive(Debug, Clone)]
pub struct IncomingRemoteEdit<'a> {
    pub remote_source: &'a str,
    pub relative_path: &'a str,
    pub remote_revision: u64,
    pub author_peer_id: &'a str,
    pub local_peer_id: &'a str,
    pub start_byte: usize,
    pub end_byte: usize,
    pub replacement_len: usize,
}

/// Transforms a local byte span `[local_start..local_end]` against a concurrent remote edit.
#[must_use]
pub fn rebase_span_against_remote_edit(
    local_start: usize,
    local_end: usize,
    remote_start: usize,
    remote_end: usize,
    remote_replacement_len: usize,
) -> (usize, usize) {
    diamond_transform_step(
        local_start,
        local_end,
        0,
        remote_start,
        remote_end,
        remote_replacement_len,
    )
    .0
}

/// Transforms a client cursor byte offset against an incoming remote edit (`M39.10`).
#[must_use]
pub fn rebase_cursor_against_remote_edit(
    cursor_byte: usize,
    remote_start: usize,
    remote_end: usize,
    remote_replacement_len: usize,
) -> usize {
    let r_start = remote_start.min(remote_end);
    let r_end = remote_start.max(remote_end);
    if cursor_byte <= r_start {
        if cursor_byte == r_start && r_start == r_end {
            return cursor_byte.saturating_add(remote_replacement_len);
        }
        return cursor_byte;
    }
    if cursor_byte >= r_end {
        let r_old_len = r_end.saturating_sub(r_start);
        return cursor_byte
            .saturating_add(remote_replacement_len)
            .saturating_sub(r_old_len);
    }
    r_start.saturating_add(remote_replacement_len)
}

/// Rebases a client's unacknowledged local edit queue and cursor against a remote edit (`M39.10`).
#[must_use]
pub fn rebase_pending_local_edits_against_remote(
    remote: &IncomingRemoteEdit<'_>,
    local_cursor_byte: usize,
    pending_edits: &[PendingLocalEdit],
) -> ClientRebaseOutcome {
    rebase_pending_local_edits_with_op_id(remote, "", local_cursor_byte, pending_edits)
}

fn find_local_echo_index(
    remote: &IncomingRemoteEdit<'_>,
    remote_op_id: &str,
    target_path: &str,
    pending_edits: &[PendingLocalEdit],
) -> Option<usize> {
    let clean_op_id = remote_op_id.trim();
    if !clean_op_id.is_empty() {
        return pending_edits.iter().position(|e| {
            clean_rel_path(&e.relative_path) == target_path && e.op_id == clean_op_id
        });
    }
    pending_edits.iter().position(|e| {
        clean_rel_path(&e.relative_path) == target_path
            && e.start_byte == remote.start_byte
            && e.end_byte == remote.end_byte
            && e.replacement_text.len() == remote.replacement_len
    })
}

/// Elementary Diamond-property OT step `(e, r) -> (e', R')` guaranteeing `e'(r(S)) == R'(e(S))`.
fn diamond_transform_step(
    local_start: usize,
    local_end: usize,
    local_rep_len: usize,
    remote_start: usize,
    remote_end: usize,
    remote_rep_len: usize,
) -> (ByteSpan, DiamondResiduals) {
    let s = local_start.min(local_end);
    let t = local_start.max(local_end);
    let a = remote_start.min(remote_end);
    let b = remote_start.max(remote_end);
    let l_old = t.saturating_sub(s);
    let r_old = b.saturating_sub(a);
    let shift_by_r = |p: usize| p.saturating_add(remote_rep_len).saturating_sub(r_old);
    let shift_by_l = |p: usize| p.saturating_add(local_rep_len).saturating_sub(l_old);

    if s == t && a == b && s == a {
        let shifted = a.saturating_add(remote_rep_len);
        return ((shifted, shifted), [Some((a, a, remote_rep_len)), None]);
    }
    if b <= s {
        return (
            (shift_by_r(s), shift_by_r(t)),
            [Some((a, b, remote_rep_len)), None],
        );
    }
    if a >= t {
        return (
            (s, t),
            [Some((shift_by_l(a), shift_by_l(b), remote_rep_len)), None],
        );
    }
    if a <= s && b >= t {
        let ins_at = a.saturating_add(remote_rep_len);
        let first = (s > a || remote_rep_len > 0).then_some((a, s, remote_rep_len));
        let tail_del = b.saturating_sub(t);
        let second = (tail_del > 0).then(|| {
            let tail_start = ins_at.saturating_add(local_rep_len);
            (tail_start, tail_start.saturating_add(tail_del), 0)
        });
        return ((ins_at, ins_at), [first, second]);
    }
    if a < s && b > s && b < t {
        let ns = a.saturating_add(remote_rep_len);
        let ne = shift_by_r(t).max(ns);
        return ((ns, ne), [Some((a, s, remote_rep_len)), None]);
    }
    if s <= a && a < t && b >= t {
        let post_w = s.saturating_add(local_rep_len);
        let rem_del = b.saturating_sub(t);
        return (
            (s, a),
            [
                Some((post_w, post_w.saturating_add(rem_del), remote_rep_len)),
                None,
            ],
        );
    }
    ((s, shift_by_r(t).max(s)), [None, None])
}

fn transform_local_through_remote_chain(
    mut l_start: usize,
    mut l_end: usize,
    l_rep_len: usize,
    remotes: &[RemoteSpanOp],
) -> (ByteSpan, Vec<RemoteSpanOp>) {
    let mut next_remotes = Vec::with_capacity(remotes.len());
    for &(r_s, r_e, r_len) in remotes {
        let ((ns, ne), residual) =
            diamond_transform_step(l_start, l_end, l_rep_len, r_s, r_e, r_len);
        l_start = ns;
        l_end = ne;
        for step in residual.into_iter().flatten() {
            next_remotes.push(step);
        }
    }
    ((l_start, l_end), next_remotes)
}

/// Rebases sequentially chained unacknowledged local edits and cursor via Span-OT Diamond property (`M40.2`).
///
/// Transforms each queued edit `(e_i, R_i) -> (e_i', R_{i+1})` across positive/negative deltas and
/// edits inside earlier unacked insertions, and retires local echoes strictly by matching `op_id`.
#[must_use]
pub fn rebase_pending_local_edits_with_op_id(
    remote: &IncomingRemoteEdit<'_>,
    remote_op_id: &str,
    local_cursor_byte: usize,
    pending_edits: &[PendingLocalEdit],
) -> ClientRebaseOutcome {
    let target_path = clean_rel_path(remote.relative_path);
    let is_local_echo = !remote.author_peer_id.trim().is_empty()
        && remote
            .author_peer_id
            .eq_ignore_ascii_case(remote.local_peer_id.trim());
    let acked_idx = if is_local_echo {
        find_local_echo_index(remote, remote_op_id, target_path, pending_edits)
    } else {
        None
    };

    let mut acked_op_ids = Vec::new();
    let mut remaining = Vec::with_capacity(pending_edits.len());
    let mut active_remotes = vec![(remote.start_byte, remote.end_byte, remote.replacement_len)];

    for (idx, edit) in pending_edits.iter().enumerate() {
        if acked_idx == Some(idx) {
            acked_op_ids.push(edit.op_id.clone());
            active_remotes.clear();
            continue;
        }
        let edit_path = clean_rel_path(&edit.relative_path);
        if edit_path != target_path {
            remaining.push(edit.clone());
            continue;
        }
        let ((rebased_start, rebased_end), next_remotes) = transform_local_through_remote_chain(
            edit.start_byte,
            edit.end_byte,
            edit.replacement_text.len(),
            &active_remotes,
        );
        active_remotes = next_remotes;
        remaining.push(PendingLocalEdit {
            op_id: edit.op_id.clone(),
            relative_path: String::from(edit_path),
            base_revision: remote.remote_revision,
            start_byte: rebased_start,
            end_byte: rebased_end,
            replacement_text: edit.replacement_text.clone(),
        });
    }

    let mut composed = String::from(remote.remote_source);
    for edit in &mut remaining {
        if clean_rel_path(&edit.relative_path) != target_path {
            continue;
        }
        let s = edit.start_byte.min(composed.len());
        let e = edit.end_byte.min(composed.len()).max(s);
        if composed.is_char_boundary(s) && composed.is_char_boundary(e) {
            let mut next = String::with_capacity(
                composed
                    .len()
                    .saturating_sub(e - s)
                    .saturating_add(edit.replacement_text.len()),
            );
            next.push_str(&composed[..s]);
            next.push_str(&edit.replacement_text);
            next.push_str(&composed[e..]);
            composed = next;
            edit.start_byte = s;
            edit.end_byte = e;
        }
    }

    let mut cursor = local_cursor_byte;
    for &(r_s, r_e, r_len) in &active_remotes {
        cursor = rebase_cursor_against_remote_edit(cursor, r_s, r_e, r_len);
    }

    ClientRebaseOutcome {
        rebased_cursor_byte: cursor.min(composed.len()),
        rebased_pending_edits: remaining,
        acked_op_ids,
        composed_source: composed,
    }
}
