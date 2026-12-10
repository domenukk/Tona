//! Embedded [`TonaJjRepo`] version-control integration for `WasmStudioWorker` (`M25.3`).
//!
//! Wires real in-memory Jujutsu (`jj`) DAG commits, named bookmarks, revision checkouts,
//! snapshot restores, branch/project forks, 3-way merges, conflict resolution, and
//! non-destructive conflict-side cue auditioning inside the WASM Studio Worker.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use serde::Serialize;
use tonalang::workspace::{JjCommitId, JjMerge, TonaJjRepo, TonaWorkspace};

use crate::{
    bridge_commands::BridgeCommandRequest, bridge_events::ev_str, worker::WasmStudioWorker,
};

#[derive(Debug, Serialize)]
struct JjDiffComputedDto {
    status: &'static str,
    from_rev: String,
    to_rev: String,
    unified_diff: String,
    changed_files: Vec<String>,
}

const JJ_REPO_BLOB_NAME: &str = "jj_repo.json";
const INITIAL_JJ_CLOCK_MS: u64 = 1_700_000_000_000;

fn extract_ev_usize(ev: Option<&serde_json::Value>, key: &str) -> Option<usize> {
    let val = ev?.get(key)?;
    if let Some(u) = val.as_u64() {
        match usize::try_from(u) {
            Ok(idx) => Some(idx),
            Err(err) => {
                tracing::debug!("extract_ev_usize overflow for '{key}' ({u}): {err}");
                None
            }
        }
    } else if let Some(f) = val.as_f64()
        && f.is_finite()
        && f >= 0.0
    {
        Some(f as usize)
    } else if let Some(s) = val.as_str() {
        match s.trim().parse::<usize>() {
            Ok(idx) => Some(idx),
            Err(err) => {
                tracing::debug!("extract_ev_usize invalid usize for '{key}' ('{s}'): {err}");
                None
            }
        }
    } else {
        None
    }
}

/// Builds a fresh [`TonaJjRepo`] initialized from a `.tona` script and BPM.
#[must_use]
pub fn build_initial_wasm_jj_repo(code: &str, bpm: f64) -> TonaJjRepo {
    let safe_bpm = if (1.0..=999.0).contains(&bpm) {
        bpm
    } else {
        128.0
    };
    let mut ws = TonaWorkspace::new_starter("Tona Studio Project", safe_bpm);
    ws.master_source = String::from(code);
    let ws_files = tonalang::lens::workspace_files_from_source(code);
    for (rel_path, content) in &ws_files {
        if let Some(track_id) = rel_path
            .strip_prefix("tracks/")
            .and_then(|s| s.strip_suffix(".tona"))
        {
            ws.upsert_track(track_id, track_id, "#00E5FF", content);
        }
    }
    let mut repo = TonaJjRepo::init(&ws, "local_studio", INITIAL_JJ_CLOCK_MS);
    let mut initial_files: Vec<(String, String)> =
        alloc::vec![(String::from("main.tona"), String::from(code))];
    for (rel_path, content) in ws_files {
        if rel_path != "main.tona" {
            initial_files.push((rel_path, content));
        }
    }
    let cid = repo.snapshot_working_copy_multi(
        initial_files,
        None,
        "Initial studio working copy",
        INITIAL_JJ_CLOCK_MS,
    );
    repo.set_bookmark("main", cid);
    repo
}

impl WasmStudioWorker {
    pub(crate) const fn next_jj_timestamp_ms(&mut self) -> u64 {
        if self.jj_clock_ms < INITIAL_JJ_CLOCK_MS {
            self.jj_clock_ms = INITIAL_JJ_CLOCK_MS;
        }
        self.jj_clock_ms = self.jj_clock_ms.saturating_add(1_000);
        self.jj_clock_ms
    }

    fn scoped_idb_jj_repo_key(&self) -> String {
        format!("project:{}:jj_repo", self.project_id)
    }

    pub(crate) fn flush_dirty_jj_repo_to_stores(&mut self) {
        if self.jj_repo_dirty {
            self.persist_jj_repo_to_stores();
        }
    }

    pub(crate) fn persist_jj_repo_to_stores(&mut self) {
        self.jj_repo_dirty = false;
        match serde_json::to_vec(&self.jj_repo) {
            Ok(bytes) => {
                if !self.project_id.trim().is_empty() {
                    let idb_key = self.scoped_idb_jj_repo_key();
                    self.idb.put(crate::idb_store::IdbRecord::new(
                        idb_key,
                        self.core.state().revision.0,
                        bytes.clone(),
                        crate::worker::now_epoch_ms() as f64,
                    ));
                    if let Err(err) = self.opfs.save_named_blob(JJ_REPO_BLOB_NAME, &bytes) {
                        tracing::warn!("persist_jj_repo_to_stores OPFS warning: {err}");
                    }
                }
            }
            Err(err) => {
                tracing::warn!("persist_jj_repo_to_stores serialize error: {err}");
            }
        }
    }

