//! AST-aware 3-way `.tona` merging, conflict resolution, copy-on-write project forking, and remix proposals.

use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec,
    vec::Vec,
};

use super::{
    ForkOriginMetadata, JjChangeId, JjCommitId, JjMerge, JjTreeEntry, RemixProposal, TonaJjRepo,
    TonaWorkspace,
};
use crate::{
    lens::{apply_value_scrub, extract_document_lens},
    types::CompileResult,
};

impl TonaJjRepo {
    /// Performs an AST-aware 3-way merge between `side_a_id` and `side_b_id` relative to `base_id`.
    /// # Errors
    /// Returns an error string if any commit ID is missing.
    pub fn merge_commits(
        &mut self,
        base_id: &JjCommitId,
        side_a_id: &JjCommitId,
        side_b_id: &JjCommitId,
        timestamp_ms: u64,
    ) -> Result<JjCommitId, String> {
        let (base, side_a, side_b) = (
            self.get_commit(base_id)?,
            self.get_commit(side_a_id)?,
            self.get_commit(side_b_id)?,
        );
        let all_paths: BTreeSet<String> = base
            .tree
            .files
            .keys()
            .chain(side_a.tree.files.keys())
            .chain(side_b.tree.files.keys())
            .cloned()
            .collect();

        let mut merged_files = BTreeMap::new();
        for path in all_paths {
            let bv = base.tree.files.get(&path).map(JjMerge::active_value);
            let av = side_a.tree.files.get(&path).map(JjMerge::active_value);
            let b_val = side_b.tree.files.get(&path).map(JjMerge::active_value);
            let entry = if av == b_val || b_val == bv {
                let Some(s) = av.or(b_val) else { continue };
                JjMerge::Resolved(s.clone())
            } else if av == bv {
                let Some(s) = b_val else { continue };
                JjMerge::Resolved(s.clone())
            } else {
                three_way_merge_vs_source(
                    bv.map_or("", String::as_str),
                    av.map_or("", String::as_str),
                    b_val.map_or("", String::as_str),
                )
            };
            merged_files.insert(path, entry);
        }

        if let Some(main_merge) = merged_files
            .get(crate::workspace::manifest::DEFAULT_MASTER_SOURCE)
            .cloned()
        {
            let main_changed = base
                .tree
                .files
                .get(crate::workspace::manifest::DEFAULT_MASTER_SOURCE)
                != side_a
                    .tree
                    .files
                    .get(crate::workspace::manifest::DEFAULT_MASTER_SOURCE)
                || base
                    .tree
                    .files
                    .get(crate::workspace::manifest::DEFAULT_MASTER_SOURCE)
                    != side_b
                        .tree
                        .files
                        .get(crate::workspace::manifest::DEFAULT_MASTER_SOURCE);
            if main_changed {
                let imported: BTreeSet<String> =
                    crate::workspace::discover_tracks_from_main_imports(main_merge.active_value())
                        .into_iter()
                        .map(|(rel, _)| rel)
                        .collect();
                for (path, entry) in &mut merged_files {
                    if path.starts_with("tracks/")
                        && path.ends_with(crate::workspace::VS_FILE_EXTENSION_WITH_DOT)
                        && !imported.contains(path)
                    {
                        let lane_src = crate::lens::extract_lane_source_from_main(
                            path,
                            main_merge.active_value(),
                        );
                        if !lane_src.is_empty() {
                            *entry = JjMerge::Resolved(lane_src);
                        }
                    }
                }
            }
        }

        let mut sample_cas_refs = base.tree.sample_cas_refs;
        for (k, v) in side_a
            .tree
            .sample_cas_refs
            .iter()
            .chain(&side_b.tree.sample_cas_refs)
        {
            sample_cas_refs.insert(k.clone(), v.clone());
        }
        let tree = JjTreeEntry {
            files: merged_files,
            sample_cas_refs,
        };
        let tree_hash = Self::compute_tree_hash(&tree);
        let chg = JjChangeId::derive(
            side_a_id.as_str(),
            u128::from(timestamp_ms) * 1_000_000,
            &tree_hash,
            self.change_seq,
        );
        self.change_seq = self.change_seq.saturating_add(1);
        let desc = format!("merge {side_a_id} and {side_b_id}");
        let parents = vec![side_a_id.clone(), side_b_id.clone()];
        Ok(self.commit_and_record(chg, parents, tree, &desc, timestamp_ms))
    }

