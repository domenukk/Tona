//! Multi-File Span-Rebasing Operational Transformation (`Span-OT`) and Branching Revision DAG.
//!
//! Implements `Track T.2` multi-file commutativity, same-file disjoint span rebasing,
//! deterministic `(timestamp_us, peer_id)` Last-Writer-Wins conflict resolution, and
//! non-destructive alternate-take branching history.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    compute_sha256_hex,
    types::{
        CollabIntentOp, OpLogRecord, ServerEnvelope, SessionRejectReason, SessionRevisionEntry,
        TextSpanPatch,
    },
};
use crate::lens::apply_surgical_replacement;

mod replica;
pub use replica::CollabClientReplica;

pub use super::rbac_and_offline::SessionActor;

#[inline]
pub(super) fn clean_rel_path(path: &str) -> &str {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        "main.tona"
    } else {
        trimmed
    }
}

/// Rebases a surgical edit span on `"main.tona"` against prior committed revision entries in history (`Track T.2`, `M8.2`).
/// # Errors
/// Returns an error string if concurrent edits overlap destructively.
pub fn rebase_span_against_history(
    start_byte: usize,
    end_byte: usize,
    base_revision: u64,
    current_revision: u64,
    history: &[SessionRevisionEntry],
) -> Result<(usize, usize), String> {
    rebase_span_for_file_against_history(
        "main.tona",
        start_byte,
        end_byte,
        base_revision,
        current_revision,
        history,
    )
}

/// Rebases a surgical edit span on `relative_path` against prior committed revision entries targeting the same file (`M13.7`).
/// # Errors
/// Returns an error string if concurrent edits on the same file overlap destructively.
pub fn rebase_span_for_file_against_history(
    relative_path: &str,
    mut start_byte: usize,
    mut end_byte: usize,
    base_revision: u64,
    current_revision: u64,
    history: &[SessionRevisionEntry],
) -> Result<(usize, usize), String> {
    if base_revision >= current_revision {
        return Ok((start_byte, end_byte));
    }
    let target_path = clean_rel_path(relative_path);

    for entry in history {
        if entry.revision <= base_revision
            || (entry.revision == 1 && entry.author_peer_id == "system")
            || clean_rel_path(&entry.relative_path) != target_path
        {
            continue;
        }
        let prior_start = entry.edit_start_byte;
        let prior_end = entry.edit_end_byte;
        let prior_old_len = prior_end.saturating_sub(prior_start);
        let delta = entry.replacement_len as isize - prior_old_len as isize;

        if start_byte >= prior_end {
            if start_byte == prior_end && start_byte == end_byte && prior_start == prior_end {
                start_byte += entry.replacement_len;
                end_byte += entry.replacement_len;
            } else {
                start_byte = (start_byte as isize + delta).max(0) as usize;
                end_byte = (end_byte as isize + delta).max(0) as usize;
            }
        } else if end_byte <= prior_start {
            // Disjoint edit strictly before the prior committed span: unchanged
        } else if start_byte == prior_start
            && (end_byte == prior_end || end_byte == prior_start + entry.replacement_len)
        {
            end_byte = prior_start + entry.replacement_len;
        } else {
            return Err(format!(
                "Concurrent edit span [{start_byte}..{end_byte}] on '{target_path}' overlaps with revision {} span [{prior_start}..{prior_end}]",
                entry.revision
            ));
        }
    }

    Ok((start_byte, end_byte))
}

