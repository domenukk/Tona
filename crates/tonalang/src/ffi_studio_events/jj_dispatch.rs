//! Jujutsu (`jj`) op-log undo, restore, named snapshot, checkout, and 3-way merge dispatch.

use alloc::collections::BTreeMap;

use crate::{
    collab::current_unix_ms,
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    ffi_offline_render::recompose_workspace_source_for_export,
    ffi_studio_state::{
        HybridSyncChannelKind, JJ_MAIN_TREE_PATH, JJ_PROJECT_META_TREE_PATH, JJ_TRACKS_TREE_PREFIX,
        StudioDomainEvent, persist_studio_state_to_disk, record_mutation_and_persist,
        snapshot_document_and_studio_response,
    },
    ffi_workspace_ext::{
        handle_apply_deep_link, handle_audition_merge_conflict_side, restore_working_copy_from_jj,
        track_stem_key,
    },
    workspace::{
        JjCommitId, JjMerge, TonaJjRepo, VS_FILE_EXTENSION_WITH_DOT,
        discover_tracks_from_main_imports,
    },
};

const RESTORE_OP_PREFIX: &str = "restore operation ";
const MAX_NATIVE_SELECTIVE_UNDO_ENTRIES: usize = 128;
const MAX_NATIVE_LCS_DIFF_LINES: usize = 512;

/// Minimal UTF-8 char-boundary diff between two native studio script revisions (`P0-3`, `C3`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeMinimalUtf8Diff {
    start_byte: usize,
    old_end_byte: usize,
    old_text: String,
    new_text: String,
}

#[must_use]
fn compute_native_minimal_utf8_diff(prev: &str, next: &str) -> Option<NativeMinimalUtf8Diff> {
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
    Some(NativeMinimalUtf8Diff {
        start_byte: prefix,
        old_end_byte: old_end,
        old_text: String::from(&prev[prefix..old_end]),
        new_text: String::from(&next[prefix..new_end]),
    })
}