    pub(crate) fn restore_jj_repo_from_stores(&mut self) {
        let global_presets = self.load_user_device_presets_json();
        if global_presets != "[]" {
            self.sync_global_presets_into_preferences_json(&global_presets);
        }
        let global_song_presets = self.load_user_song_presets_json();
        if global_song_presets.trim() != "[]" {
            self.sync_global_song_presets_into_preferences_json(&global_song_presets);
        }
        let candidate_bytes = self.opfs.read_named_blob(JJ_REPO_BLOB_NAME).or_else(|| {
            let key = self.scoped_idb_jj_repo_key();
            self.idb.get(&key).map(|rec| rec.data.clone())
        });
        if let Some(bytes) = candidate_bytes {
            match serde_json::from_slice::<TonaJjRepo>(&bytes) {
                Ok(restored) => {
                    let max_ts = restored
                        .commits
                        .values()
                        .map(|c| c.timestamp_ms)
                        .chain(restored.op_log.iter().map(|op| op.timestamp_ms))
                        .max()
                        .unwrap_or(INITIAL_JJ_CLOCK_MS);
                    self.jj_clock_ms = self.jj_clock_ms.max(max_ts);
                    self.jj_repo = restored;
                    return;
                }
                Err(err) => {
                    tracing::warn!("restore_jj_repo_from_stores JSON decode warning: {err}");
                }
            }
        }
        let code = self.core.state().code_text.clone();
        let bpm = self.core.state().transport.bpm;
        self.jj_repo = build_initial_wasm_jj_repo(&code, bpm);
    }

    /// Synchronizes the current [`StudioCore`] multi-file working-copy `.vs` tree into [`TonaJjRepo`] (`M41.10`).
    pub(crate) fn sync_working_copy_to_jj_repo(&mut self, description: &str) {
        let code = self.core.state().code_text.clone();
        let ws_files = if self.core.state().workspace_files.is_empty() {
            tonalang::lens::workspace_files_from_source(&code)
        } else {
            self.core.state().workspace_files()
        };
        let mut full_map: BTreeMap<String, String> = BTreeMap::new();
        let main_entry = if code.trim().is_empty()
            || !tonalang::workspace::discover_tracks_from_main_imports(&code).is_empty()
        {
            ws_files
                .get("main.tona")
                .filter(|m| !m.trim().is_empty())
                .cloned()
                .unwrap_or(code)
        } else {
            code
        };
        full_map.insert(String::from("main.tona"), main_entry);
        for (rel_path, content) in ws_files {
            if !matches!(
                rel_path.as_str(),
                "main.tona"
                    | "main.vs"
                    | ".tona_project_meta.json"
                    | ".vibe_project_meta.json"
                    | "project_meta.json"
            ) {
                full_map.insert(rel_path, content);
            }
        }
        let cas_refs = self.opfs.active_sample_cas_refs_map();
        let cas_opt = (!cas_refs.is_empty()).then_some(cas_refs);
        let prev_commit = self.jj_repo.wc_commit_id.clone();
        let ts = self.next_jj_timestamp_ms();
        let next_commit = self
            .jj_repo
            .sync_working_copy_tree(full_map, cas_opt, description, ts);
        if next_commit != prev_commit {
            self.jj_repo_dirty = true;
        }
    }