/// Rebases a [`TextSpanPatch`] computed at `base_rev` across all intervening committed [`OpLogRecord`]s
/// in `(base_rev ..= server_rev]` targeting the same `relative_path` (`M8.2`, `M13.7`).
#[must_use]
pub fn rebase_patch_against_oplog(
    patch: &TextSpanPatch,
    base_rev: u64,
    server_rev: u64,
    oplog: &[OpLogRecord],
) -> TextSpanPatch {
    let target_path = clean_rel_path(&patch.relative_path);
    if base_rev >= server_rev {
        return TextSpanPatch::for_file(
            target_path,
            patch.start_byte,
            patch.end_byte,
            patch.replacement_text.clone(),
        );
    }
    let mut start_byte = patch.start_byte;
    let mut end_byte = patch.end_byte;

    for record in oplog {
        if record.committed_rev <= base_rev || record.committed_rev > server_rev {
            continue;
        }
        let Some(ref prior_patch) = record.committed_patch else {
            continue;
        };
        let prior_path = if prior_patch.relative_path.trim().is_empty() {
            clean_rel_path(&record.relative_path)
        } else {
            prior_patch.relative_path.trim()
        };
        if prior_path != target_path {
            continue;
        }
        let prior_start = prior_patch.start_byte;
        let prior_end = prior_patch.end_byte;
        let prior_repl_len = prior_patch.replacement_text.len();
        let prior_old_len = prior_end.saturating_sub(prior_start);
        let delta = prior_repl_len as isize - prior_old_len as isize;

        if start_byte >= prior_end {
            if start_byte == prior_end && start_byte == end_byte && prior_start == prior_end {
                start_byte += prior_repl_len;
                end_byte += prior_repl_len;
            } else {
                start_byte = (start_byte as isize + delta).max(0) as usize;
                end_byte = (end_byte as isize + delta).max(0) as usize;
            }
        } else if end_byte <= prior_start {
            // Strictly before prior edit: byte offsets unchanged
        } else {
            // Overlapping edit on the same target token/range resolves onto the replaced span
            start_byte = prior_start;
            end_byte = prior_start + prior_repl_len;
        }
    }

    TextSpanPatch::for_file(
        target_path,
        start_byte,
        end_byte,
        patch.replacement_text.clone(),
    )
}

/// Surgical byte-span edit targeting a specific file in a multi-file `TonaWorkspace` (`Track T.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultiFileSurgicalEdit {
    /// Collaborator peer ID submitting the edit.
    pub peer_id: String,
    /// Revision ID on which `start_byte..end_byte` was computed.
    pub base_revision: u64,
    /// Relative path of the edited file (e.g. `"tracks/01_drums.tona"` or `"main.tona"`).
    pub relative_file_path: String,
    /// Inclusive 0-indexed start byte offset in `relative_file_path` at `base_revision`.
    pub start_byte: usize,
    /// Exclusive 0-indexed end byte offset in `relative_file_path` at `base_revision`.
    pub end_byte: usize,
    /// Replacement `Tona` snippet.
    pub replacement_text: String,
    /// Monotonic hybrid logical clock / wall timestamp in microseconds for LWW tie-breaking.
    pub timestamp_us: u64,
}

/// Immutable node in the branching session revision DAG (`Track T.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionDagNode {
    /// Unique 1-indexed revision identifier.
    pub rev_id: u64,
    /// Parent revision identifier (`None` only for root revision `1`).
    pub parent_rev_id: Option<u64>,
    /// Branch name (e.g. `"main"` or `"alt/peer_b_rev4"`).
    pub branch_name: String,
    /// Full multi-file workspace snapshot (`relative_file_path -> source_code`).
    pub files_snapshot: BTreeMap<String, String>,
    /// Deterministic SHA-256 hex digest over all `(path, content)` pairs in `files_snapshot`.
    pub tree_hash: String,
    /// Rebased surgical edit that produced this revision node, if any.
    pub applied_edit: Option<MultiFileSurgicalEdit>,
}

/// Non-destructive branching revision DAG supporting multi-file Span-OT and alternate-take restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultiFileRevisionDag {
    /// All revision nodes indexed by `rev_id`.
    pub nodes: BTreeMap<u64, RevisionDagNode>,
    /// Currently checked-out head revision ID.
    pub head_rev_id: u64,
    /// Active branch name at `head_rev_id`.
    pub active_branch: String,
    /// Next monotonic revision ID to allocate.
    next_rev_id: u64,
}

/// Computes a canonical SHA-256 tree hash across all `(relative_file_path, source)` entries.
#[must_use]
pub fn compute_tree_sha256(files: &BTreeMap<String, String>) -> String {
    let mut combined = String::new();
    for (path, content) in files {
        combined.push_str(path);
        combined.push('\0');
        combined.push_str(&content.len().to_string());
        combined.push(':');
        combined.push_str(content);
        combined.push('\0');
    }
    compute_sha256_hex(&combined)
}