fn compute_native_multi_hunk_utf8_diffs(prev: &str, next: &str) -> Vec<NativeMinimalUtf8Diff> {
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
    if mid_prev.len() > MAX_NATIVE_LCS_DIFF_LINES || mid_next.len() > MAX_NATIVE_LCS_DIFF_LINES {
        return compute_native_minimal_utf8_diff(prev, next)
            .into_iter()
            .collect();
    }
    let m = mid_prev.len();
    let n = mid_next.len();
    let stride = n + 1;
    let mut dp = vec![0u32; (m + 1) * stride];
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
            if let Some(local_diff) = compute_native_minimal_utf8_diff(old_slice, new_slice) {
                let base_in_live =
                    (prev_offsets[pi_start] as isize + running_delta).max(0) as usize;
                let h_start = base_in_live + local_diff.start_byte;
                let h_old_end = base_in_live + local_diff.old_end_byte;
                let h_delta = local_diff.new_text.len() as isize
                    - (local_diff.old_end_byte as isize - local_diff.start_byte as isize);
                running_delta += h_delta;
                hunks.push(NativeMinimalUtf8Diff {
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeSelectiveUndoEntry {
    start_byte: usize,
    end_byte: usize,
    old_text: String,
    new_text: String,
    conflicted: bool,
}

impl NativeSelectiveUndoEntry {
    fn rebase_against(&mut self, r_start: usize, r_end: usize, r_rep_len: usize) {
        if self.conflicted {
            return;
        }
        let r_delta = r_rep_len as isize - (r_end as isize - r_start as isize);
        if r_end <= self.start_byte {
            self.start_byte = (self.start_byte as isize + r_delta).max(0) as usize;
            self.end_byte =
                (self.end_byte as isize + r_delta).max(self.start_byte as isize) as usize;
        } else if r_start < self.end_byte {
            self.conflicted = true;
        }
    }
}

fn rebase_native_stack_against_remote(
    stack: &mut [NativeSelectiveUndoEntry],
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

/// Per-author selective text undo/redo stack for native FFI studio sessions (`C3`).
#[derive(Debug, Clone, Default)]
pub struct NativeSelectiveUndoHistory {
    undo_stack: Vec<NativeSelectiveUndoEntry>,
    redo_stack: Vec<NativeSelectiveUndoEntry>,
    has_remote_edits: bool,
}

impl NativeSelectiveUndoHistory {
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.has_remote_edits = false;
    }

    pub const fn mark_remote_edits_active(&mut self) {
        self.has_remote_edits = true;
    }

    #[must_use]
    pub const fn has_remote_edits(&self) -> bool {
        self.has_remote_edits
    }

    pub fn record_local_edit(&mut self, prev: &str, next: &str) {
        let Some(diff) = compute_native_minimal_utf8_diff(prev, next) else {
            return;
        };
        let new_end = diff.start_byte + diff.new_text.len();
        if self.undo_stack.len() >= MAX_NATIVE_SELECTIVE_UNDO_ENTRIES {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(NativeSelectiveUndoEntry {
            start_byte: diff.start_byte,
            end_byte: new_end,
            old_text: diff.old_text,
            new_text: diff.new_text,
            conflicted: false,
        });
        self.redo_stack.clear();
    }

    pub fn observe_remote_edit(&mut self, prev: &str, next: &str) {
        self.has_remote_edits = true;
        for diff in compute_native_multi_hunk_utf8_diffs(prev, next) {
            let rep_len = diff.new_text.len();
            rebase_native_stack_against_remote(
                &mut self.undo_stack,
                diff.start_byte,
                diff.old_end_byte,
                rep_len,
            );
            rebase_native_stack_against_remote(
                &mut self.redo_stack,
                diff.start_byte,
                diff.old_end_byte,
                rep_len,
            );
        }
    }

    pub fn mirror_solo_step(&mut self, is_redo: bool) {
        if is_redo {
            if let Some(entry) = self.redo_stack.pop() {
                self.undo_stack.push(NativeSelectiveUndoEntry {
                    start_byte: entry.start_byte,
                    end_byte: entry.start_byte + entry.old_text.len(),
                    old_text: entry.new_text,
                    new_text: entry.old_text,
                    conflicted: entry.conflicted,
                });
            }
        } else if let Some(entry) = self.undo_stack.pop() {
            self.redo_stack.push(NativeSelectiveUndoEntry {
                start_byte: entry.start_byte,
                end_byte: entry.start_byte + entry.old_text.len(),
                old_text: entry.new_text,
                new_text: entry.old_text,
                conflicted: entry.conflicted,
            });
        }
    }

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

            let inverse_entry = NativeSelectiveUndoEntry {
                start_byte: entry.start_byte,
                end_byte: entry.start_byte + entry.old_text.len(),
                old_text: entry.new_text,
                new_text: entry.old_text,
                conflicted: false,
            };
            let dest_stack = if is_redo {
                &mut self.undo_stack
            } else {
                &mut self.redo_stack
            };
            if dest_stack.len() >= MAX_NATIVE_SELECTIVE_UNDO_ENTRIES {
                dest_stack.remove(0);
            }
            dest_stack.push(inverse_entry);
            return Some(next_code);
        }
        None
    }
}

/// Applies `new_source` to live runtime/lens/workspace state WITHOUT pushing a `jj_repo` undo
/// commit or clearing `redo_stack`, used for incoming remote peer edits (`is_remote: true`) and
/// selective local undo/redo (`C3`).
pub fn apply_live_source_without_jj_undo(
    state: &mut StudioInnerState,
    new_source: String,
    quantized: bool,
    sync_collab_description: Option<&str>,
) -> StudioBridgeResponse {
    let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    let compile_res = crate::evaluator::bounce::compile_source_with_sample_keys(
        &new_source,
        Some(&state.storage_dir),
        &sample_keys,
    );
    let active_diags = crate::ffi_workspace_ext::build_studio_compile_diagnostics(
        &new_source,
        &compile_res.diagnostics,
    );
    let has_compile_errors = compile_res.graph.is_none()
        || active_diags
            .iter()
            .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR);

    let mut next_ws_files = crate::lens::workspace_files_from_source(&new_source);
    crate::lens::preserve_workspace_patch_files(&state.workspace_files, &mut next_ws_files);
    let changed_files = crate::lens::diff_workspace_files(&state.workspace_files, &next_ws_files);
    if !changed_files.is_empty() {
        state.workspace_rev = state.workspace_rev.saturating_add(1);
    }
    state.workspace_files = next_ws_files;
    state.last_changed_files = changed_files;
    state.last_changed_slices = vec![
        String::from("code"),
        String::from("tracks"),
        String::from("clips"),
        String::from("workspace"),
    ];
    state.source = new_source;
    state.workspace.master_source.clone_from(&state.source);
    state.revision += 1;
    state.sha256_hex = crate::collab::compute_sha256_hex(&state.source);

    if has_compile_errors {
        state.holding_last_known_good = true;
        state.active_diagnostics = active_diags;
        let current_lens =
            crate::lens::extract_document_lens_with_compile_result(&state.source, &compile_res);
        let mut retained_lens = serde_json::from_str::<crate::lens::TonaDocumentLens>(
            &state.last_known_good_lens_json,
        )
        .unwrap_or_else(|err| {
            tracing::debug!(error = %err, "Re-extracting LKG lens from last_known_good_source");
            crate::lens::extract_document_lens(&state.last_known_good_source)
        });
        if !current_lens.in_code_values.is_empty() {
            retained_lens.in_code_values = current_lens.in_code_values;
        }
        if !current_lens.melodic_sequences.is_empty() {
            retained_lens.melodic_sequences = current_lens.melodic_sequences;
        }
        if !current_lens.instruments.is_empty() {
            retained_lens.instruments = current_lens.instruments;
        }
        if !current_lens.device_chains.is_empty() {
            retained_lens.device_chains = current_lens.device_chains;
        }
        if !current_lens.mix_rows.is_empty() {
            retained_lens.mix_rows = current_lens.mix_rows;
        }
        retained_lens.diagnostics = compile_res.diagnostics;
        retained_lens.semantic_tokens = current_lens.semantic_tokens;
        state.lens = retained_lens;
        let (l, r) = state
            .runtime
            .render_live_block(crate::ffi::DEFAULT_STEP_FRAMES);
        state.last_left = l;
        state.last_right = r;
    } else {
        state.holding_last_known_good = false;
        state.active_diagnostics.clear();
        state.lens =
            crate::lens::extract_document_lens_with_compile_result(&state.source, &compile_res);
        state.last_known_good_source.clone_from(&state.source);
        state.last_known_good_rev = state.revision;
        state.last_known_good_lens_json =
            crate::ffi_studio_state::serialize_document_lens_json(&state.lens);
        crate::ffi_workspace_ext::sync_arrangement_clips_from_source_with_samples(
            &mut state.metadata,
            &state.source,
            &state.lens,
            |key| state.runtime.sample_bank.get(key),
        );
        crate::ffi_workspace_ext::sync_workspace_track_stems_from_source(
            &mut state.workspace,
            &mut state.metadata,
            &state.source,
            &state.lens,
        );
        if let Some(graph) = compile_res.graph {
            crate::ffi::ffi_collab_dispatch::runtime_and_style::flush_pending_note_offs(state);
            state.runtime.load_graph(graph, quantized);
            crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(
                state,
            );
            crate::ffi::ffi_collab_dispatch::runtime_and_style::step_studio_live_block(
                state,
                crate::ffi::DEFAULT_STEP_FRAMES,
            );
        }
    }

    if let Some(desc) = sync_collab_description
        && let Some(ref hash) = state.active_session_hash
        && let Err(err) =
            state
                .collab_manager
                .try_sync_authoritative_source(hash, &state.source, desc)
        && state.last_save_error.is_none()
    {
        state.last_save_error = Some(err.to_string());
    }

    persist_studio_state_to_disk(state);
    snapshot_document_and_studio_response(state)
}

fn parse_restore_op_target(description: &str) -> Option<usize> {
    let raw = description.strip_prefix(RESTORE_OP_PREFIX)?;
    match raw.trim().parse::<usize>() {
        Ok(id) => Some(id),
        Err(err) => {
            tracing::trace!(raw = %raw, error = %err, "Restore operation description had non-numeric op_id");
            None
        }
    }
}

fn commit_has_non_empty_source(repo: &TonaJjRepo, commit_id: &JjCommitId) -> bool {
    let Some(commit) = repo.commits.get(commit_id) else {
        return false;
    };
    commit.tree.files.values().any(|entry| match entry {
        JjMerge::Resolved(text) => !text.trim().is_empty(),
        JjMerge::Conflicted { base, sides } => {
            !base.trim().is_empty() || sides.iter().any(|s| !s.trim().is_empty())
        }
    })
}

/// Computes the baseline floor operation ID in `repo.op_log` (`M40.2`).
///
/// Skips any empty pre-bootstrap root operation when a loaded project commit exists so
/// repeated `Ctrl+Z` (`JjUndo`) stops cleanly at the initial loaded project snapshot.
#[must_use]
fn compute_jj_undo_baseline_op_id(repo: &TonaJjRepo) -> Option<usize> {
    let first = repo.op_log.first()?;
    if let Some(first_non_empty) = repo.op_log.iter().find(|op| {
        !op.description.starts_with(RESTORE_OP_PREFIX)
            && commit_has_non_empty_source(repo, &op.wc_commit_id)
    }) {
        return Some(first_non_empty.op_id);
    }
    Some(first.op_id)
}

/// Resolves the next baseline-safe `op_id` for `JjUndo`, or `None` when already at the floor.
#[must_use]
fn resolve_next_jj_undo_target(repo: &TonaJjRepo) -> Option<usize> {
    let floor_op_id = compute_jj_undo_baseline_op_id(repo)?;
    let floor_non_empty = repo
        .op_log
        .iter()
        .find(|op| op.op_id == floor_op_id)
        .is_some_and(|op| commit_has_non_empty_source(repo, &op.wc_commit_id));
    let is_valid_floor_target = |op_id: usize, commit_id: &JjCommitId| -> bool {
        op_id >= floor_op_id
            && *commit_id != repo.wc_commit_id
            && (!floor_non_empty || commit_has_non_empty_source(repo, commit_id))
    };

    if let Some(prev_op_id) = repo
        .op_log
        .last()
        .filter(|op| op.wc_commit_id == repo.wc_commit_id)
        .and_then(|op| parse_restore_op_target(&op.description))
    {
        if prev_op_id <= floor_op_id {
            return None;
        }
        return repo
            .op_log
            .iter()
            .rev()
            .find(|op| {
                op.op_id < prev_op_id
                    && !op.description.starts_with(RESTORE_OP_PREFIX)
                    && is_valid_floor_target(op.op_id, &op.wc_commit_id)
            })
            .map(|op| op.op_id);
    }

    let cur_idx = repo.op_log.iter().rposition(|op| {
        !op.description.starts_with(RESTORE_OP_PREFIX) && op.wc_commit_id == repo.wc_commit_id
    })?;
    let cur_op_id = repo.op_log[cur_idx].op_id;
    if cur_idx == 0 || cur_op_id <= floor_op_id {
        return None;
    }

    let prev_op = &repo.op_log[cur_idx - 1];
    if let Some(restored_id) = parse_restore_op_target(&prev_op.description)
        && let Some(restored_op) = repo.op_log.iter().find(|op| op.op_id == restored_id)
        && is_valid_floor_target(restored_op.op_id, &restored_op.wc_commit_id)
    {
        return Some(restored_op.op_id);
    }
    if is_valid_floor_target(prev_op.op_id, &prev_op.wc_commit_id) {
        return Some(prev_op.op_id);
    }
    repo.op_log[..cur_idx]
        .iter()
        .rev()
        .find(|op| {
            !op.description.starts_with(RESTORE_OP_PREFIX)
                && is_valid_floor_target(op.op_id, &op.wc_commit_id)
        })
        .map(|op| op.op_id)
}

fn is_jj_meta_path(path: &str) -> bool {
    matches!(
        path,
        JJ_PROJECT_META_TREE_PATH | ".tona_project_meta.json" | ".vibe_project_meta.json"
    )
}

fn collect_studio_working_copy_files(
    state: &StudioInnerState,
    explicit_files: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    if !explicit_files.is_empty() {
        let mut out: BTreeMap<String, String> = explicit_files
            .iter()
            .filter(|(k, _)| !is_jj_meta_path(k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        out.entry(String::from(JJ_MAIN_TREE_PATH))
            .or_insert_with(|| state.source.clone());
        return out;
    }
    let mut files = crate::lens::workspace_files_from_source(&state.source);
    for (path, content) in &state.workspace_files {
        if !is_jj_meta_path(path.as_str()) {
            files.entry(path.clone()).or_insert_with(|| content.clone());
        }
    }
    for (track_id, src) in &state.workspace.track_sources {
        let rel = format!("{JJ_TRACKS_TREE_PREFIX}{track_id}{VS_FILE_EXTENSION_WITH_DOT}");
        files.entry(rel).or_insert_with(|| src.clone());
    }
    if !state.source.trim().is_empty()
        && discover_tracks_from_main_imports(&state.source).is_empty()
    {
        files.insert(String::from(JJ_MAIN_TREE_PATH), state.source.clone());
    } else {
        files
            .entry(String::from(JJ_MAIN_TREE_PATH))
            .or_insert_with(|| state.source.clone());
    }
    files
}

fn resolve_jj_rev_query(repo: &TonaJjRepo, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "@" || trimmed.eq_ignore_ascii_case("head") {
        return repo.wc_change_id.as_str().to_string();
    }
    if repo.bookmarks.contains_key(trimmed) {
        return String::from(trimmed);
    }
    if let Some(c) = repo
        .commits
        .values()
        .filter(|c| {
            c.change_id.0 == trimmed
                || c.commit_id.0 == trimmed
                || c.change_id.0.starts_with(trimmed)
                || c.commit_id.0.starts_with(trimmed)
        })
        .max_by_key(|c| c.timestamp_ms)
    {
        return c.commit_id.0.clone();
    }
    String::from(trimmed)
}

fn handle_diff_jj_commits(
    state: &StudioInnerState,
    from_rev: Option<&str>,
    to_rev: Option<&str>,
    explicit_files: &BTreeMap<String, String>,
) -> StudioBridgeResponse {
    let wc_files = collect_studio_working_copy_files(state, explicit_files);
    let now = current_unix_ms();
    let raw_from = from_rev.unwrap_or("@");
    let raw_to = to_rev.unwrap_or("@");

    let mut repo_view = state.jj_repo.clone();
    repo_view.sync_working_copy_tree(wc_files.clone(), None, "Sync working copy before diff", now);
    let mut resolved_from = resolve_jj_rev_query(&repo_view, raw_from);
    if repo_view.resolve_revision(&resolved_from).is_err() {
        match TonaJjRepo::load_from_tona_dir(&state.storage_dir) {
            Ok(mut disk_repo) => {
                disk_repo.sync_working_copy_tree(
                    wc_files,
                    None,
                    "Sync working copy before diff",
                    now,
                );
                let disk_from = resolve_jj_rev_query(&disk_repo, raw_from);
                if disk_repo.resolve_revision(&disk_from).is_ok() {
                    repo_view = disk_repo;
                    resolved_from = disk_from;
                }
            }
            Err(err) => {
                tracing::debug!(
                    storage_dir = %state.storage_dir.display(),
                    error = %err,
                    "No separate .tona/jj_repo.json found during diff_jj_commits"
                );
            }
        }
    }
    let resolved_to = resolve_jj_rev_query(&repo_view, raw_to);

    match repo_view.diff_commits(&resolved_from, &resolved_to) {
        Ok(unified_diff) => {
            let changed_files = match (
                repo_view.resolve_revision(&resolved_from),
                repo_view.resolve_revision(&resolved_to),
            ) {
                (Ok(from_c), Ok(to_c)) => {
                    let from_map: BTreeMap<String, String> = from_c
                        .tree
                        .files
                        .into_iter()
                        .filter(|(k, _)| !is_jj_meta_path(k.as_str()))
                        .map(|(k, v)| (k, v.active_value().clone()))
                        .collect();
                    let to_map: BTreeMap<String, String> = to_c
                        .tree
                        .files
                        .into_iter()
                        .filter(|(k, _)| !is_jj_meta_path(k.as_str()))
                        .map(|(k, v)| (k, v.active_value().clone()))
                        .collect();
                    crate::lens::diff_workspace_files(&from_map, &to_map)
                }
                _ => Vec::new(),
            };
            StudioBridgeResponse::JjDiffComputed {
                from_rev: resolved_from,
                to_rev: resolved_to,
                unified_diff,
                changed_files,
            }
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

fn sync_full_studio_workspace_tree_to_jj(
    state: &mut StudioInnerState,
    description: &str,
    timestamp_ms: u64,
) {
    let files = collect_studio_working_copy_files(state, &BTreeMap::new());
    let cas = (!state.metadata.sample_cas_refs.is_empty())
        .then(|| state.metadata.sample_cas_refs.clone());
    state
        .jj_repo
        .sync_working_copy_tree(files, cas, description, timestamp_ms);
}

fn recompose_restored_jj_working_copy(state: &mut StudioInnerState) {
    let Some(wc) = state.jj_repo.working_copy_commit().cloned() else {
        return;
    };
    let main_is_resolved = wc
        .tree
        .files
        .get(JJ_MAIN_TREE_PATH)
        .is_none_or(|m| !m.is_conflicted());
    if !main_is_resolved {
        return;
    }
    let main_src = wc
        .tree
        .files
        .get(JJ_MAIN_TREE_PATH)
        .map_or_else(|| state.source.clone(), |m| m.active_value().clone());
    let wc_all_vs: BTreeMap<String, String> = wc
        .tree
        .files
        .iter()
        .filter(|(p, _)| p.as_str() != JJ_PROJECT_META_TREE_PATH)
        .map(|(p, m)| (p.clone(), m.active_value().clone()))
        .collect();
    let wc_tracks: BTreeMap<String, String> = wc_all_vs
        .iter()
        .filter(|(p, _)| track_stem_key(p).is_some())
        .map(|(p, v)| (p.clone(), v.clone()))
        .collect();

    let prev_files = state.workspace_files.clone();
    if !discover_tracks_from_main_imports(&main_src).is_empty() && !wc_tracks.is_empty() {
        let recomposed = recompose_workspace_source_for_export(&main_src, &wc_all_vs);
        if let Some(graph) = crate::compile(&recomposed).graph {
            state.runtime.load_graph(graph, true);
            let (l, r) = state.runtime.render_live_block(DEFAULT_STEP_FRAMES);
            state.last_left = l;
            state.last_right = r;
        }
    }
    state.workspace.track_sources.retain(|tid, _| {
        let rel = format!("{JJ_TRACKS_TREE_PREFIX}{tid}{VS_FILE_EXTENSION_WITH_DOT}");
        wc_tracks.contains_key(&rel)
            || state
                .lens
                .instruments
                .iter()
                .any(|i| i.instrument_id == *tid)
    });
    for (path, content) in &wc_tracks {
        if let Some(tid) = track_stem_key(path) {
            state
                .workspace
                .track_sources
                .entry(String::from(tid))
                .or_insert_with(|| content.clone());
        }
    }
    let mut next_ws_files = crate::lens::workspace_files_from_source(&state.source);
    for (path, content) in wc_all_vs {
        next_ws_files.entry(path).or_insert(content);
    }
    let changed = crate::lens::diff_workspace_files(&prev_files, &next_ws_files);
    if !changed.is_empty() {
        state.workspace_rev = state.workspace_rev.saturating_add(1);
        state.last_changed_files = changed;
    }
    state.workspace_files = next_ws_files;
}

/// Restores the working copy from `jj`, reconciles multi-file track stems, persists state, and returns a snapshot response.
pub fn commit_jj_mutation_response(state: &mut StudioInnerState) -> StudioBridgeResponse {
    let prev_ws_files = state.workspace_files.clone();
    restore_working_copy_from_jj(state);
    state.workspace_files = prev_ws_files;
    recompose_restored_jj_working_copy(state);
    crate::ffi_workspace_ext::reconcile_derived_track_stems(state, current_unix_ms());
    persist_studio_state_to_disk(state);
    snapshot_document_and_studio_response(state)
}

pub(super) fn try_handle_jj_or_collab_event(
    state: &mut StudioInnerState,
    event: &StudioDomainEvent,
) -> Option<StudioBridgeResponse> {
    match event {
        StudioDomainEvent::JjUndo => {
            let prev_entry = (
                state.source.clone(),
                state.jj_repo.wc_commit_id.clone(),
                state.jj_repo.wc_change_id.clone(),
            );
            let undo_ok = resolve_next_jj_undo_target(&state.jj_repo)
                .is_some_and(|tid| state.jj_repo.restore_operation(tid));
            Some(if undo_ok {
                state.redo_stack.push(prev_entry);
                commit_jj_mutation_response(state)
            } else {
                crate::ffi::snapshot_document_response(state)
            })
        }
        StudioDomainEvent::JjRestoreOp { op_id } => {
            let allowed = compute_jj_undo_baseline_op_id(&state.jj_repo)
                .is_none_or(|floor_id| *op_id >= floor_id)
                && state
                    .jj_repo
                    .op_log
                    .iter()
                    .find(|op| op.op_id == *op_id)
                    .is_some_and(|op| {
                        commit_has_non_empty_source(&state.jj_repo, &op.wc_commit_id)
                            || state.source.trim().is_empty()
                    });
            Some(if allowed && state.jj_repo.restore_operation(*op_id) {
                commit_jj_mutation_response(state)
            } else {
                crate::ffi::snapshot_document_response(state)
            })
        }
        StudioDomainEvent::JjCreateNamedSnapshot {
            bookmark_name,
            description: snap_desc,
        } => {
            record_mutation_and_persist(
                state,
                snap_desc,
                HybridSyncChannelKind::JjTreeAndCasKeyframe,
            );
            let now = current_unix_ms();
            sync_full_studio_workspace_tree_to_jj(state, snap_desc, now);
            let (_op, _cid) = state
                .jj_repo
                .create_named_snapshot(bookmark_name, snap_desc, now);
            state.last_keyframe_revision = state.revision;
            if let Some(ref hash) = state.active_session_hash
                && let Err(err) = state.collab_manager.handle_client_message(
                    hash,
                    crate::collab::CollabClientMessage::CreateSnapshot {
                        peer_id: String::from("local_studio"),
                        label: bookmark_name.clone(),
                    },
                )
            {
                eprintln!("[JjCreateNamedSnapshot] collab snapshot sync warning: {err}");
            }
            persist_studio_state_to_disk(state);
            Some(snapshot_document_and_studio_response(state))
        }
        StudioDomainEvent::JjCheckoutRevision { target_rev } => {
            let resolved = resolve_jj_rev_query(&state.jj_repo, target_rev);
            Some(
                match state
                    .jj_repo
                    .checkout_revision(&resolved, current_unix_ms())
                {
                    Ok(_) => commit_jj_mutation_response(state),
                    Err(message) => StudioBridgeResponse::Error { message },
                },
            )
        }
        StudioDomainEvent::DiffJjCommits {
            from_rev,
            to_rev,
            workspace_files,
        } => Some(handle_diff_jj_commits(
            state,
            from_rev.as_deref(),
            to_rev.as_deref(),
            workspace_files,
        )),
        StudioDomainEvent::ApplyDeepLink { uri } => Some(handle_apply_deep_link(state, uri)),
        StudioDomainEvent::MergeJjCommits {
            base_commit_id,
            side_a_commit_id,
            side_b_commit_id,
        } => Some(
            match state.jj_repo.merge_commits(
                &JjCommitId(base_commit_id.clone()),
                &JjCommitId(side_a_commit_id.clone()),
                &JjCommitId(side_b_commit_id.clone()),
                current_unix_ms(),
            ) {
                Ok(_) => commit_jj_mutation_response(state),
                Err(message) => StudioBridgeResponse::Error { message },
            },
        ),
        StudioDomainEvent::AuditionMergeConflictSide {
            file_path,
            side_index,
        } => Some(handle_audition_merge_conflict_side(
            state,
            file_path,
            *side_index,
        )),
        StudioDomainEvent::ResolveMergeConflict {
            file_path,
            chosen_side_index,
        } => Some(
            match crate::ffi_workspace_ext::resolve_jj_conflict_and_rederive(
                state,
                file_path,
                *chosen_side_index,
                current_unix_ms(),
            ) {
                Ok(()) => {
                    persist_studio_state_to_disk(state);
                    snapshot_document_and_studio_response(state)
                }
                Err(message) => StudioBridgeResponse::Error { message },
            },
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
        ffi_studio_state::StudioDomainEvent,
    };

    #[test]
    fn gate_r_c3_native_ffi_is_remote_selective_undo_preserves_remote_peer_edits() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inst = TonaNativeStudioInstance::new(48_000.0, dir.path().to_path_buf())
            .expect("create native studio");

        let base = "bpm: 120\nkick = Drum(#kick)\nbass = Saw(cutoff: 400hz)\n";
        let local_1 = "bpm: 124\nkick = Drum(#kick)\nbass = Saw(cutoff: 400hz)\n";
        let local_2 = "bpm: 128\nkick = Drum(#kick)\nbass = Saw(cutoff: 400hz)\n";
        let remote_1 = "// 🎹 peer_edit\nbpm: 128\nkick = Drum(#kick)\nbass = Saw(cutoff: 900hz)\n";

        let _r0 = inst.execute_command(StudioBridgeRequest::LoadScript {
            code: String::from(base),
            quantized: false,
        });
        let _r1 = inst.execute_command(StudioBridgeRequest::LoadScript {
            code: String::from(local_1),
            quantized: false,
        });
        let _r2 = inst.execute_command(StudioBridgeRequest::LoadScript {
            code: String::from(local_2),
            quantized: false,
        });

        // Parse wire JSON with `"cmd": "load_script"` and `"is_remote": true`.
        let remote_json = serde_json::json!({
            "cmd": "load_script",
            "code": remote_1,
            "quantized": true,
            "is_remote": true
        })
        .to_string();
        let parsed_remote: StudioBridgeRequest =
            serde_json::from_str(&remote_json).expect("deserialize load_script is_remote=true");
        assert!(matches!(
            parsed_remote,
            StudioBridgeRequest::LoadRemoteScript {
                quantized: true,
                ..
            }
        ));
        let roundtrip_json = serde_json::to_string(&parsed_remote).expect("serialize remote");
        assert!(roundtrip_json.contains("\"is_remote\":true"));

        let remote_resp = inst.execute_command(parsed_remote);
        match remote_resp {
            StudioBridgeResponse::DocumentUpdated { code, .. } => assert_eq!(code, remote_1),
            other => panic!("Expected DocumentUpdated after remote load, got {other:?}"),
        }

        // First JjUndo must revert ONLY local_2 (128 -> 124) and preserve remote comment + 900hz!
        match inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::JjUndo,
        }) {
            StudioBridgeResponse::DocumentUpdated { code, .. } => {
                assert_eq!(
                    code,
                    "// 🎹 peer_edit\nbpm: 124\nkick = Drum(#kick)\nbass = Saw(cutoff: 900hz)\n"
                );
            }
            other => panic!("Expected DocumentUpdated after selective undo #1, got {other:?}"),
        }

        // Second JjUndo must revert local_1 (124 -> 120) and STILL preserve remote peer's edits!
        match inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::JjUndo,
        }) {
            StudioBridgeResponse::DocumentUpdated { code, .. } => {
                assert_eq!(
                    code,
                    "// 🎹 peer_edit\nbpm: 120\nkick = Drum(#kick)\nbass = Saw(cutoff: 900hz)\n"
                );
            }
            other => panic!("Expected DocumentUpdated after selective undo #2, got {other:?}"),
        }

        // Redo restores local_1 (120 -> 124) while preserving remote peer's edits!
        match inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::Redo,
        }) {
            StudioBridgeResponse::DocumentUpdated { code, .. } => {
                assert_eq!(
                    code,
                    "// 🎹 peer_edit\nbpm: 124\nkick = Drum(#kick)\nbass = Saw(cutoff: 900hz)\n"
                );
            }
            other => panic!("Expected DocumentUpdated after selective redo, got {other:?}"),
        }
    }
}