    /// Extracts the active multi-file `.vs` tree from [`TonaJjRepo`]'s working-copy commit and applies it to [`StudioCore`].
    pub(crate) fn apply_jj_working_copy_to_studio(&mut self) -> (serde_json::Value, bool) {
        let Some(wc) = self.jj_repo.working_copy_commit().cloned() else {
            return self.build_document_updated_response(false);
        };
        let raw_main = wc.tree.files.get("main.tona").map_or_else(
            || self.core.state().code_text.clone(),
            |m| m.active_value().clone(),
        );
        let mut combined = raw_main.clone();

        let wc_all_vs: BTreeMap<String, String> = wc
            .tree
            .files
            .iter()
            .filter(|(path, _)| {
                path.as_str() != ".tona_project_meta.json"
                    && path.as_str() != ".vibe_project_meta.json"
                    && path.as_str() != "project_meta.json"
            })
            .map(|(path, merge_val)| (path.clone(), merge_val.active_value().clone()))
            .collect();
        let wc_track_files: BTreeMap<String, String> = wc_all_vs
            .iter()
            .filter(|(path, _)| {
                path.starts_with("tracks/")
                    && std::path::Path::new(path.as_str())
                        .extension()
                        .is_some_and(|ext| {
                            ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
                        })
            })
            .map(|(path, src)| (path.clone(), src.clone()))
            .collect();

        let has_main_imports =
            !tonalang::workspace::discover_tracks_from_main_imports(&combined).is_empty();
        if has_main_imports {
            if !wc_track_files.is_empty() {
                combined = tonalang::ffi_offline_render::recompose_workspace_source_for_export(
                    &combined, &wc_all_vs,
                );
            }
        } else if !wc_track_files.is_empty() {
            match tonalang::workspace::explode_into_lane_files(&combined) {
                Ok(mut lws) => {
                    let mut any_lane_diff = false;
                    for (path, wc_lane_src) in &wc_track_files {
                        let track_id = path
                            .strip_prefix("tracks/")
                            .and_then(|s| s.strip_suffix(".tona"))
                            .unwrap_or(path.as_str());
                        if let Some(existing) = lws
                            .lanes
                            .iter_mut()
                            .find(|l| l.path == *path || l.track == track_id)
                        {
                            if existing.source.trim() != wc_lane_src.trim() {
                                existing.source.clone_from(wc_lane_src);
                                any_lane_diff = true;
                            }
                        } else if !wc_lane_src.trim().is_empty() {
                            lws.lanes.push(tonalang::workspace::LaneFile {
                                track: String::from(track_id),
                                path: path.clone(),
                                source: wc_lane_src.clone(),
                            });
                            any_lane_diff = true;
                        }
                    }
                    if any_lane_diff {
                        combined = tonalang::workspace::join_lane_files(&lws);
                    }
                }
                Err(err) => {
                    tracing::debug!(
                        "apply_jj_working_copy_to_studio lane explode fallback skipped: {err}"
                    );
                }
            }
        }

        let prev_ws_rev = self.core.state().workspace_rev;
        let prev_files = self.core.state().workspace_files();
        if let Err(err) =
            self.core
                .apply_intent(tona_studio_protocol::intent::StudioIntent::EditCodeText {
                    new_text: combined.clone(),
                })
        {
            tracing::debug!("apply_jj_working_copy_to_studio direct fallback update: {err}");
            self.core.state_mut().code_text.clone_from(&combined);
            self.core.state_mut().bump_revision();
        }
        let lens_arc = tonalang::lens::extract_document_lens_arc(&combined);
        tona_studio_core::sync_state_with_document_lens(self.core.state_mut(), &lens_arc);

        let mut next_files = tonalang::lens::workspace_files_from_source(&combined);
        if has_main_imports {
            next_files.insert(String::from("main.tona"), raw_main);
        }
        for (path, merge_val) in &wc.tree.files {
            if path != ".tona_project_meta.json"
                && path != ".vibe_project_meta.json"
                && path != "project_meta.json"
                && path != "main.tona"
            {
                next_files.insert(path.clone(), merge_val.active_value().clone());
            }
        }
        let changed = tonalang::lens::diff_workspace_files(&prev_files, &next_files);
        if !changed.is_empty() && self.core.state().workspace_rev == prev_ws_rev {
            self.core.state_mut().workspace_rev = prev_ws_rev.saturating_add(1);
        }
        self.core.state_mut().workspace_files = next_files;
        self.core.state_mut().last_changed_files = changed;
        self.bump_workspace_cache_epoch();
        self.jj_repo_dirty = true;
        self.persist_jj_repo_to_stores();
        self.build_document_updated_response(true)
    }