impl MultiFileRevisionDag {
    /// Initializes a new [`MultiFileRevisionDag`] at revision `1` on branch `"main"`.
    #[must_use]
    pub fn new(initial_files: BTreeMap<String, String>) -> Self {
        let tree_hash = compute_tree_sha256(&initial_files);
        let root = RevisionDagNode {
            rev_id: 1,
            parent_rev_id: None,
            branch_name: String::from("main"),
            files_snapshot: initial_files,
            tree_hash,
            applied_edit: None,
        };
        let mut nodes = BTreeMap::new();
        nodes.insert(1, root);
        Self {
            nodes,
            head_rev_id: 1,
            active_branch: String::from("main"),
            next_rev_id: 2,
        }
    }

    /// Returns the currently checked-out [`RevisionDagNode`].
    #[must_use]
    pub fn head_node(&self) -> &RevisionDagNode {
        &self.nodes[&self.head_rev_id]
    }

    /// Ensures the monotonic `next_rev_id` allocator stays strictly ahead of `committed_rev`.
    pub const fn advance_next_rev_id_past(&mut self, committed_rev: u64) {
        let min_next = committed_rev.saturating_add(1);
        if self.next_rev_id < min_next {
            self.next_rev_id = min_next;
        }
    }

    /// Collects the ordered chain of ancestor revisions from `(base_rev, ... , target_rev]`.
    fn lineage_after(&self, base_rev: u64, target_rev: u64) -> Vec<u64> {
        if base_rev >= target_rev {
            return Vec::new();
        }
        let mut chain = Vec::new();
        let mut cur = Some(target_rev);
        while let Some(id) = cur {
            if id <= base_rev {
                break;
            }
            chain.push(id);
            cur = self.nodes.get(&id).and_then(|n| n.parent_rev_id);
        }
        chain.reverse();
        chain
    }

    /// Applies a [`MultiFileSurgicalEdit`] with automatic Multi-File Span-OT rebasing.
    ///
    /// # Errors
    ///
    /// Returns an error string if the target file does not exist or byte offsets are out of bounds.
    pub fn apply_edit(&mut self, mut edit: MultiFileSurgicalEdit) -> Result<u64, String> {
        let intervening_revs = self.lineage_after(edit.base_revision, self.head_rev_id);
        let mut start_byte = edit.start_byte;
        let mut end_byte = edit.end_byte;
        let mut lost_lww_to_prior = false;

        for rev_id in intervening_revs {
            let Some(prior_node) = self.nodes.get(&rev_id) else {
                continue;
            };
            let Some(ref prior_edit) = prior_node.applied_edit else {
                continue;
            };
            // Fast path: different files commute with zero span shift
            if prior_edit.relative_file_path != edit.relative_file_path {
                continue;
            }

            let prior_start = prior_edit.start_byte;
            let prior_old_end = prior_edit.end_byte;
            let prior_new_len = prior_edit.replacement_text.len();
            let prior_new_end = prior_start + prior_new_len;
            let delta =
                prior_new_len as isize - (prior_old_end.saturating_sub(prior_start)) as isize;

            if start_byte >= prior_old_end {
                start_byte = (start_byte as isize + delta).max(0) as usize;
                end_byte = (end_byte as isize + delta).max(0) as usize;
            } else if end_byte <= prior_start {
                // Strictly before prior edit: byte offsets unchanged
            } else {
                // Overlapping span in the same file: deterministic LWW by (timestamp_us, peer_id)
                let incoming_wins = (edit.timestamp_us, &edit.peer_id)
                    >= (prior_edit.timestamp_us, &prior_edit.peer_id);
                if incoming_wins {
                    start_byte = prior_start;
                    end_byte = prior_new_end;
                } else {
                    lost_lww_to_prior = true;
                }
            }
        }

        // If head_rev_id already has children (because the user checked out an older revision),
        // fork a new alternate-take branch automatically so prior branch history is preserved.
        let head_has_children = self
            .nodes
            .values()
            .any(|n| n.parent_rev_id == Some(self.head_rev_id));
        if head_has_children && self.active_branch == "main" {
            self.active_branch = format!("take/from_r{}", self.head_rev_id);
        }

        if lost_lww_to_prior {
            // Record the superseded edit as a preserved branch off its base_revision
            let base_id = if self.nodes.contains_key(&edit.base_revision) {
                edit.base_revision
            } else {
                self.head_rev_id
            };
            let mut branch_files = self.nodes[&base_id].files_snapshot.clone();
            if let Some(file_src) = branch_files.get_mut(&edit.relative_file_path) {
                let safe_s = super::clamp_floor_char_boundary(file_src, edit.start_byte);
                let safe_e = super::clamp_ceil_char_boundary(file_src, edit.end_byte).max(safe_s);
                match apply_surgical_replacement(
                    file_src,
                    safe_s,
                    safe_e,
                    edit.replacement_text.clone(),
                ) {
                    Ok(res) => {
                        *file_src = res.new_source;
                    }
                    Err(err) => {
                        tracing::debug!(
                            file = %edit.relative_file_path,
                            error = %err,
                            "Failed applying superseded branch replacement"
                        );
                    }
                }
            }
            self.advance_next_rev_id_past(self.head_rev_id);
            let alt_rev_id = self.next_rev_id;
            self.next_rev_id += 1;
            let tree_hash = compute_tree_sha256(&branch_files);
            self.nodes.insert(
                alt_rev_id,
                RevisionDagNode {
                    rev_id: alt_rev_id,
                    parent_rev_id: Some(base_id),
                    branch_name: format!("alt/{}_r{}", edit.peer_id, alt_rev_id),
                    files_snapshot: branch_files,
                    tree_hash,
                    applied_edit: Some(edit),
                },
            );
            self.prune_to_max_nodes(super::types::MAX_REVISION_HISTORY);
            return Ok(self.head_rev_id);
        }

        let mut next_files = self.nodes[&self.head_rev_id].files_snapshot.clone();
        let target_src = next_files
            .get_mut(&edit.relative_file_path)
            .ok_or_else(|| {
                format!(
                    "File '{}' not found in revision DAG workspace",
                    edit.relative_file_path
                )
            })?;
        let safe_start = super::clamp_floor_char_boundary(target_src, start_byte);
        let safe_end = super::clamp_ceil_char_boundary(target_src, end_byte).max(safe_start);
        let replaced = apply_surgical_replacement(
            target_src,
            safe_start,
            safe_end,
            edit.replacement_text.clone(),
        )?;
        *target_src = replaced.new_source;

        edit.start_byte = safe_start;
        edit.end_byte = safe_end;

        self.advance_next_rev_id_past(self.head_rev_id);
        let new_rev_id = self.next_rev_id;
        self.next_rev_id += 1;
        let tree_hash = compute_tree_sha256(&next_files);
        let node = RevisionDagNode {
            rev_id: new_rev_id,
            parent_rev_id: Some(self.head_rev_id),
            branch_name: self.active_branch.clone(),
            files_snapshot: next_files,
            tree_hash,
            applied_edit: Some(edit),
        };
        self.nodes.insert(new_rev_id, node);
        self.head_rev_id = new_rev_id;
        self.prune_to_max_nodes(super::types::MAX_REVISION_HISTORY);
        Ok(new_rev_id)
    }

