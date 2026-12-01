//! Embedded Pure-Rust Jujutsu (`jj`) Workspace Engine (`TonaJjRepo`), AST-Aware 3-Way `JjMerge<T>`
//! Conflict Resolution, Copy-on-Write Forking & `tona://` Deep Links (`Tracks AO.1, AO.2, AO.3`).

use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec,
    vec::Vec,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use super::{DeepLinkMode, TonaDeepLink};
use super::{TonaWorkspace, compute_sha256_bytes_hex};

mod merge_and_fork;

const INITIAL_JJ_CHANGE_ID: &str = "kpqxywonmtvr";
const MAX_JJ_OP_LOG_ENTRIES: usize = 32;
const INTERNAL_PROJECT_META_FILES: [&str; 3] = [
    ".tona_project_meta.json",
    ".vibe_project_meta.json",
    "project_meta.json",
];

#[inline]
#[must_use]
fn is_internal_project_meta_file(path: &str) -> bool {
    INTERNAL_PROJECT_META_FILES.contains(&path)
}

fn append_lcs_diff_lines(out: &mut String, old_lines: &[&str], new_lines: &[&str]) {
    let m = old_lines.len();
    let n = new_lines.len();
    let stride = n + 1;
    let mut dp = vec![0_usize; (m + 1) * stride];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * stride + j] = if old_lines[i] == new_lines[j] {
                1 + dp[(i + 1) * stride + (j + 1)]
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }
    let mut i = 0;
    let mut j = 0;
    while i < m || j < n {
        if i < m && j < n && old_lines[i] == new_lines[j] {
            out.push(' ');
            out.push_str(old_lines[i]);
            out.push('\n');
            i += 1;
            j += 1;
        } else if i < m && (j == n || dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)]) {
            out.push('-');
            out.push_str(old_lines[i]);
            out.push('\n');
            i += 1;
        } else {
            out.push('+');
            out.push_str(new_lines[j]);
            out.push('\n');
            j += 1;
        }
    }
}

const fn default_jj_rev() -> u64 {
    1
}

fn default_working_copy() -> TonaWorkspace {
    TonaWorkspace::new_starter("Working Copy", 120.0)
}

/// Trigger category for automatic `jj` working-copy snapshots (`M8.6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSnapshotTrigger {
    ExplicitSave,
    ArrangementStructureChange,
    BeforeAiAgentPatch,
    AfterAiAgentPatch,
    SessionFork,
}

impl AutoSnapshotTrigger {
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::ExplicitSave => "auto:save",
            Self::ArrangementStructureChange => "auto:arrangement",
            Self::BeforeAiAgentPatch => "auto:pre-agent",
            Self::AfterAiAgentPatch => "auto:post-agent",
            Self::SessionFork => "auto:fork",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct JjChangeId(pub String);

impl JjChangeId {
    #[must_use]
    pub fn from_seed(seed: u64) -> Self {
        if seed == 0 {
            return Self(String::from(INITIAL_JJ_CHANGE_ID));
        }
        Self::derive("root", u128::from(seed), "seed", seed)
    }

