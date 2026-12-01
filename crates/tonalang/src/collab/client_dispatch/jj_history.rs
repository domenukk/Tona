//! Live runtime hot-reload and bounded `jj` commit/diff recording for [`ActiveCollabSession`].

use super::super::{ActiveCollabSession, MAX_REVISION_HISTORY, TELEMETRY_BLOCK_FRAMES, compile};

impl ActiveCollabSession {
    pub(crate) fn sync_lens_and_hot_reload_runtime(&mut self) {
        let compile_res = compile(&self.source);
        self.lens =
            crate::lens::extract_document_lens_with_compile_result(&self.source, &compile_res);
        if let Some(graph) = compile_res.graph {
            if self.runtime.current_graph.is_some() {
                self.runtime.hot_reload_quantized(graph, 0.0);
            } else {
                self.runtime.load_graph(graph, true);
            }
            let (l, r) = self.runtime.render_live_block(TELEMETRY_BLOCK_FRAMES);
            self.last_left = l;
            self.last_right = r;
        }
    }

    pub(crate) fn record_jj_revision_for_file(
        &mut self,
        rel_path: &str,
        old_source: &str,
        new_source: &str,
        description: &str,
        now_ms: u64,
    ) -> (String, String, String) {
        let target_path = if rel_path.trim().is_empty() {
            "main.tona"
        } else {
            rel_path.trim()
        };
        let current_wc_file = self
            .jj_repo
            .get_file_merge(target_path)
            .map(|m| m.active_value().as_str());
        if current_wc_file != Some(old_source) {
            drop(self.jj_repo.snapshot_working_copy(
                target_path,
                old_source.to_string(),
                "sync base",
                now_ms,
            ));
        }
        let prev_cid = self.jj_repo.wc_commit_id.clone();
        let (jj_chg, orphan_cid) = self.jj_repo.jj_new(description, now_ms);
        let jj_cid = self.jj_repo.snapshot_working_copy(
            target_path,
            new_source.to_string(),
            description,
            now_ms,
        );
        if orphan_cid != jj_cid && orphan_cid != prev_cid {
            self.jj_repo.commits.remove(&orphan_cid);
        }
        let mut diff = self
            .jj_repo
            .diff_commits(&prev_cid, &jj_cid)
            .unwrap_or_else(|err| {
                tracing::debug!(error = %err, path = %target_path, "jj diff_commits fell back to unified snippet");
                String::new()
            });
        if diff.trim().is_empty() && old_source != new_source {
            let old_cnt = old_source.lines().count().max(1);
            let new_cnt = new_source.lines().count().max(1);
            diff = format!(
                "--- a/{target_path}\n+++ b/{target_path}\n@@ -1,{old_cnt} +1,{new_cnt} @@\n-{old_source}\n+{new_source}\n"
            );
        }
        self.prune_jj_commit_history();
        (jj_chg.0, jj_cid.0, diff)
    }

    fn prune_jj_commit_history(&mut self) {
        if self.jj_repo.commits.len() <= MAX_REVISION_HISTORY {
            return;
        }
        let mut protected = alloc::collections::BTreeSet::new();
        protected.insert(self.jj_repo.wc_commit_id.clone());
        for cid in self.jj_repo.bookmarks.values() {
            protected.insert(cid.clone());
        }
        let mut depth_from_wc = std::collections::HashMap::new();
        let mut cursor = Some(self.jj_repo.wc_commit_id.clone());
        let mut depth = 0usize;
        while let Some(cid) = cursor {
            if depth_from_wc.contains_key(&cid) {
                break;
            }
            depth_from_wc.insert(cid.clone(), depth);
            depth += 1;
            cursor = self
                .jj_repo
                .commits
                .get(&cid)
                .and_then(|c| c.parent_ids.first().cloned());
        }
        let total_commits = self.jj_repo.commits.len();
        let mut candidates: Vec<(std::cmp::Reverse<usize>, u64, crate::workspace::JjCommitId)> =
            self.jj_repo
                .commits
                .iter()
                .filter(|(cid, _)| !protected.contains(*cid))
                .map(|(cid, commit)| {
                    let d = depth_from_wc.get(cid).copied().unwrap_or(total_commits);
                    (std::cmp::Reverse(d), commit.timestamp_ms, cid.clone())
                })
                .collect();
        candidates.sort();
        let excess = self
            .jj_repo
            .commits
            .len()
            .saturating_sub(MAX_REVISION_HISTORY);
        for (_, _, cid) in candidates.into_iter().take(excess) {
            self.jj_repo.commits.remove(&cid);
        }
    }
}