    /// Appends an externally sequenced revision snapshot to the DAG and bounds node count to `max_nodes`.
    pub fn record_external_commit(
        &mut self,
        next_rev: u64,
        files_snapshot: BTreeMap<String, String>,
        applied_edit: Option<MultiFileSurgicalEdit>,
        max_nodes: usize,
    ) {
        let tree_hash = compute_tree_sha256(&files_snapshot);
        let parent_rev_id = Some(self.head_rev_id)
            .filter(|&parent| parent != next_rev && self.nodes.contains_key(&parent));
        self.nodes.insert(
            next_rev,
            RevisionDagNode {
                rev_id: next_rev,
                parent_rev_id,
                branch_name: self.active_branch.clone(),
                files_snapshot,
                tree_hash,
                applied_edit,
            },
        );
        self.head_rev_id = next_rev;
        self.next_rev_id = self.next_rev_id.max(next_rev.saturating_add(1));
        self.prune_to_max_nodes(max_nodes);
    }

    /// Prunes the oldest DAG nodes (never evicting `head_rev_id`) so `self.nodes.len() <= max_nodes`,
    /// clearing any dangling `parent_rev_id` references to evicted revisions.
    pub fn prune_to_max_nodes(&mut self, max_nodes: usize) {
        let cap = max_nodes.max(1);
        if self.nodes.len() <= cap {
            return;
        }
        let excess = self.nodes.len().saturating_sub(cap);
        let evicted_ids: Vec<u64> = self
            .nodes
            .keys()
            .copied()
            .filter(|&rev_id| rev_id != self.head_rev_id)
            .take(excess)
            .collect();
        for id in evicted_ids {
            self.nodes.remove(&id);
        }
        let retained_keys: alloc::collections::BTreeSet<u64> = self.nodes.keys().copied().collect();
        for node in self.nodes.values_mut() {
            if let Some(parent_id) = node.parent_rev_id
                && !retained_keys.contains(&parent_id)
            {
                node.parent_rev_id = None;
            }
        }
    }