    /// Derives a collision-free `JjChangeId` from `(parent_id, timestamp_ns, content_hash, seq)` using SHA-256 (`M0.15`).
    #[must_use]
    pub fn derive(parent_id: &str, timestamp_ns: u128, content_hash: &str, seq: u64) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"tona_jj_change_id_v2:");
        hasher.update(parent_id.as_bytes());
        hasher.update(b":");
        hasher.update(timestamp_ns.to_le_bytes());
        hasher.update(b":");
        hasher.update(content_hash.as_bytes());
        hasher.update(b":");
        hasher.update(seq.to_le_bytes());
        let bytes = hasher.finalize();
        let mut out = String::with_capacity(16);
        for &b in &bytes[..8] {
            out.push((b'z' - ((b >> 4) & 0x0F)) as char);
            out.push((b'z' - (b & 0x0F)) as char);
        }
        Self(out)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for JjChangeId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct JjCommitId(pub String);

impl JjCommitId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for JjCommitId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::ops::Deref for JjCommitId {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for JjCommitId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JjMerge<T> {
    Resolved(T),
    Conflicted { base: Box<T>, sides: Vec<T> },
}

impl<T> JjMerge<T> {
    #[must_use]
    pub const fn is_resolved(&self) -> bool {
        matches!(self, Self::Resolved(_))
    }
    #[must_use]
    pub const fn is_conflicted(&self) -> bool {
        matches!(self, Self::Conflicted { .. })
    }
    #[must_use]
    pub fn active_value(&self) -> &T {
        match self {
            Self::Resolved(v) => v,
            Self::Conflicted { base, sides } => sides.first().unwrap_or(base),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjTreeEntry {
    pub files: BTreeMap<String, JjMerge<String>>,
    pub sample_cas_refs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkOriginMetadata {
    pub upstream_session_hash: String,
    pub upstream_change_id: JjChangeId,
    pub upstream_commit_id: JjCommitId,
    pub upstream_author: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjCommit {
    pub commit_id: JjCommitId,
    pub change_id: JjChangeId,
    pub parent_ids: Vec<JjCommitId>,
    pub author_peer_id: String,
    pub author_name: String,
    pub description: String,
    pub timestamp_ms: u64,
    pub tree: JjTreeEntry,
    pub fork_origin: Option<ForkOriginMetadata>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjOpLogEntry {
    pub op_id: usize,
    pub wc_commit_id: JjCommitId,
    pub wc_change_id: JjChangeId,
    pub bookmarks: BTreeMap<String, JjCommitId>,
    pub description: String,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemixProposal {
    pub proposal_id: String,
    pub source_change_id: JjChangeId,
    pub source_commit_id: JjCommitId,
    pub target_commit_id: JjCommitId,
    pub author_name: String,
    pub title: String,
    pub modified_files: Vec<String>,
}

#[cfg(feature = "server")]
#[derive(Debug, Clone)]
pub(crate) struct TonaJjRepoParts {
    pub(crate) commits: BTreeMap<JjCommitId, JjCommit>,
    pub(crate) wc_commit_id: JjCommitId,
    pub(crate) wc_change_id: JjChangeId,
    pub(crate) bookmarks: BTreeMap<String, JjCommitId>,
    pub(crate) op_log: Vec<JjOpLogEntry>,
    pub(crate) author_peer_id: String,
    pub(crate) author_name: String,
    pub(crate) fork_origin: Option<ForkOriginMetadata>,
    pub(crate) rev: u64,
    pub(crate) change_seq: u64,
    pub(crate) working_copy: TonaWorkspace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TonaJjRepo {
    pub commits: BTreeMap<JjCommitId, JjCommit>,
    pub wc_commit_id: JjCommitId,
    pub wc_change_id: JjChangeId,
    pub bookmarks: BTreeMap<String, JjCommitId>,
    pub op_log: Vec<JjOpLogEntry>,
    pub author_peer_id: String,
    pub author_name: String,
    pub fork_origin: Option<ForkOriginMetadata>,
    #[serde(default = "default_jj_rev")]
    pub rev: u64,
    change_seq: u64,
    #[serde(default = "default_working_copy")]
    pub working_copy: TonaWorkspace,
}

impl TonaJjRepo {
    #[must_use]
    pub fn new(
        author_peer_id: String,
        author_name: String,
        initial_files: BTreeMap<String, String>,
        sample_cas_refs: BTreeMap<String, String>,
        timestamp_ms: u64,
    ) -> Self {
        let files = initial_files
            .into_iter()
            .map(|(k, v)| (k, JjMerge::Resolved(v)))
            .collect();
        let tree = JjTreeEntry {
            files,
            sample_cas_refs,
        };
        let mut repo = Self {
            commits: BTreeMap::new(),
            wc_commit_id: JjCommitId(String::new()),
            wc_change_id: JjChangeId::from_seed(0),
            bookmarks: BTreeMap::new(),
            op_log: Vec::new(),
            author_peer_id,
            author_name,
            fork_origin: None,
            rev: 0,
            change_seq: 1,
            working_copy: TonaWorkspace::new_starter("Working Copy", 120.0),
        };
        let chg = JjChangeId::from_seed(0);
        let cid =
            repo.commit_and_record(chg, Vec::new(), tree, "Initial working copy", timestamp_ms);
        repo.bookmarks.insert(String::from("main"), cid);
        repo.op_log[0].bookmarks.clone_from(&repo.bookmarks);
        repo
    }

    /// Initializes a `TonaJjRepo` wrapping `workspace` (`M8.6`).
    #[must_use]
    pub fn init(workspace: &TonaWorkspace, author_name: &str, timestamp_ms: u64) -> Self {
        let mut files = BTreeMap::new();
        files.insert(String::from("main.tona"), workspace.master_source.clone());
        for (id, src) in &workspace.track_sources {
            files.insert(format!("tracks/{id}.tona"), src.clone());
        }
        for (id, src) in &workspace.scene_sources {
            files.insert(format!("scenes/{id}.tona"), src.clone());
        }
        let author_peer_id = format!("peer_{}", author_name.to_lowercase().replace(' ', "_"));
        let mut repo = Self::new(
            author_peer_id,
            String::from(author_name),
            files,
            BTreeMap::new(),
            timestamp_ms,
        );
        repo.working_copy = workspace.clone();
        repo
    }

    #[must_use]
    pub fn working_copy_commit(&self) -> Option<&JjCommit> {
        self.commits.get(&self.wc_commit_id)
    }

    #[must_use]
    pub fn get_file_merge(&self, file_path: &str) -> Option<&JjMerge<String>> {
        self.working_copy_commit()?.tree.files.get(file_path)
    }

    pub fn snapshot_working_copy(
        &mut self,
        file_path: &str,
        new_content: String,
        description: &str,
        timestamp_ms: u64,
    ) -> JjCommitId {
        self.snapshot_working_copy_multi(
            [(String::from(file_path), new_content)],
            None,
            description,
            timestamp_ms,
        )
    }

    pub fn snapshot_working_copy_multi<I>(
        &mut self,
        updated_files: I,
        updated_cas_refs: Option<BTreeMap<String, String>>,
        description: &str,
        timestamp_ms: u64,
    ) -> JjCommitId
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let updates: Vec<(String, String)> = updated_files.into_iter().collect();
        let is_pinned_snapshot = self
            .bookmarks
            .iter()
            .any(|(k, cid)| k != "main" && *cid == self.wc_commit_id);
        if !is_pinned_snapshot
            && let Some(wc) = self.working_copy_commit()
            && updated_cas_refs
                .as_ref()
                .is_none_or(|cas| *cas == wc.tree.sample_cas_refs)
            && updates.iter().all(|(p, src)| {
                wc.tree
                    .files
                    .get(p)
                    .is_some_and(|m| !m.is_conflicted() && m.active_value() == src)
            })
        {
            return self.wc_commit_id.clone();
        }
        let mut tree = self.wc_tree();
        for (file_path, new_content) in updates {
            tree.files.insert(file_path, JjMerge::Resolved(new_content));
        }
        if let Some(cas) = updated_cas_refs {
            tree.sample_cas_refs = cas;
        }
        let tree_hash = Self::compute_tree_hash(&tree);
        let (chg, parents) = if is_pinned_snapshot {
            let next_chg = JjChangeId::derive(
                self.wc_commit_id.as_str(),
                u128::from(timestamp_ms) * 1_000_000,
                &tree_hash,
                self.change_seq,
            );
            self.change_seq = self.change_seq.saturating_add(1);
            (next_chg, vec![self.wc_commit_id.clone()])
        } else {
            let existing_parents = self
                .working_copy_commit()
                .map_or_else(Vec::new, |c| c.parent_ids.clone());
            (self.wc_change_id.clone(), existing_parents)
        };
        self.commit_and_record_with_hash(chg, parents, tree, &tree_hash, description, timestamp_ms)
    }

    /// Synchronizes the entire multi-file working-copy `.vs` tree (`main.vs` + `tracks/*.vs` +
    /// `scenes/*.vs`) into `@`, removing any deleted track files while preserving internal
    /// `.vibe_project_meta.json` when omitted (`M41.10`).
    pub fn sync_working_copy_tree<I>(
        &mut self,
        full_workspace_files: I,
        updated_cas_refs: Option<BTreeMap<String, String>>,
        description: &str,
        timestamp_ms: u64,
    ) -> JjCommitId
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let prev_tree = self.wc_tree();
        let mut next_files: BTreeMap<String, JjMerge<String>> = full_workspace_files
            .into_iter()
            .map(|(path, content)| (path, JjMerge::Resolved(content)))
            .collect();
        for meta_key in INTERNAL_PROJECT_META_FILES {
            if !next_files.contains_key(meta_key)
                && let Some(meta_entry) = prev_tree.files.get(meta_key)
            {
                next_files.insert(String::from(meta_key), meta_entry.clone());
            }
        }
        let next_cas_refs = updated_cas_refs.unwrap_or_else(|| prev_tree.sample_cas_refs.clone());
        let is_pinned_snapshot = self
            .bookmarks
            .iter()
            .any(|(k, cid)| k != "main" && *cid == self.wc_commit_id);
        if !is_pinned_snapshot
            && let Some(wc) = self.working_copy_commit()
            && wc.tree.files == next_files
            && wc.tree.sample_cas_refs == next_cas_refs
        {
            return self.wc_commit_id.clone();
        }
        let tree = JjTreeEntry {
            files: next_files,
            sample_cas_refs: next_cas_refs,
        };
        let tree_hash = Self::compute_tree_hash(&tree);
        let (chg, parents) = if is_pinned_snapshot {
            let next_chg = JjChangeId::derive(
                self.wc_commit_id.as_str(),
                u128::from(timestamp_ms) * 1_000_000,
                &tree_hash,
                self.change_seq,
            );
            self.change_seq = self.change_seq.saturating_add(1);
            (next_chg, vec![self.wc_commit_id.clone()])
        } else {
            let existing_parents = self
                .working_copy_commit()
                .map_or_else(Vec::new, |c| c.parent_ids.clone());
            (self.wc_change_id.clone(), existing_parents)
        };
        self.commit_and_record_with_hash(chg, parents, tree, &tree_hash, description, timestamp_ms)
    }

    pub fn jj_new(&mut self, description: &str, timestamp_ms: u64) -> (JjChangeId, JjCommitId) {
        let parents = vec![self.wc_commit_id.clone()];
        let tree = self.wc_tree();
        let tree_hash = Self::compute_tree_hash(&tree);
        let chg = JjChangeId::derive(
            self.wc_commit_id.as_str(),
            u128::from(timestamp_ms) * 1_000_000,
            &tree_hash,
            self.change_seq,
        );
        self.change_seq = self.change_seq.saturating_add(1);
        let cid = self.commit_and_record(chg.clone(), parents, tree, description, timestamp_ms);
        (chg, cid)
    }

    /// Creates a named snapshot commit in the `jj` DAG and binds `bookmark_name` to it (`Track AT.1`, `M8.6`).
    pub fn create_named_snapshot(
        &mut self,
        bookmark_name: &str,
        description: &str,
        timestamp_ms: u64,
    ) -> (JjChangeId, JjCommitId) {
        let (chg, cid) = self.jj_new(description, timestamp_ms);
        self.bookmarks
            .insert(String::from(bookmark_name), cid.clone());
        if let Some(last_op) = self.op_log.last_mut() {
            last_op.bookmarks.clone_from(&self.bookmarks);
        }
        (chg, cid)
    }

    /// Creates a named snapshot bound to bookmark `label` (`M8.6`).
    pub fn create_snapshot(&mut self, label: &str, timestamp_ms: u64) -> (JjChangeId, JjCommitId) {
        self.create_named_snapshot(label, label, timestamp_ms)
    }

    /// Alias for [`Self::create_named_snapshot`] (`M8.6`).
    pub fn snapshot_with_bookmark(
        &mut self,
        bookmark_name: &str,
        description: &str,
        timestamp_ms: u64,
    ) -> (JjChangeId, JjCommitId) {
        self.create_named_snapshot(bookmark_name, description, timestamp_ms)
    }

    /// Records an automatic snapshot on explicit save, arrangement structural change, before/after AI agent patch, or session fork (`M8.6`).
    pub fn auto_snapshot(
        &mut self,
        trigger: AutoSnapshotTrigger,
        detail: &str,
        timestamp_ms: u64,
    ) -> (JjChangeId, JjCommitId) {
        let desc = format!("{}: {detail}", trigger.prefix());
        let (chg, cid) = self.jj_new(&desc, timestamp_ms);
        let bk = format!("{}_{}", trigger.prefix().replace(':', "_"), self.rev);
        self.bookmarks.insert(bk, cid.clone());
        if let Some(last_op) = self.op_log.last_mut() {
            last_op.bookmarks.clone_from(&self.bookmarks);
        }
        (chg, cid)
    }

    /// Resolves a bookmark name, `JjCommitId`, `JjChangeId`, or description to a [`JjCommit`] (`M8.6`).
    ///
    /// # Errors
    ///
    /// Returns an error string if `target_rev` does not match any bookmark, change ID, or commit ID.
    pub fn resolve_revision(&self, target_rev: &str) -> Result<JjCommit, String> {
        let trimmed = target_rev.trim();
        let resolved_commit = if let Some(cid) = self.bookmarks.get(trimmed) {
            self.commits.get(cid).cloned()
        } else if let Some(commit) = self.commits.get(&JjCommitId(String::from(trimmed))) {
            Some(commit.clone())
        } else {
            self.commits
                .values()
                .filter(|c| {
                    c.change_id.0 == trimmed
                        || c.commit_id.0.starts_with(trimmed)
                        || c.description == trimmed
                })
                .max_by_key(|c| (c.timestamp_ms, c.commit_id.0.clone()))
                .cloned()
        };
        resolved_commit.ok_or_else(|| {
            format!("Revision '{trimmed}' not found in jj bookmarks, change IDs, or commits")
        })
    }

    /// Checks out a historical revision by bookmark name, `JjChangeId`, or `JjCommitId` prefix (`Track AT.1` / `Track AT.3`).
    ///
    /// # Errors
    ///
    /// Returns an error string if `target_rev` does not match any bookmark, change ID, or commit ID.
    pub fn checkout_revision(
        &mut self,
        target_rev: &str,
        timestamp_ms: u64,
    ) -> Result<(JjChangeId, JjCommitId), String> {
        let commit = self.resolve_revision(target_rev)?;
        self.wc_commit_id = commit.commit_id;
        self.wc_change_id = commit.change_id;
        self.rev = self.rev.saturating_add(1);
        self.record_op(
            &format!("checkout revision {}", target_rev.trim()),
            timestamp_ms,
        );
        self.sync_working_copy_struct_from_wc_commit();
        Ok((self.wc_change_id.clone(), self.wc_commit_id.clone()))
    }

    /// Restores the file tree of `target_rev` into `@` as a new working-copy commit and increments `rev` cleanly (`M8.6`).
    ///
    /// # Errors
    ///
    /// Restores the file tree of `target_rev` into `@` as a new working-copy commit and increments `rev` cleanly (`M8.6`).
    ///
    /// # Errors
    ///
    /// Returns an error string if `target_rev` is not found.
    pub fn restore_snapshot(
        &mut self,
        target_rev: &str,
        timestamp_ms: u64,
    ) -> Result<(JjChangeId, JjCommitId), String> {
        let target_commit = self.resolve_revision(target_rev)?;
        let tree = target_commit.tree;
        let tree_hash = Self::compute_tree_hash(&tree);
        let chg = JjChangeId::derive(
            self.wc_commit_id.as_str(),
            u128::from(timestamp_ms) * 1_000_000,
            &tree_hash,
            self.change_seq,
        );
        self.change_seq = self.change_seq.saturating_add(1);
        let parents = vec![self.wc_commit_id.clone()];
        let desc = format!("restore snapshot {}", target_rev.trim());
        let cid = self.commit_and_record(chg.clone(), parents, tree, &desc, timestamp_ms);
        self.bookmarks.insert(String::from("main"), cid.clone());
        if let Some(last_op) = self.op_log.last_mut() {
            last_op.bookmarks.clone_from(&self.bookmarks);
        }
        Ok((chg, cid))
    }

    /// Creates a new branch/fork commit and bookmark `branch_name` rooted at `target_rev` (`M8.6`).
    ///
    /// # Errors
    ///
    /// Returns an error string if `target_rev` is not found or `branch_name` is empty.
    pub fn create_branch_or_fork(
        &mut self,
        target_rev: &str,
        branch_name: &str,
        timestamp_ms: u64,
    ) -> Result<(JjChangeId, JjCommitId), String> {
        let clean_branch = branch_name.trim();
        if clean_branch.is_empty() {
            return Err(String::from("Branch name must not be empty"));
        }
        let base_commit = self.resolve_revision(target_rev)?;
        let tree = base_commit.tree;
        let tree_hash = Self::compute_tree_hash(&tree);
        let chg = JjChangeId::derive(
            base_commit.commit_id.as_str(),
            u128::from(timestamp_ms) * 1_000_000,
            &tree_hash,
            self.change_seq,
        );
        self.change_seq = self.change_seq.saturating_add(1);
        let parents = vec![base_commit.commit_id];
        let desc = format!("branch/fork '{clean_branch}' from {}", target_rev.trim());
        let cid = self.commit_and_record(chg.clone(), parents, tree, &desc, timestamp_ms);
        self.bookmarks
            .insert(String::from(clean_branch), cid.clone());
        if let Some(last_op) = self.op_log.last_mut() {
            last_op.bookmarks.clone_from(&self.bookmarks);
        }
        Ok((chg, cid))
    }

    /// Computes a unified diff preview between `from_rev` and `to_rev` across all workspace files (`M8.6`, `M41.10`).
    ///
    /// # Errors
    ///
    /// Returns an error string if either revision cannot be resolved.
    pub fn diff_commits(
        &self,
        from_rev: impl AsRef<str>,
        to_rev: impl AsRef<str>,
    ) -> Result<String, String> {
        let from_commit = self.resolve_revision(from_rev.as_ref())?;
        let to_commit = self.resolve_revision(to_rev.as_ref())?;
        let raw_paths: BTreeSet<&String> = from_commit
            .tree
            .files
            .keys()
            .chain(to_commit.tree.files.keys())
            .filter(|p| !is_internal_project_meta_file(p.as_str()))
            .collect();
        let mut ordered_paths: Vec<&String> = Vec::with_capacity(raw_paths.len());
        for path in &raw_paths {
            if matches!(path.as_str(), "main.tona" | "main.vs") {
                ordered_paths.push(path);
            }
        }
        for path in &raw_paths {
            if !matches!(path.as_str(), "main.tona" | "main.vs") {
                ordered_paths.push(path);
            }
        }
        let mut out = String::new();
        for path in ordered_paths {
            let old_text = from_commit.tree.files.get(path).map(JjMerge::active_value);
            let new_text = to_commit.tree.files.get(path).map(JjMerge::active_value);
            if old_text == new_text {
                continue;
            }
            let old_lines: Vec<&str> = old_text.map_or_else(Vec::new, |s| s.lines().collect());
            let new_lines: Vec<&str> = new_text.map_or_else(Vec::new, |s| s.lines().collect());
            if old_text.is_some() && new_text.is_none() {
                out.push_str("--- a/");
                out.push_str(path);
                out.push_str("\n+++ /dev/null\n");
            } else if old_text.is_none() && new_text.is_some() {
                out.push_str("--- /dev/null\n+++ b/");
                out.push_str(path);
                out.push('\n');
            } else {
                out.push_str("--- a/");
                out.push_str(path);
                out.push_str("\n+++ b/");
                out.push_str(path);
                out.push('\n');
            }
            out.push_str("@@ -1,");
            out.push_str(&old_lines.len().to_string());
            out.push_str(" +1,");
            out.push_str(&new_lines.len().to_string());
            out.push_str(" @@\n");
            append_lcs_diff_lines(&mut out, &old_lines, &new_lines);
        }
        Ok(out)
    }

    /// Deletes a track (`tracks/*<track_id>.tona` and any `main.tona` references to `track_id`) and records a commit (`M8.6`).
    pub fn delete_track(&mut self, track_id: &str, timestamp_ms: u64) -> JjCommitId {
        let clean = track_id.trim();
        self.working_copy.track_sources.remove(clean);
        let mut tree = self.wc_tree();
        let keys_to_remove: Vec<String> = tree
            .files
            .keys()
            .filter(|k| {
                *k == clean
                    || *k == &format!("tracks/{clean}.tona")
                    || k.ends_with(&format!("_{clean}.tona"))
                    || k.ends_with(&format!("/{clean}.tona"))
            })
            .cloned()
            .collect();
        for k in keys_to_remove {
            tree.files.remove(&k);
        }
        if let Some(main_merge) = tree.files.get("main.tona") {
            let filtered: Vec<&str> = main_merge
                .active_value()
                .lines()
                .filter(|line| !line.contains(clean))
                .collect();
            let mut next_main = filtered.join("\n");
            if !next_main.is_empty() {
                next_main.push('\n');
            }
            tree.files
                .insert(String::from("main.tona"), JjMerge::Resolved(next_main));
        }
        let parents = vec![self.wc_commit_id.clone()];
        let cid = self.commit_and_record(
            self.wc_change_id.clone(),
            parents,
            tree,
            &format!("delete track {clean}"),
            timestamp_ms,
        );
        self.bookmarks.insert(String::from("main"), cid.clone());
        cid
    }

    /// Returns true if `track_id` exists in the working copy's track files or `main.tona` (`M8.6`).
    #[must_use]
    pub fn has_track(&self, track_id: &str) -> bool {
        let clean = track_id.trim();
        if self.working_copy.track_sources.contains_key(clean) {
            return true;
        }
        let Some(wc) = self.working_copy_commit() else {
            return false;
        };
        wc.tree.files.iter().any(|(k, mv)| {
            k == clean
                || k == &format!("tracks/{clean}.tona")
                || k.ends_with(&format!("_{clean}.tona"))
                || k.ends_with(&format!("/{clean}.tona"))
                || (k == "main.tona" && mv.active_value().contains(clean))
        })
    }

    /// Persists the content-addressed `jj` commit graph and bookmarks to `<project_root>/.tona/` (`M8.6`).
    ///
    /// # Errors
    ///
    /// Returns an error string if serialization or durable file write fails.
    #[cfg(feature = "server")]
    pub fn save_to_tona_dir(
        &self,
        project_root: &std::path::Path,
    ) -> Result<std::path::PathBuf, String> {
        let tona_dir = project_root.join(".tona");
        let commits_dir = tona_dir.join("commits");
        std::fs::create_dir_all(&commits_dir)
            .map_err(|e| format!("Failed to create {}: {e}", commits_dir.display()))?;
        for (cid, commit) in &self.commits {
            let commit_path = commits_dir.join(format!("{}.json", cid.as_str()));
            let commit_json = serde_json::to_vec_pretty(commit)
                .map_err(|e| format!("Failed to serialize commit {cid}: {e}"))?;
            crate::collab::storage::atomic_write_durable(&commit_path, &commit_json)
                .map_err(|e| format!("Failed to write {}: {e}", commit_path.display()))?;
        }
        let bookmarks_path = tona_dir.join("bookmarks.json");
        let bookmarks_json = serde_json::to_vec_pretty(&self.bookmarks)
            .map_err(|e| format!("Failed to serialize bookmarks: {e}"))?;
        crate::collab::storage::atomic_write_durable(&bookmarks_path, &bookmarks_json)
            .map_err(|e| format!("Failed to write {}: {e}", bookmarks_path.display()))?;
        let repo_path = tona_dir.join("jj_repo.json");
        let repo_json = serde_json::to_vec_pretty(self)
            .map_err(|e| format!("Failed to serialize jj_repo.json: {e}"))?;
        crate::collab::storage::atomic_write_durable(&repo_path, &repo_json)
            .map_err(|e| format!("Failed to write {}: {e}", repo_path.display()))?;
        Ok(repo_path)
    }

    /// Loads a persisted [`TonaJjRepo`] from `<project_root>/.tona/jj_repo.json` (`M8.6`).
    ///
    /// # Errors
    ///
    /// Returns an error string if reading or parsing fails.
    #[cfg(feature = "server")]
    pub fn load_from_tona_dir(project_root: &std::path::Path) -> Result<Self, String> {
        let tona_path = project_root.join(".tona").join("jj_repo.json");
        let repo_path = if tona_path.is_file() {
            tona_path
        } else {
            let legacy_path = project_root.join(".vibe").join("jj_repo.json");
            if legacy_path.is_file() {
                legacy_path
            } else {
                tona_path
            }
        };
        let raw = std::fs::read_to_string(&repo_path)
            .map_err(|e| format!("Failed to read {}: {e}", repo_path.display()))?;
        let mut repo: Self = serde_json::from_str(&raw)
            .map_err(|e| format!("Failed to parse {}: {e}", repo_path.display()))?;
        if let Some(wc) = repo.commits.get(&repo.wc_commit_id) {
            repo.working_copy.track_sources.clear();
            for (path, mv) in &wc.tree.files {
                let val = mv.active_value().clone();
                if path == "main.tona" || path == "main.vs" {
                    repo.working_copy.master_source = val;
                } else if let Some(track_id) = path
                    .strip_prefix("tracks/")
                    .and_then(|p| p.strip_suffix(".tona").or_else(|| p.strip_suffix(".vs")))
                {
                    repo.working_copy
                        .track_sources
                        .insert(String::from(track_id), val);
                }
            }
        }
        Ok(repo)
    }

    pub fn set_bookmark(&mut self, bookmark_name: &str, commit_id: JjCommitId) {
        self.bookmarks
            .insert(String::from(bookmark_name), commit_id);
        let ts = self.op_log.last().map_or(0, |op| op.timestamp_ms);
        self.record_op(&format!("set bookmark {bookmark_name}"), ts);
    }

    pub fn undo_operation(&mut self) -> bool {
        if self.op_log.len() < 2 {
            return false;
        }
        let target_op_id = self.op_log[self.op_log.len() - 2].op_id;
        self.restore_operation(target_op_id)
    }

    pub fn restore_operation(&mut self, op_id: usize) -> bool {
        let Some(target) = self
            .op_log
            .iter()
            .find(|e| e.op_id == op_id)
            .or_else(|| self.op_log.get(op_id))
            .cloned()
        else {
            return false;
        };
        let resolved_id = target.op_id;
        self.wc_commit_id = target.wc_commit_id;
        self.wc_change_id = target.wc_change_id;
        self.bookmarks = target.bookmarks;
        self.record_op(
            &format!("restore operation {resolved_id}"),
            target.timestamp_ms,
        );
        self.sync_working_copy_struct_from_wc_commit();
        true
    }

    #[cfg(feature = "server")]
    #[must_use]
    pub(crate) const fn change_seq(&self) -> u64 {
        self.change_seq
    }

    #[cfg(feature = "server")]
    #[must_use]
    pub(crate) fn from_persisted_parts(parts: TonaJjRepoParts) -> Self {
        Self {
            commits: parts.commits,
            wc_commit_id: parts.wc_commit_id,
            wc_change_id: parts.wc_change_id,
            bookmarks: parts.bookmarks,
            op_log: parts.op_log,
            author_peer_id: parts.author_peer_id,
            author_name: parts.author_name,
            fork_origin: parts.fork_origin,
            rev: parts.rev,
            change_seq: parts.change_seq,
            working_copy: parts.working_copy,
        }
    }

    pub fn import_commits_from(&mut self, other: &Self) {
        for (cid, commit) in &other.commits {
            self.commits
                .entry(cid.clone())
                .or_insert_with(|| commit.clone());
        }
    }

    pub(super) fn wc_tree(&self) -> JjTreeEntry {
        self.working_copy_commit().map_or_else(
            || JjTreeEntry {
                files: BTreeMap::new(),
                sample_cas_refs: BTreeMap::new(),
            },
            |c| c.tree.clone(),
        )
    }

    pub(super) fn get_commit(&self, id: &JjCommitId) -> Result<JjCommit, String> {
        self.commits
            .get(id)
            .cloned()
            .ok_or_else(|| format!("Commit '{id}' not found"))
    }

    pub(super) fn compute_tree_hash(tree: &JjTreeEntry) -> String {
        let mut hasher = Sha256::new();
        for (path, mv) in &tree.files {
            hasher.update(path.as_bytes());
            hasher.update(b"\0");
            hasher.update(mv.active_value().as_bytes());
            hasher.update(b"\0");
        }
        for (k, v) in &tree.sample_cas_refs {
            hasher.update(k.as_bytes());
            hasher.update(b"=");
            hasher.update(v.as_bytes());
            hasher.update(b"\0");
        }
        compute_sha256_bytes_hex(&hasher.finalize())
    }

    pub(super) fn commit_and_record(
        &mut self,
        change_id: JjChangeId,
        parent_ids: Vec<JjCommitId>,
        tree: JjTreeEntry,
        description: &str,
        timestamp_ms: u64,
    ) -> JjCommitId {
        let tree_hash = Self::compute_tree_hash(&tree);
        self.commit_and_record_with_hash(
            change_id,
            parent_ids,
            tree,
            &tree_hash,
            description,
            timestamp_ms,
        )
    }

    fn commit_and_record_with_hash(
        &mut self,
        change_id: JjChangeId,
        parent_ids: Vec<JjCommitId>,
        tree: JjTreeEntry,
        tree_hash: &str,
        description: &str,
        timestamp_ms: u64,
    ) -> JjCommitId {
        let mut hasher = Sha256::new();
        hasher.update(change_id.0.as_bytes());
        for p in &parent_ids {
            hasher.update(p.0.as_bytes());
        }
        hasher.update(description.as_bytes());
        hasher.update(timestamp_ms.to_le_bytes());
        hasher.update(tree_hash.as_bytes());
        hasher.update(self.change_seq.to_le_bytes());
        self.change_seq = self.change_seq.saturating_add(1);
        let cid = JjCommitId(compute_sha256_bytes_hex(&hasher.finalize()));
        let commit = JjCommit {
            commit_id: cid.clone(),
            change_id: change_id.clone(),
            parent_ids,
            author_peer_id: self.author_peer_id.clone(),
            author_name: self.author_name.clone(),
            description: String::from(description),
            timestamp_ms,
            tree,
            fork_origin: self.fork_origin.clone(),
        };
        self.commits.insert(cid.clone(), commit);
        self.wc_change_id = change_id;
        self.wc_commit_id = cid.clone();
        self.rev = self.rev.saturating_add(1);
        self.record_op(description, timestamp_ms);
        self.sync_working_copy_struct_from_wc_commit();
        self.prune_unreferenced_commits();
        cid
    }

    fn sync_working_copy_struct_from_wc_commit(&mut self) {
        let Some(wc) = self.commits.get(&self.wc_commit_id) else {
            return;
        };
        let mut next_tracks = BTreeMap::new();
        let mut next_scenes = BTreeMap::new();
        for (path, mv) in &wc.tree.files {
            if is_internal_project_meta_file(path) {
                continue;
            }
            let val = mv.active_value().clone();
            if path == "main.tona" || path == "main.vs" {
                self.working_copy.master_source = val;
            } else if let Some(track_id) = path
                .strip_prefix("tracks/")
                .and_then(|p| p.strip_suffix(".tona").or_else(|| p.strip_suffix(".vs")))
            {
                next_tracks.insert(String::from(track_id), val);
            } else if let Some(scene_id) = path
                .strip_prefix("scenes/")
                .and_then(|p| p.strip_suffix(".tona").or_else(|| p.strip_suffix(".vs")))
            {
                next_scenes.insert(String::from(scene_id), val);
            }
        }
        self.working_copy.track_sources = next_tracks;
        self.working_copy.scene_sources = next_scenes;
    }

    fn record_op(&mut self, description: &str, timestamp_ms: u64) {
        let op_id = self.op_log.last().map_or(0, |last| last.op_id + 1);
        self.op_log.push(JjOpLogEntry {
            op_id,
            wc_commit_id: self.wc_commit_id.clone(),
            wc_change_id: self.wc_change_id.clone(),
            bookmarks: self.bookmarks.clone(),
            description: String::from(description),
            timestamp_ms,
        });
        if self.op_log.len() > MAX_JJ_OP_LOG_ENTRIES {
            let excess = self.op_log.len() - MAX_JJ_OP_LOG_ENTRIES;
            self.op_log.drain(1..=excess);
        }
    }

    fn prune_unreferenced_commits(&mut self) {
        if self.commits.len() <= MAX_JJ_OP_LOG_ENTRIES {
            return;
        }
        let mut keep = BTreeSet::new();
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
        let direct_roots: Vec<JjCommitId> = keep.iter().cloned().collect();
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

#[cfg(test)]
mod tests;