    #[must_use]
    pub fn compile_working_copy(&self) -> CompileResult {
        let Some(wc) = self.working_copy_commit() else {
            return crate::compile("");
        };
        let mut master = String::from(
            r#"bpm: 128
root: C3
scale: #minor
"#,
        );
        let mut tracks = BTreeMap::new();
        for (path, mv) in &wc.tree.files {
            if path == "main.tona" {
                master.clone_from(mv.active_value());
            } else if path.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
            }) {
                tracks.insert(path.clone(), mv.active_value().clone());
            }
        }
        TonaWorkspace::from_bare_sources(master, tracks).compile_full_workspace()
    }

    /// Resolves a [`JjMerge::Conflicted`] file in `@` and auto-rebases descendant commits.
    /// # Errors
    /// Returns an error string if `file_path` is not conflicted or `side_index` is out of bounds.
    pub fn resolve_conflict_choose_side(
        &mut self,
        file_path: &str,
        side_index: usize,
        timestamp_ms: u64,
    ) -> Result<JjCommitId, String> {
        let old_wc_id = self.wc_commit_id.clone();
        let Some(JjMerge::Conflicted { sides, .. }) = self.get_file_merge(file_path) else {
            return Err(format!("'{file_path}' is not in a conflicted state"));
        };
        let chosen = sides
            .get(side_index)
            .cloned()
            .ok_or_else(|| format!("Conflict side {side_index} out of bounds"))?;
        let mut updated_files = vec![(String::from(file_path), chosen.clone())];
        if file_path == crate::workspace::manifest::DEFAULT_MASTER_SOURCE
            && let Some(wc) = self.working_copy_commit()
        {
            let imported: BTreeSet<String> =
                crate::workspace::discover_tracks_from_main_imports(&chosen)
                    .into_iter()
                    .map(|(rel, _)| rel)
                    .collect();
            for path in wc.tree.files.keys() {
                if path.starts_with("tracks/")
                    && path.ends_with(crate::workspace::VS_FILE_EXTENSION_WITH_DOT)
                    && !imported.contains(path)
                {
                    let lane_src = crate::lens::extract_lane_source_from_main(path, &chosen);
                    if !lane_src.is_empty() {
                        updated_files.push((path.clone(), lane_src));
                    }
                }
            }
        }
        let resolved_id =
            self.snapshot_working_copy_multi(updated_files, None, "resolve conflict", timestamp_ms);

        for c in self.commits.values_mut() {
            if c.commit_id != resolved_id && c.parent_ids.contains(&old_wc_id) {
                for p in &mut c.parent_ids {
                    if *p == old_wc_id {
                        *p = resolved_id.clone();
                    }
                }
                c.tree
                    .files
                    .insert(String::from(file_path), JjMerge::Resolved(chosen.clone()));
            }
        }
        Ok(resolved_id)
    }

    #[must_use]
    pub fn fork_project(
        &self,
        new_author_peer_id: &str,
        new_author_name: &str,
        upstream_session_hash: &str,
        timestamp_ms: u64,
    ) -> Self {
        let mut forked = self.clone();
        forked.author_peer_id = String::from(new_author_peer_id);
        forked.author_name = String::from(new_author_name);
        forked.fork_origin = Some(ForkOriginMetadata {
            upstream_session_hash: String::from(upstream_session_hash),
            upstream_change_id: self.wc_change_id.clone(),
            upstream_commit_id: self.wc_commit_id.clone(),
            upstream_author: self.author_name.clone(),
        });
        let (_fork_change_id, _fork_commit_id) =
            forked.jj_new("forked project working copy", timestamp_ms);
        forked
    }

    #[must_use]
    pub fn create_remix_proposal(&self, title: &str) -> RemixProposal {
        let target_commit_id = self.fork_origin.as_ref().map_or_else(
            || self.wc_commit_id.clone(),
            |o| o.upstream_commit_id.clone(),
        );
        let mut modified_files = Vec::new();
        if let (Some(wc), Some(up)) = (
            self.working_copy_commit(),
            self.commits.get(&target_commit_id),
        ) {
            for (path, mv) in &wc.tree.files {
                if up.tree.files.get(path) != Some(mv) {
                    modified_files.push(path.clone());
                }
            }
        }
        RemixProposal {
            proposal_id: format!("remix_{}_{}", self.wc_change_id, &self.wc_commit_id.0[..8]),
            source_change_id: self.wc_change_id.clone(),
            source_commit_id: self.wc_commit_id.clone(),
            target_commit_id,
            author_name: self.author_name.clone(),
            title: String::from(title),
            modified_files,
        }
    }
}