    /// Checks out any historical or alternate-take `rev_id` in the DAG without losing sibling branches.
    ///
    /// # Errors
    ///
    /// Returns an error string if `rev_id` is not present in the DAG.
    pub fn checkout_revision(&mut self, rev_id: u64) -> Result<&RevisionDagNode, String> {
        let Some(node) = self.nodes.get(&rev_id) else {
            return Err(format!("Revision {rev_id} not found in Revision DAG"));
        };
        self.head_rev_id = rev_id;
        self.active_branch.clone_from(&node.branch_name);
        Ok(&self.nodes[&rev_id])
    }
}

pub(crate) fn recompose_workspace_source_from_files(
    files: &BTreeMap<String, String>,
    fallback_main: &str,
) -> String {
    if files.len() > 1 {
        let cur_main = files
            .get("main.tona")
            .or_else(|| files.get("main.vs"))
            .cloned()
            .unwrap_or_else(|| String::from(fallback_main));
        let track_files: BTreeMap<String, String> = files
            .iter()
            .filter(|(k, _)| {
                k.as_str() != "main.tona"
                    && k.as_str() != "main.vs"
                    && !super::session::is_redundant_inline_track_projection(&cur_main, k)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if track_files.is_empty() {
            return cur_main;
        }
        let ws = crate::workspace::TonaWorkspace::from_bare_sources(cur_main, track_files);
        let lane_ws = crate::workspace::lanes::LaneWorkspace::from_tona_workspace(&ws);
        crate::workspace::lanes::join_lane_files(&lane_ws)
    } else {
        files
            .get("main.tona")
            .or_else(|| files.get("main.vs"))
            .cloned()
            .unwrap_or_else(|| String::from(fallback_main))
    }
}

fn find_track_declaration_line(source: &str, track_id: &str) -> Option<(usize, usize)> {
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let line_len = line.len();
        let trimmed = line.trim_start();
        let stripped = trimmed
            .strip_prefix("let ")
            .or_else(|| trimmed.strip_prefix("synth "))
            .or_else(|| trimmed.strip_prefix("effect "))
            .or_else(|| trimmed.strip_prefix("sample "))
            .unwrap_or(trimmed);
        if let Some(rest) = stripped.strip_prefix(track_id)
            && rest
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || c == '=')
            && rest.trim_start().starts_with('=')
        {
            return Some((offset, offset + line_len));
        }
        offset += line_len;
    }
    None
}

fn find_param_value_span_in_slice(slice: &str, param_name: &str) -> Option<(usize, usize)> {
    let mut search_from = 0usize;
    while let Some(rel_idx) = slice[search_from..].find(param_name) {
        let idx = search_from + rel_idx;
        let before_ok = idx == 0
            || !slice[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after_idx = idx + param_name.len();
        let after_str = &slice[after_idx..];
        let trimmed_after = after_str.trim_start();
        if before_ok && let Some(after_colon) = trimmed_after.strip_prefix(':') {
            let ws_before_colon = after_str.len() - trimmed_after.len();
            let ws_after_colon = after_colon.len() - after_colon.trim_start().len();
            let val_start = after_idx + ws_before_colon + 1 + ws_after_colon;
            let val_slice = &slice[val_start..];
            let mut depth = 0usize;
            let mut val_len = 0usize;
            for (ch_idx, ch) in val_slice.char_indices() {
                match ch {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' if depth > 0 => depth -= 1,
                    ',' | ')' | '}' | '\n' if depth == 0 => break,
                    _ => {}
                }
                val_len = ch_idx + ch.len_utf8();
            }
            let trimmed_len = val_slice[..val_len].trim_end().len();
            if trimmed_len > 0 {
                return Some((val_start, val_start + trimmed_len));
            }
        }
        search_from = after_idx;
    }
    None
}

fn find_track_pattern_brackets(
    source: &str,
    track_id: &str,
    section_name: Option<&str>,
) -> Option<(usize, usize)> {
    let search_range = if let Some(sec) = section_name {
        let clean_sec = sec.trim_start_matches('#');
        let tag = format!("#{clean_sec}");
        let sec_start = source.find(&tag)?;
        let open_brace = source[sec_start..].find('{').map(|i| sec_start + i)?;
        let mut depth = 0usize;
        let mut close_brace = source.len();
        for (idx, ch) in source[open_brace..].char_indices() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close_brace = open_brace + idx + 1;
                    break;
                }
            }
        }
        (open_brace, close_brace)
    } else {
        (0, source.len())
    };

    let region = &source[search_range.0..search_range.1];
    let mut line_offset = search_range.0;
    for line in region.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix(track_id)
            && rest
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || c == '[' || c == '.')
            && let Some(open_rel) = line.find('[')
            && let Some(close_rel) = line[open_rel..].find(']')
        {
            let start = line_offset + open_rel;
            let end = start + close_rel + 1;
            return Some((start, end));
        }
        line_offset += line.len();
    }
    None
}