    /// Builds `jj_*`, `active_conflicts`, and `musical_conflicts` JSON fields from [`TonaJjRepo`].
    pub(crate) fn build_jj_studio_state_fields(
        &self,
    ) -> serde_json::Map<String, serde_json::Value> {
        use crate::wasm_dtos::{
            JjActiveConflictDto, JjHistoryEntryDto, JjMusicalConflictDto, JjSnapshotEntryDto,
            to_json_val,
        };
        type JjHistoryCacheKey = (String, Vec<String>, bool);
        type JjHistoryCacheMap = BTreeMap<JjHistoryCacheKey, serde_json::Value>;
        std::thread_local! {
            static JJ_HISTORY_CACHE: core::cell::RefCell<JjHistoryCacheMap> =
                const { core::cell::RefCell::new(BTreeMap::new()) };
        }

        let mut out = serde_json::Map::new();
        out.insert(
            String::from("jj_working_copy_change_id"),
            serde_json::Value::String(String::from(self.jj_repo.wc_change_id.as_str())),
        );
        out.insert(
            String::from("jj_working_copy_commit_id"),
            serde_json::Value::String(String::from(self.jj_repo.wc_commit_id.as_str())),
        );
        out.insert(
            String::from("jj_op_count"),
            serde_json::Value::from(self.jj_repo.op_log.len()),
        );
        out.insert(
            String::from("forked_from_change_id"),
            match &self.jj_repo.fork_origin {
                Some(origin) => {
                    serde_json::Value::String(String::from(origin.upstream_change_id.as_str()))
                }
                None => serde_json::Value::Null,
            },
        );

        let mut snapshots: Vec<(u64, String, serde_json::Value)> = self
            .jj_repo
            .bookmarks
            .iter()
            .filter_map(|(name, cid)| {
                let commit = self.jj_repo.commits.get(cid)?;
                Some((
                    commit.timestamp_ms,
                    name.clone(),
                    to_json_val(&JjSnapshotEntryDto {
                        bookmark_name: name,
                        change_id: commit.change_id.as_str(),
                        commit_id: commit.commit_id.as_str(),
                        description: &commit.description,
                        timestamp_ms: commit.timestamp_ms,
                    }),
                ))
            })
            .collect();
        snapshots.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let jj_snapshots: Vec<serde_json::Value> =
            snapshots.into_iter().map(|(_, _, v)| v).collect();
        out.insert(
            String::from("jj_snapshots"),
            serde_json::Value::Array(jj_snapshots),
        );

        let mut commit_bookmarks: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (bk, cid) in &self.jj_repo.bookmarks {
            commit_bookmarks
                .entry(cid.as_str().to_string())
                .or_default()
                .push(bk.clone());
        }
        let mut commits_sorted: Vec<_> = self.jj_repo.commits.values().collect();
        commits_sorted.sort_by(|a, b| {
            b.timestamp_ms
                .cmp(&a.timestamp_ms)
                .then_with(|| b.commit_id.0.cmp(&a.commit_id.0))
        });
        let jj_history: Vec<serde_json::Value> = JJ_HISTORY_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.len() > 128 {
                cache.clear();
            }
            commits_sorted
                .into_iter()
                .take(32)
                .map(|c| {
                    let mut bks_vec = Vec::new();
                    if let Some(list) = commit_bookmarks.get(c.commit_id.as_str()) {
                        bks_vec.clone_from(list);
                    }
                    let is_wc = c.commit_id == self.jj_repo.wc_commit_id;
                    let key = (c.commit_id.0.clone(), bks_vec, is_wc);
                    if let Some(hit) = cache.get(&key) {
                        return hit.clone();
                    }
                    let val = to_json_val(&JjHistoryEntryDto {
                        change_id: c.change_id.as_str(),
                        commit_id: c.commit_id.as_str(),
                        description: &c.description,
                        timestamp_ms: c.timestamp_ms,
                        bookmarks: &key.1,
                        is_working_copy: is_wc,
                    });
                    cache.insert(key, val.clone());
                    val
                })
                .collect()
        });
        out.insert(
            String::from("jj_history"),
            serde_json::Value::Array(jj_history),
        );

        let mut active_conflicts = Vec::new();
        let mut musical_conflicts = Vec::new();
        if let Some(wc) = self.jj_repo.working_copy_commit() {
            for (path, merge_val) in &wc.tree.files {
                if path != ".tona_project_meta.json"
                    && let JjMerge::Conflicted { base, sides } = merge_val
                {
                    let side_a = sides.first().map_or("", String::as_str);
                    let side_b = sides.get(1).map_or("", String::as_str);
                    let idx = active_conflicts.len();
                    let conflict_id = format!("conflict_{idx}_{path}");
                    active_conflicts.push(to_json_val(&JjActiveConflictDto {
                        conflict_id: &conflict_id,
                        file_path: path,
                        base,
                        sides,
                    }));
                    musical_conflicts.push(to_json_val(&JjMusicalConflictDto {
                        conflict_id: &conflict_id,
                        file_path: path,
                        base_source: base,
                        side_a_source: side_a,
                        side_b_source: side_b,
                        sides,
                    }));
                }
            }
        }
        out.insert(
            String::from("active_conflicts"),
            serde_json::Value::Array(active_conflicts),
        );
        out.insert(
            String::from("merge_conflicts"),
            serde_json::Value::Array(musical_conflicts.clone()),
        );
        out.insert(
            String::from("musical_conflicts"),
            serde_json::Value::Array(musical_conflicts),
        );
        out
    }

    fn resolve_target_rev_query(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed == "@" || trimmed.eq_ignore_ascii_case("head") {
            return self.jj_repo.wc_change_id.as_str().to_string();
        }
        if self.jj_repo.bookmarks.contains_key(trimmed) {
            return String::from(trimmed);
        }
        if let Some(c) = self
            .jj_repo
            .commits
            .values()
            .filter(|c| {
                c.change_id.0 == trimmed
                    || c.change_id.0.starts_with(trimmed)
                    || c.commit_id.0 == trimmed
                    || c.commit_id.0.starts_with(trimmed)
            })
            .max_by_key(|c| (c.timestamp_ms, c.commit_id.0.clone()))
        {
            return c.commit_id.0.clone();
        }
        String::from(trimmed)
    }

    /// Dispatches all `jj` snapshot/bookmark/checkout/restore/fork/merge/conflict commands and events.
    pub(crate) fn execute_jj_vcs_action(
        &mut self,
        action: &str,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> Option<(serde_json::Value, bool)> {
        use crate::wasm_dtos::{WorkletAuditionConflictCmd, error_response_val};

        match action {
            "create_jj_snapshot" | "jj_create_keyframe_snapshot" | "collab_create_snapshot" => {
                self.sync_working_copy_to_jj_repo("Pre-snapshot working copy sync");
                let label = ev
                    .and_then(|e| {
                        ev_str(e, "label")
                            .or_else(|| ev_str(e, "bookmark_name"))
                            .or_else(|| ev_str(e, "name"))
                    })
                    .or(req.label.as_deref())
                    .or(req.bookmark_name.as_deref())
                    .or(req.new_name.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .map_or_else(
                        || format!("snapshot_{}", self.core.state().revision.0),
                        |s| String::from(s.trim()),
                    );
                let ts = self.next_jj_timestamp_ms();
                let (chg, cid) = self.jj_repo.create_snapshot(&label, ts);
                self.persist_jj_repo_to_stores();
                self.core.state_mut().bump_revision();
                let (mut resp, _) = self.build_document_updated_response(true);
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("label"),
                        serde_json::Value::String(label.clone()),
                    );
                    obj.insert(
                        String::from("bookmark_name"),
                        serde_json::Value::String(label),
                    );
                    obj.insert(
                        String::from("change_id"),
                        serde_json::Value::String(String::from(chg.as_str())),
                    );
                    obj.insert(
                        String::from("commit_id"),
                        serde_json::Value::String(String::from(cid.as_str())),
                    );
                }
                Some((resp, true))
            }
            "create_named_snapshot_bookmark"
            | "jj_create_named_snapshot"
            | "create_jj_tag"
            | "jj_create_tag" => {
                self.sync_working_copy_to_jj_repo("Pre-bookmark working copy sync");
                let bookmark = ev
                    .and_then(|e| {
                        ev_str(e, "bookmark_name")
                            .or_else(|| ev_str(e, "label"))
                            .or_else(|| ev_str(e, "name"))
                    })
                    .or(req.bookmark_name.as_deref())
                    .or(req.label.as_deref())
                    .or(req.new_name.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("snapshot")
                    .trim()
                    .to_string();
                let desc = ev
                    .and_then(|e| ev_str(e, "description"))
                    .or(req.description.as_deref())
                    .or(req.prompt.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Named snapshot")
                    .trim()
                    .to_string();
                let ts = self.next_jj_timestamp_ms();
                let (chg, cid) = self.jj_repo.create_named_snapshot(&bookmark, &desc, ts);
                self.persist_jj_repo_to_stores();
                self.core.state_mut().bump_revision();
                let (mut resp, _) = self.build_document_updated_response(true);
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("bookmark_name"),
                        serde_json::Value::String(bookmark),
                    );
                    obj.insert(String::from("description"), serde_json::Value::String(desc));
                    obj.insert(
                        String::from("change_id"),
                        serde_json::Value::String(String::from(chg.as_str())),
                    );
                    obj.insert(
                        String::from("commit_id"),
                        serde_json::Value::String(String::from(cid.as_str())),
                    );
                }
                Some((resp, true))
            }
            "checkout_snapshot_bookmark" | "jj_checkout_revision" | "collab_restore_revision" => {
                let raw_target = ev
                    .and_then(|e| {
                        ev_str(e, "target_rev")
                            .or_else(|| ev_str(e, "bookmark_name"))
                            .or_else(|| ev_str(e, "bookmark"))
                            .or_else(|| ev_str(e, "change_id"))
                            .or_else(|| ev_str(e, "commit_id"))
                            .or_else(|| ev_str(e, "revision"))
                    })
                    .or(req.target_rev.as_deref())
                    .or(req.bookmark_name.as_deref())
                    .or(req.change_id.as_deref())
                    .or(req.commit_id.as_deref())
                    .or(req.new_name.as_deref())
                    .or(req.target_id.as_deref())
                    .unwrap_or("");
                let resolved = self.resolve_target_rev_query(raw_target);
                let ts = self.next_jj_timestamp_ms();
                match self.jj_repo.checkout_revision(&resolved, ts) {
                    Ok((chg, cid)) => {
                        let (mut resp, mutated) = self.apply_jj_working_copy_to_studio();
                        if let Some(obj) = resp.as_object_mut() {
                            obj.insert(
                                String::from("change_id"),
                                serde_json::Value::String(String::from(chg.as_str())),
                            );
                            obj.insert(
                                String::from("commit_id"),
                                serde_json::Value::String(String::from(cid.as_str())),
                            );
                        }
                        Some((resp, mutated))
                    }
                    Err(message) => Some((error_response_val(message), false)),
                }
            }
            "restore_jj_snapshot" | "jj_restore_op" => {
                let maybe_op_id = req.op_id.or_else(|| extract_ev_usize(ev, "op_id"));
                let raw_target = ev
                    .and_then(|e| {
                        ev_str(e, "target_rev")
                            .or_else(|| ev_str(e, "bookmark_name"))
                            .or_else(|| ev_str(e, "bookmark"))
                            .or_else(|| ev_str(e, "change_id"))
                            .or_else(|| ev_str(e, "commit_id"))
                    })
                    .or(req.target_rev.as_deref())
                    .or(req.bookmark_name.as_deref())
                    .or(req.change_id.as_deref())
                    .or(req.commit_id.as_deref())
                    .or(req.new_name.as_deref())
                    .or(req.target_id.as_deref());

                if let Some(target_str) = raw_target.filter(|s| !s.trim().is_empty()) {
                    let resolved = self.resolve_target_rev_query(target_str);
                    let ts = self.next_jj_timestamp_ms();
                    match self.jj_repo.restore_snapshot(&resolved, ts) {
                        Ok((chg, cid)) => {
                            let (mut resp, mutated) = self.apply_jj_working_copy_to_studio();
                            if let Some(obj) = resp.as_object_mut() {
                                obj.insert(
                                    String::from("change_id"),
                                    serde_json::Value::String(String::from(chg.as_str())),
                                );
                                obj.insert(
                                    String::from("commit_id"),
                                    serde_json::Value::String(String::from(cid.as_str())),
                                );
                            }
                            Some((resp, mutated))
                        }
                        Err(message) => Some((error_response_val(message), false)),
                    }
                } else if let Some(op_id) = maybe_op_id {
                    if self.jj_repo.restore_operation(op_id) {
                        Some(self.apply_jj_working_copy_to_studio())
                    } else {
                        Some((
                            error_response_val(format!(
                                "Operation ID {op_id} not found in jj op_log"
                            )),
                            false,
                        ))
                    }
                } else {
                    Some((
                        error_response_val(
                            "restore_jj_snapshot requires target_rev, bookmark_name, or op_id",
                        ),
                        false,
                    ))
                }
            }
            "fork_jj_branch" | "jj_fork_project" | "fork_project" => {
                self.sync_working_copy_to_jj_repo("Pre-fork working copy sync");
                let branch_name = ev
                    .and_then(|e| {
                        ev_str(e, "branch_name")
                            .or_else(|| ev_str(e, "fork_name"))
                            .or_else(|| ev_str(e, "bookmark_name"))
                            .or_else(|| ev_str(e, "new_name"))
                            .or_else(|| ev_str(e, "name"))
                    })
                    .or(req.fork_name.as_deref())
                    .or(req.bookmark_name.as_deref())
                    .or(req.new_name.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("forked_project")
                    .trim()
                    .to_string();
                let raw_base = ev
                    .and_then(|e| {
                        ev_str(e, "target_rev")
                            .or_else(|| ev_str(e, "base_rev"))
                            .or_else(|| ev_str(e, "change_id"))
                            .or_else(|| ev_str(e, "commit_id"))
                    })
                    .or(req.target_rev.as_deref())
                    .or(req.change_id.as_deref())
                    .or(req.commit_id.as_deref())
                    .unwrap_or("@");
                let resolved_base = self.resolve_target_rev_query(raw_base);

                if action == "jj_fork_project" || action == "fork_project" {
                    let author_peer = ev
                        .and_then(|e| ev_str(e, "new_author_peer_id"))
                        .unwrap_or("local_fork_peer");
                    let author_name = ev
                        .and_then(|e| ev_str(e, "new_author_name"))
                        .unwrap_or(&branch_name);
                    let upstream_hash = ev
                        .and_then(|e| ev_str(e, "upstream_session_hash"))
                        .or(req.session_hash.as_deref())
                        .map_or_else(|| self.project_id.clone(), String::from);
                    let ts_fork = self.next_jj_timestamp_ms();
                    self.jj_repo = self.jj_repo.fork_project(
                        author_peer,
                        author_name,
                        &upstream_hash,
                        ts_fork,
                    );
                }

                let ts = self.next_jj_timestamp_ms();
                match self
                    .jj_repo
                    .create_branch_or_fork(&resolved_base, &branch_name, ts)
                {
                    Ok((chg, cid)) => {
                        let ts_checkout = self.next_jj_timestamp_ms();
                        if let Err(err) = self.jj_repo.checkout_revision(&branch_name, ts_checkout)
                        {
                            tracing::warn!("fork_jj_branch checkout warning: {err}");
                        }
                        let (mut resp, _) = self.apply_jj_working_copy_to_studio();
                        if let Some(obj) = resp.as_object_mut() {
                            obj.insert(
                                String::from("fork_name"),
                                serde_json::Value::String(branch_name.clone()),
                            );
                            obj.insert(
                                String::from("branch_name"),
                                serde_json::Value::String(branch_name.clone()),
                            );
                            obj.insert(
                                String::from("bookmark_name"),
                                serde_json::Value::String(branch_name),
                            );
                            obj.insert(String::from("forked"), serde_json::Value::Bool(true));
                            obj.insert(
                                String::from("change_id"),
                                serde_json::Value::String(String::from(chg.as_str())),
                            );
                            obj.insert(
                                String::from("commit_id"),
                                serde_json::Value::String(String::from(cid.as_str())),
                            );
                        }
                        Some((resp, true))
                    }
                    Err(message) => Some((error_response_val(message), false)),
                }
            }
            "merge_jj_commits" => {
                let base_id = ev
                    .and_then(|e| ev_str(e, "base_commit_id"))
                    .or(req.base_commit_id.as_deref())
                    .unwrap_or("");
                let side_a = ev
                    .and_then(|e| ev_str(e, "side_a_commit_id"))
                    .or(req.side_a_commit_id.as_deref())
                    .unwrap_or("");
                let side_b = ev
                    .and_then(|e| ev_str(e, "side_b_commit_id"))
                    .or(req.side_b_commit_id.as_deref())
                    .unwrap_or("");
                let ts = self.next_jj_timestamp_ms();
                match self.jj_repo.merge_commits(
                    &JjCommitId(String::from(base_id)),
                    &JjCommitId(String::from(side_a)),
                    &JjCommitId(String::from(side_b)),
                    ts,
                ) {
                    Ok(merged_cid) => {
                        let has_conflicts = self
                            .jj_repo
                            .working_copy_commit()
                            .is_some_and(|wc| wc.tree.files.values().any(JjMerge::is_conflicted));
                        let (mut resp, mutated) = if has_conflicts {
                            self.persist_jj_repo_to_stores();
                            self.core.state_mut().bump_revision();
                            self.build_document_updated_response(true)
                        } else {
                            self.apply_jj_working_copy_to_studio()
                        };
                        if let Some(obj) = resp.as_object_mut() {
                            obj.insert(
                                String::from("commit_id"),
                                serde_json::Value::String(String::from(merged_cid.as_str())),
                            );
                            obj.insert(
                                String::from("has_conflicts"),
                                serde_json::Value::Bool(has_conflicts),
                            );
                        }
                        Some((resp, mutated))
                    }
                    Err(message) => Some((error_response_val(message), false)),
                }
            }
            "resolve_merge_conflict" | "resolve_musical_conflict" => {
                let side_idx = req
                    .chosen_side_index
                    .or(req.side_index)
                    .or_else(|| extract_ev_usize(ev, "chosen_side_index"))
                    .or_else(|| extract_ev_usize(ev, "side_index"))
                    .unwrap_or_else(|| {
                        let kept = req
                            .kept_side
                            .as_deref()
                            .or_else(|| ev.and_then(|e| ev_str(e, "kept_side")));
                        kept.map_or(0, |s| {
                            usize::from(
                                s.eq_ignore_ascii_case("b")
                                    || s.eq_ignore_ascii_case("remote")
                                    || s.trim() == "1",
                            )
                        })
                    });

                let explicit_path = req
                    .file_path
                    .as_deref()
                    .or_else(|| ev.and_then(|e| ev_str(e, "file_path")))
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| String::from(s.trim()));

                let resolved_path = explicit_path
                    .or_else(|| {
                        let tid = req
                            .track_id
                            .as_deref()
                            .or_else(|| ev.and_then(|e| ev_str(e, "track_id")))?;
                        let candidate = if tid == "main" || tid == "main.tona" {
                            String::from("main.tona")
                        } else if tid.starts_with("tracks/") {
                            String::from(tid)
                        } else {
                            format!("tracks/{tid}.tona")
                        };
                        self.jj_repo
                            .get_file_merge(&candidate)
                            .is_some_and(JjMerge::is_conflicted)
                            .then_some(candidate)
                    })
                    .or_else(|| {
                        self.jj_repo.working_copy_commit().and_then(|wc| {
                            wc.tree.files.iter().find_map(|(path, merge_val)| {
                                merge_val.is_conflicted().then(|| path.clone())
                            })
                        })
                    });

                let Some(target_path) = resolved_path else {
                    return Some((
                        error_response_val("No active merge conflict found in jj working copy"),
                        false,
                    ));
                };

                let custom_expr = req
                    .expression
                    .as_deref()
                    .or_else(|| ev.and_then(|e| ev_str(e, "expression")))
                    .filter(|s| !s.trim().is_empty());

                let ts = self.next_jj_timestamp_ms();
                let res = if let Some(expr_src) = custom_expr {
                    let cid = self.jj_repo.snapshot_working_copy_multi(
                        alloc::vec![(target_path.clone(), String::from(expr_src))],
                        None,
                        "resolve conflict with custom expression",
                        ts,
                    );
                    Ok(cid)
                } else {
                    self.jj_repo
                        .resolve_conflict_choose_side(&target_path, side_idx, ts)
                };

                match res {
                    Ok(cid) => {
                        let (mut resp, mutated) = self.apply_jj_working_copy_to_studio();
                        if let Some(obj) = resp.as_object_mut() {
                            obj.insert(
                                String::from("commit_id"),
                                serde_json::Value::String(String::from(cid.as_str())),
                            );
                            obj.insert(
                                String::from("resolved_file_path"),
                                serde_json::Value::String(target_path),
                            );
                        }
                        Some((resp, mutated))
                    }
                    Err(message) => Some((error_response_val(message), false)),
                }
            }
            "audition_merge_conflict"
            | "audition_merge_conflict_side"
            | "audition_conflict_side" => {
                const DEFAULT_CONFLICT_SIDE_INDEX: usize = 0;
                let side_idx = req
                    .side_index
                    .or(req.chosen_side_index)
                    .or_else(|| extract_ev_usize(ev, "side_index"))
                    .or_else(|| extract_ev_usize(ev, "chosen_side_index"))
                    .unwrap_or(DEFAULT_CONFLICT_SIDE_INDEX);
                let file_path = req
                    .file_path
                    .as_deref()
                    .or_else(|| {
                        ev.and_then(|e| ev_str(e, "file_path").or_else(|| ev_str(e, "conflict_id")))
                    })
                    .filter(|s| !s.trim().is_empty())
                    .map(String::from)
                    .or_else(|| {
                        self.jj_repo.working_copy_commit().and_then(|wc| {
                            wc.tree.files.iter().find_map(|(path, merge_val)| {
                                merge_val.is_conflicted().then(|| path.clone())
                            })
                        })
                    })
                    .unwrap_or_else(|| String::from("main.tona"));

                let Some(JjMerge::Conflicted { sides, .. }) =
                    self.jj_repo.get_file_merge(&file_path).cloned()
                else {
                    return Some((
                        error_response_val(format!("No active merge conflict on '{file_path}'")),
                        false,
                    ));
                };
                let Some(side_src) = sides.get(side_idx).cloned() else {
                    return Some((
                        error_response_val(format!("Conflict side index {side_idx} out of bounds")),
                        false,
                    ));
                };

                let mut cue_rt = tonalang::runtime::AudioRuntime::new(48_000.0);
                cue_rt
                    .sample_bank
                    .extend(self.sample_bank.iter().map(|(k, v)| (k.clone(), v.clone())));
                cue_rt.enable_spectrum = false;
                if let Some(mut graph) = tonalang::compile(&side_src).graph {
                    if graph.loop_length_beats < 16.0 {
                        graph.loop_length_beats = 16.0;
                    }
                    let first_inst = graph.nodes.keys().next().cloned();
                    let has_events = !graph.events.is_empty();
                    cue_rt.load_graph(graph, false);
                    cue_rt.ensure_events_cover_duration(16.0);
                    cue_rt.play();
                    if !has_events && let Some(inst_id) = first_inst {
                        cue_rt.inject_midi_event(
                            &inst_id,
                            audio_engine::MidiEvent::NoteOn {
                                channel: 0,
                                note: 48,
                                velocity: 0.9,
                            },
                        );
                    }
                }
                let (cue_l, cue_r) = cue_rt.process_block(2048);
                let sum_sq: f32 = cue_l.iter().zip(&cue_r).map(|(l, r)| l * l + r * r).sum();
                let denom = (cue_l.len().max(1) * 2) as f32;
                let cue_rms = (sum_sq / denom).sqrt();

                self.post_worklet_cmd(&WorkletAuditionConflictCmd {
                    msg_type: "audition_conflict_side",
                    file_path: &file_path,
                    side_index: side_idx,
                    source: &side_src,
                });

                let (mut resp, _) = self.build_document_updated_response(false);
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("cue_audition_rms"),
                        serde_json::Value::from(cue_rms),
                    );
                    obj.insert(
                        String::from("auditioned_file_path"),
                        serde_json::Value::String(file_path),
                    );
                    obj.insert(
                        String::from("auditioned_side_index"),
                        serde_json::Value::from(side_idx),
                    );
                }
                Some((resp, false))
            }
            "diff_jj_commits" | "jj_diff" | "compute_jj_diff" => {
                self.sync_working_copy_to_jj_repo("Sync working copy before diff");
                let raw_from = ev
                    .and_then(|e| {
                        ev_str(e, "from_rev")
                            .or_else(|| ev_str(e, "target_rev"))
                            .or_else(|| ev_str(e, "change_id"))
                            .or_else(|| ev_str(e, "commit_id"))
                            .or_else(|| ev_str(e, "bookmark_name"))
                    })
                    .or(req.target_rev.as_deref())
                    .or(req.change_id.as_deref())
                    .or(req.commit_id.as_deref())
                    .or(req.bookmark_name.as_deref())
                    .unwrap_or("@");
                let raw_to = ev.and_then(|e| ev_str(e, "to_rev")).unwrap_or("@");
                let resolved_from = self.resolve_target_rev_query(raw_from);
                let resolved_to = self.resolve_target_rev_query(raw_to);
                match self.jj_repo.diff_commits(&resolved_from, &resolved_to) {
                    Ok(unified_diff) => {
                        let changed_files = match (
                            self.jj_repo.resolve_revision(&resolved_from),
                            self.jj_repo.resolve_revision(&resolved_to),
                        ) {
                            (Ok(from_c), Ok(to_c)) => {
                                let from_map: BTreeMap<String, String> = from_c
                                    .tree
                                    .files
                                    .into_iter()
                                    .filter(|(k, _)| k != ".vibe_project_meta.json")
                                    .map(|(k, v)| (k, v.active_value().clone()))
                                    .collect();
                                let to_map: BTreeMap<String, String> = to_c
                                    .tree
                                    .files
                                    .into_iter()
                                    .filter(|(k, _)| k != ".vibe_project_meta.json")
                                    .map(|(k, v)| (k, v.active_value().clone()))
                                    .collect();
                                tonalang::lens::diff_workspace_files(&from_map, &to_map)
                            }
                            _ => Vec::new(),
                        };
                        Some((
                            crate::wasm_dtos::to_json_val(&JjDiffComputedDto {
                                status: "jj_diff_computed",
                                from_rev: resolved_from,
                                to_rev: resolved_to,
                                unified_diff,
                                changed_files,
                            }),
                            false,
                        ))
                    }
                    Err(message) => Some((error_response_val(message), false)),
                }
            }
            "get_musical_conflicts" | "get_jj_history" => {
                Some(self.build_document_updated_response(false))
            }
            _ => None,
        }
    }
}