fn three_way_merge_vs_source(base: &str, side_a: &str, side_b: &str) -> JjMerge<String> {
    let (base_lens, a_lens, b_lens) = (
        extract_document_lens(base),
        extract_document_lens(side_a),
        extract_document_lens(side_b),
    );
    for b_val in &b_lens.in_code_values {
        let bm = base_lens
            .in_code_values
            .iter()
            .find(|v| v.owner_id == b_val.owner_id && v.param_name == b_val.param_name);
        let am = a_lens
            .in_code_values
            .iter()
            .find(|v| v.owner_id == b_val.owner_id && v.param_name == b_val.param_name);
        if let (Some(bv), Some(av)) = (bm, am)
            && av.raw_text != bv.raw_text
            && b_val.raw_text != bv.raw_text
            && av.raw_text != b_val.raw_text
        {
            return JjMerge::Conflicted {
                base: Box::new(String::from(base)),
                sides: vec![String::from(side_a), String::from(side_b)],
            };
        }
    }
    let mut merged: Vec<String> = side_a.lines().map(String::from).collect();
    for (bl, b_new) in base.lines().zip(side_b.lines()) {
        if b_new == bl {
            continue;
        }
        if let Some(pos) = merged.iter().position(|l| l == bl) {
            merged[pos] = String::from(b_new);
        } else if extract_document_lens(bl).in_code_values.is_empty() {
            return JjMerge::Conflicted {
                base: Box::new(String::from(base)),
                sides: vec![String::from(side_a), String::from(side_b)],
            };
        }
    }
    let mut out = merged.join("\n");
    if side_a.ends_with('\n') || side_b.ends_with('\n') {
        out.push('\n');
    }
    for (bv, nbv) in base_lens.in_code_values.iter().zip(&b_lens.in_code_values) {
        if bv.raw_text != nbv.raw_text
            && let Some(val) = nbv.numeric_value
            && let Some(t) = extract_document_lens(&out)
                .in_code_values
                .into_iter()
                .find(|v| v.owner_id == bv.owner_id && v.param_name == bv.param_name)
        {
            match apply_value_scrub(
                &out,
                t.span.start_byte,
                t.span.end_byte,
                val,
                nbv.unit.as_deref(),
            ) {
                Ok(r) => {
                    out = r.new_source;
                }
                Err(err) => {
                    tracing::debug!(
                        owner_id = %bv.owner_id,
                        param_name = %bv.param_name,
                        error = %err,
                        "Skipped value scrub during 3-way merge"
                    );
                }
            }
        }
    }
    JjMerge::Resolved(out)
}

impl super::TonaJjRepo {
    pub(super) fn prune_unreferenced_commits(&mut self) {
        if self.commits.len() <= super::MAX_JJ_OP_LOG_ENTRIES {
            return;
        }
        let mut keep = alloc::collections::BTreeSet::new();
        keep.insert(self.wc_commit_id.clone());
        for cid in self.bookmarks.values() {
            keep.insert(cid.clone());
        }
        if let Some(ref origin) = self.fork_origin {
            keep.insert(origin.upstream_commit_id.clone());
        }
        for op in &self.op_log {
            keep.insert(op.wc_commit_id.clone());
            for cid in op.bookmarks.values() {
                keep.insert(cid.clone());
            }
        }
        let direct_roots: alloc::vec::Vec<super::JjCommitId> = keep.iter().cloned().collect();
        for cid in direct_roots {
            if let Some(commit) = self.commits.get(&cid) {
                for parent in &commit.parent_ids {
                    keep.insert(parent.clone());
                }
            }
        }
        self.commits.retain(|cid, _| keep.contains(cid));
    }
}