/// Lowers a [`CollabIntentOp`] against `source` at `server_rev` or rebases its [`TextSpanPatch`]
/// across intervening [`OpLogRecord`]s (`(base_rev ..= server_rev]`) (`M8.2`).
///
/// # Errors
///
/// Returns an error string if the target track/parameter/clip does not exist or the span is invalid.
pub fn lower_intent_or_rebase_patch(
    source: &str,
    base_rev: u64,
    server_rev: u64,
    oplog: &[OpLogRecord],
    op: &CollabIntentOp,
) -> Result<TextSpanPatch, String> {
    match op {
        CollabIntentOp::EditCodeSpan { patch, .. } => {
            let rebased = rebase_patch_against_oplog(patch, base_rev, server_rev, oplog);
            if rebased.start_byte > rebased.end_byte || rebased.end_byte > source.len() {
                return Err(format!(
                    "Rebased span [{}..{}] out of bounds for source len {}",
                    rebased.start_byte,
                    rebased.end_byte,
                    source.len()
                ));
            }
            Ok(rebased)
        }
        CollabIntentOp::SetDeviceParam {
            track_id,
            device_name,
            param_name,
            value_expr,
        } => {
            let (decl_start, decl_end) = find_track_declaration_line(source, track_id)
                .ok_or_else(|| format!("Track '{track_id}' declaration not found"))?;
            let decl_slice = &source[decl_start..decl_end];
            let sub_range = if let Some(dev) = device_name.as_deref() {
                let needle = format!(".{}", dev.trim_start_matches('.'));
                if let Some(dev_idx) = decl_slice.find(&needle) {
                    let close_idx = decl_slice[dev_idx..]
                        .find(')')
                        .map_or(decl_slice.len(), |i| dev_idx + i + 1);
                    (dev_idx, close_idx)
                } else {
                    (0, decl_slice.len())
                }
            } else {
                (0, decl_slice.len())
            };
            let target_slice = &decl_slice[sub_range.0..sub_range.1];
            if let Some((v_start, v_end)) = find_param_value_span_in_slice(target_slice, param_name)
            {
                let abs_start = decl_start + sub_range.0 + v_start;
                let abs_end = decl_start + sub_range.0 + v_end;
                return Ok(TextSpanPatch::new(abs_start, abs_end, value_expr.clone()));
            }
            if let Some(close_rel) = target_slice.rfind(['}', ')']) {
                let before_close = target_slice[..close_rel].trim_end();
                let abs_pos = decl_start + sub_range.0 + before_close.len();
                let prefix = if before_close.ends_with('{') || before_close.ends_with('(') {
                    format!("{param_name}: {value_expr}")
                } else {
                    format!(", {param_name}: {value_expr}")
                };
                return Ok(TextSpanPatch::new(abs_pos, abs_pos, prefix));
            }
            Err(format!(
                "Parameter '{param_name}' on track '{track_id}' could not be lowered"
            ))
        }
        CollabIntentOp::EditClip {
            track_id,
            section_name,
            pattern_expr,
        } => {
            let (br_start, br_end) =
                find_track_pattern_brackets(source, track_id, section_name.as_deref())
                    .ok_or_else(|| format!("Pattern brackets for track '{track_id}' not found"))?;
            let trimmed = pattern_expr.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                Ok(TextSpanPatch::new(br_start, br_end, trimmed.to_string()))
            } else {
                Ok(TextSpanPatch::new(
                    br_start + 1,
                    br_end - 1,
                    trimmed.to_string(),
                ))
            }
        }
        CollabIntentOp::SetStep {
            track_id,
            section_name,
            step_index,
            step_token,
        } => {
            let (br_start, br_end) =
                find_track_pattern_brackets(source, track_id, section_name.as_deref())
                    .ok_or_else(|| format!("Pattern brackets for track '{track_id}' not found"))?;
            let inner = &source[(br_start + 1)..(br_end - 1)];
            let mut cur_step = 0usize;
            let mut in_tok = false;
            let mut tok_start = 0usize;
            for (idx, ch) in inner.char_indices() {
                if ch.is_whitespace() {
                    if in_tok {
                        if cur_step == *step_index {
                            let abs_s = br_start + 1 + tok_start;
                            let abs_e = br_start + 1 + idx;
                            return Ok(TextSpanPatch::new(abs_s, abs_e, step_token.clone()));
                        }
                        cur_step += 1;
                        in_tok = false;
                    }
                } else if !in_tok {
                    tok_start = idx;
                    in_tok = true;
                }
            }
            if in_tok && cur_step == *step_index {
                let abs_s = br_start + 1 + tok_start;
                let abs_e = br_end - 1;
                return Ok(TextSpanPatch::new(abs_s, abs_e, step_token.clone()));
            }
            Err(format!(
                "Step index {step_index} out of bounds for track '{track_id}'"
            ))
        }
        CollabIntentOp::SetMixRow {
            track_id,
            gain_db,
            pan,
            mute,
        } => {
            let gain_str = format!("{:.1}.db", gain_db.unwrap_or(0.0));
            let pan_str = format!("{:.2}", pan.unwrap_or(0.0));
            let mute_str = if *mute == Some(true) { "  mute" } else { "" };
            let row_line = format!("    {track_id}  {gain_str}  pan: {pan_str}{mute_str}\n");
            if let Some(mix_idx) = source.find("mix {") {
                let close_idx = source[mix_idx..]
                    .find('}')
                    .map(|i| mix_idx + i)
                    .ok_or_else(|| String::from("Unclosed mix block"))?;
                let mix_body = &source[mix_idx..close_idx];
                let mut line_off = mix_idx;
                for line in mix_body.split_inclusive('\n') {
                    let trimmed = line.trim_start();
                    if let Some(rest) = trimmed.strip_prefix(track_id)
                        && rest
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_whitespace() || c == ':')
                    {
                        return Ok(TextSpanPatch::new(
                            line_off,
                            line_off + line.len(),
                            row_line,
                        ));
                    }
                    line_off += line.len();
                }
                Ok(TextSpanPatch::new(close_idx, close_idx, row_line))
            } else {
                let suffix = if source.ends_with('\n') { "" } else { "\n" };
                let block = format!(
                    r#"{suffix}
mix {{
{row_line}}}
"#
                );
                Ok(TextSpanPatch::new(source.len(), source.len(), block))
            }
        }
        CollabIntentOp::AddTrack {
            track_id,
            declaration_expr,
        } => {
            let line_text = format!("{track_id} = {}\n", declaration_expr.trim());
            if let Some((start, end)) = find_track_declaration_line(source, track_id) {
                return Ok(TextSpanPatch::new(start, end, line_text));
            }
            let insert_pos = source.find("\n#").map_or(source.len(), |idx| idx + 1);
            Ok(TextSpanPatch::new(insert_pos, insert_pos, line_text))
        }
        CollabIntentOp::DeleteTrack { track_id } => {
            let (start, end) = find_track_declaration_line(source, track_id)
                .ok_or_else(|| format!("Track '{track_id}' not found for deletion"))?;
            Ok(TextSpanPatch::new(start, end, String::new()))
        }
        CollabIntentOp::SetTrackLock { .. }
        | CollabIntentOp::SetPeerRole { .. }
        | CollabIntentOp::SetTrackSolo { .. }
        | CollabIntentOp::LaunchScene { .. } => Ok(TextSpanPatch::new(0, 0, String::new())),
    }
}

pub use crate::evaluator::consolidate_and_freeze::client_ot::{
    ClientRebaseOutcome, IncomingRemoteEdit, PendingLocalEdit, rebase_cursor_against_remote_edit,
    rebase_pending_local_edits_against_remote, rebase_pending_local_edits_with_op_id,
    rebase_span_against_remote_edit,
};

#[cfg(test)]
mod tests;
