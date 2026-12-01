//! Content-addressed deduplicated disk codec for `studio_state.json`.
//!
//! Stores each distinct file blob (`main.tona`, `tracks/*.tona`, conflict sides), arrangement clip,
//! and track mix state table once per `studio_state.json` snapshot while reconstructing the exact
//! in-memory [`PersistedStudioState`] and [`TonaJjRepo`] on load (including backwards-compatible
//! loading of legacy inline `studio_state.json` snapshots).

use alloc::{boxed::Box, collections::BTreeMap, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    JJ_PROJECT_META_TREE_PATH, PersistedStudioState, StudioArrangementClipState,
    StudioCommentPinState, StudioEventLogEntry, StudioProjectMetadata, StudioTempoNodeState,
    StudioTrackMixState,
};
use crate::workspace::{
    ForkOriginMetadata, JjChangeId, JjCommit, JjCommitId, JjMerge, JjOpLogEntry, JjTreeEntry,
    TonaJjRepo, TonaWorkspace, jj_vcs::TonaJjRepoParts,
};

const COMPACT_PERSISTENCE_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CompactProjectMeta {
    track_mix_states_ref: usize,
    arrangement_clips: BTreeMap<String, Vec<usize>>,
    master_tempo_map: Vec<StudioTempoNodeState>,
    comment_pins: Vec<StudioCommentPinState>,
    workspace_track_files: Vec<String>,
    preferences_json: String,
    sample_cas_refs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum CompactJjMerge {
    Resolved(usize),
    ResolvedProjectMeta(Box<CompactProjectMeta>),
    Conflicted { base: usize, sides: Vec<usize> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CompactJjTreeEntry {
    files: BTreeMap<String, CompactJjMerge>,
    sample_cas_refs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CompactJjCommit {
    commit_id: JjCommitId,
    change_id: JjChangeId,
    parent_ids: Vec<JjCommitId>,
    author_peer_id: String,
    author_name: String,
    description: String,
    timestamp_ms: u64,
    tree: CompactJjTreeEntry,
    fork_origin: Option<ForkOriginMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CompactJjRepo {
    commits: BTreeMap<JjCommitId, CompactJjCommit>,
    wc_commit_id: JjCommitId,
    wc_change_id: JjChangeId,
    bookmarks: BTreeMap<String, JjCommitId>,
    op_log: Vec<JjOpLogEntry>,
    author_peer_id: String,
    author_name: String,
    fork_origin: Option<ForkOriginMetadata>,
    rev: u64,
    change_seq: u64,
    working_copy: TonaWorkspace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CompactStudioStateEnvelope {
    schema_version: u32,
    source: String,
    revision: u64,
    sha256_hex: String,
    workspace: TonaWorkspace,
    jj_repo: CompactJjRepo,
    metadata: CompactProjectMeta,
    event_log: Vec<StudioEventLogEntry>,
    last_keyframe_revision: u64,
    blob_pool: Vec<String>,
    clip_pool: Vec<StudioArrangementClipState>,
    mix_states_pool: Vec<Vec<StudioTrackMixState>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum PersistedStudioStateOnDisk {
    Compact(Box<CompactStudioStateEnvelope>),
    Legacy(Box<PersistedStudioState>),
}

#[derive(Default)]
struct CompactPools {
    blobs: Vec<String>,
    blob_index: BTreeMap<String, usize>,
    clips: Vec<StudioArrangementClipState>,
    clip_index: BTreeMap<Vec<u8>, usize>,
    mix_states: Vec<Vec<StudioTrackMixState>>,
    mix_states_index: BTreeMap<Vec<u8>, usize>,
}

impl CompactPools {
    fn intern_blob(&mut self, value: &str) -> usize {
        if let Some(&idx) = self.blob_index.get(value) {
            return idx;
        }
        let idx = self.blobs.len();
        let owned = String::from(value);
        self.blobs.push(owned.clone());
        self.blob_index.insert(owned, idx);
        idx
    }

    fn intern_clip(&mut self, clip: &StudioArrangementClipState) -> Result<usize, String> {
        let key = serde_json::to_vec(clip)
            .map_err(|err| format!("Failed serializing clip for deduplication: {err}"))?;
        if let Some(&idx) = self.clip_index.get(&key) {
            return Ok(idx);
        }
        let idx = self.clips.len();
        self.clips.push(clip.clone());
        self.clip_index.insert(key, idx);
        Ok(idx)
    }

    fn intern_mix_states(&mut self, states: &[StudioTrackMixState]) -> Result<usize, String> {
        let key = serde_json::to_vec(states)
            .map_err(|err| format!("Failed serializing mix states for deduplication: {err}"))?;
        if let Some(&idx) = self.mix_states_index.get(&key) {
            return Ok(idx);
        }
        let idx = self.mix_states.len();
        self.mix_states.push(states.to_vec());
        self.mix_states_index.insert(key, idx);
        Ok(idx)
    }

    fn compact_meta(&mut self, meta: &StudioProjectMetadata) -> Result<CompactProjectMeta, String> {
        let track_mix_states_ref = self.intern_mix_states(&meta.track_mix_states)?;
        let mut arrangement_clips = BTreeMap::new();
        for (track_id, clips) in &meta.arrangement_clips {
            let mut refs = Vec::with_capacity(clips.len());
            for clip in clips {
                refs.push(self.intern_clip(clip)?);
            }
            arrangement_clips.insert(track_id.clone(), refs);
        }
        Ok(CompactProjectMeta {
            track_mix_states_ref,
            arrangement_clips,
            master_tempo_map: meta.master_tempo_map.clone(),
            comment_pins: meta.comment_pins.clone(),
            workspace_track_files: meta.workspace_track_files.clone(),
            preferences_json: meta.preferences_json.clone(),
            sample_cas_refs: meta.sample_cas_refs.clone(),
        })
    }

    fn compact_merge(
        &mut self,
        file_path: &str,
        merge: &JjMerge<String>,
    ) -> Result<CompactJjMerge, String> {
        match merge {
            JjMerge::Resolved(content) => {
                if file_path == JJ_PROJECT_META_TREE_PATH {
                    match serde_json::from_str::<StudioProjectMetadata>(content) {
                        Ok(meta) => {
                            let compact = self.compact_meta(&meta)?;
                            return Ok(CompactJjMerge::ResolvedProjectMeta(Box::new(compact)));
                        }
                        Err(err) => {
                            tracing::debug!(
                                error = %err,
                                "Storing non-standard project_meta.json verbatim in blob pool"
                            );
                        }
                    }
                }
                Ok(CompactJjMerge::Resolved(self.intern_blob(content)))
            }
            JjMerge::Conflicted { base, sides } => {
                let base_ref = self.intern_blob(base);
                let side_refs = sides.iter().map(|s| self.intern_blob(s)).collect();
                Ok(CompactJjMerge::Conflicted {
                    base: base_ref,
                    sides: side_refs,
                })
            }
        }
    }
}

fn expand_meta(
    compact: CompactProjectMeta,
    clip_pool: &[StudioArrangementClipState],
    mix_states_pool: &[Vec<StudioTrackMixState>],
) -> Result<StudioProjectMetadata, String> {
    let track_mix_states = mix_states_pool
        .get(compact.track_mix_states_ref)
        .cloned()
        .ok_or_else(|| {
            format!(
                "Out-of-bounds track_mix_states_ref {} (pool len {})",
                compact.track_mix_states_ref,
                mix_states_pool.len()
            )
        })?;
    let mut arrangement_clips = BTreeMap::new();
    for (track_id, refs) in compact.arrangement_clips {
        let mut clips = Vec::with_capacity(refs.len());
        for clip_ref in refs {
            let clip = clip_pool.get(clip_ref).cloned().ok_or_else(|| {
                format!(
                    "Out-of-bounds clip_ref {clip_ref} for track '{track_id}' (pool len {})",
                    clip_pool.len()
                )
            })?;
            clips.push(clip);
        }
        arrangement_clips.insert(track_id, clips);
    }
    Ok(StudioProjectMetadata {
        track_mix_states,
        arrangement_clips,
        master_tempo_map: compact.master_tempo_map,
        comment_pins: compact.comment_pins,
        workspace_track_files: compact.workspace_track_files,
        preferences_json: compact.preferences_json,
        sample_cas_refs: compact.sample_cas_refs,
    })
}

fn resolve_blob(blob_pool: &[String], idx: usize) -> Result<String, String> {
    blob_pool.get(idx).cloned().ok_or_else(|| {
        format!(
            "Out-of-bounds blob_ref {idx} (pool len {})",
            blob_pool.len()
        )
    })
}

fn expand_merge(
    compact: CompactJjMerge,
    blob_pool: &[String],
    clip_pool: &[StudioArrangementClipState],
    mix_states_pool: &[Vec<StudioTrackMixState>],
) -> Result<JjMerge<String>, String> {
    match compact {
        CompactJjMerge::Resolved(idx) => Ok(JjMerge::Resolved(resolve_blob(blob_pool, idx)?)),
        CompactJjMerge::ResolvedProjectMeta(meta) => {
            let expanded = expand_meta(*meta, clip_pool, mix_states_pool)?;
            let serialized = serde_json::to_string(&expanded).map_err(|err| {
                format!("Failed re-serializing expanded project_meta.json: {err}")
            })?;
            Ok(JjMerge::Resolved(serialized))
        }
        CompactJjMerge::Conflicted { base, sides } => {
            let base_text = resolve_blob(blob_pool, base)?;
            let mut side_texts = Vec::with_capacity(sides.len());
            for side_idx in sides {
                side_texts.push(resolve_blob(blob_pool, side_idx)?);
            }
            Ok(JjMerge::Conflicted {
                base: Box::new(base_text),
                sides: side_texts,
            })
        }
    }
}

/// Serializes `persisted` into the deduplicated compact on-disk JSON envelope.
///
/// # Errors
/// Returns an error string if deduplication or JSON serialization fails.
pub fn serialize_persisted_state_compact(
    persisted: &PersistedStudioState,
) -> Result<Vec<u8>, String> {
    let mut pools = CompactPools::default();
    let metadata = pools.compact_meta(&persisted.metadata)?;
    let mut compact_commits = BTreeMap::new();
    for (cid, commit) in &persisted.jj_repo.commits {
        let mut compact_files = BTreeMap::new();
        for (path, merge) in &commit.tree.files {
            compact_files.insert(path.clone(), pools.compact_merge(path, merge)?);
        }
        compact_commits.insert(
            cid.clone(),
            CompactJjCommit {
                commit_id: commit.commit_id.clone(),
                change_id: commit.change_id.clone(),
                parent_ids: commit.parent_ids.clone(),
                author_peer_id: commit.author_peer_id.clone(),
                author_name: commit.author_name.clone(),
                description: commit.description.clone(),
                timestamp_ms: commit.timestamp_ms,
                tree: CompactJjTreeEntry {
                    files: compact_files,
                    sample_cas_refs: commit.tree.sample_cas_refs.clone(),
                },
                fork_origin: commit.fork_origin.clone(),
            },
        );
    }
    let envelope = CompactStudioStateEnvelope {
        schema_version: COMPACT_PERSISTENCE_SCHEMA_VERSION,
        source: persisted.source.clone(),
        revision: persisted.revision,
        sha256_hex: persisted.sha256_hex.clone(),
        workspace: persisted.workspace.clone(),
        jj_repo: CompactJjRepo {
            commits: compact_commits,
            wc_commit_id: persisted.jj_repo.wc_commit_id.clone(),
            wc_change_id: persisted.jj_repo.wc_change_id.clone(),
            bookmarks: persisted.jj_repo.bookmarks.clone(),
            op_log: persisted.jj_repo.op_log.clone(),
            author_peer_id: persisted.jj_repo.author_peer_id.clone(),
            author_name: persisted.jj_repo.author_name.clone(),
            fork_origin: persisted.jj_repo.fork_origin.clone(),
            rev: persisted.jj_repo.rev,
            change_seq: persisted.jj_repo.change_seq(),
            working_copy: persisted.jj_repo.working_copy.clone(),
        },
        metadata,
        event_log: persisted.event_log.clone(),
        last_keyframe_revision: persisted.last_keyframe_revision,
        blob_pool: pools.blobs,
        clip_pool: pools.clips,
        mix_states_pool: pools.mix_states,
    };
    serde_json::to_vec(&envelope)
        .map_err(|err| format!("Failed serializing compact studio_state.json: {err}"))
}

/// Deserializes `bytes` from either the deduplicated v2 compact envelope or the legacy inline
/// [`PersistedStudioState`] JSON format.
///
/// # Errors
/// Returns an error string if the JSON is malformed or contains invalid pool indices.
pub fn deserialize_persisted_state_disk(bytes: &[u8]) -> Result<PersistedStudioState, String> {
    let parsed = serde_json::from_slice::<PersistedStudioStateOnDisk>(bytes)
        .map_err(|err| format!("Failed parsing studio_state.json: {err}"))?;
    match parsed {
        PersistedStudioStateOnDisk::Legacy(legacy) => Ok(*legacy),
        PersistedStudioStateOnDisk::Compact(env) => {
            if env.schema_version != COMPACT_PERSISTENCE_SCHEMA_VERSION {
                return Err(format!(
                    "Unsupported compact studio_state schema_version {}",
                    env.schema_version
                ));
            }
            let metadata = expand_meta(env.metadata, &env.clip_pool, &env.mix_states_pool)?;
            let mut commits = BTreeMap::new();
            for (cid, compact_commit) in env.jj_repo.commits {
                let mut files = BTreeMap::new();
                for (path, merge) in compact_commit.tree.files {
                    let expanded =
                        expand_merge(merge, &env.blob_pool, &env.clip_pool, &env.mix_states_pool)?;
                    files.insert(path, expanded);
                }
                commits.insert(
                    cid,
                    JjCommit {
                        commit_id: compact_commit.commit_id,
                        change_id: compact_commit.change_id,
                        parent_ids: compact_commit.parent_ids,
                        author_peer_id: compact_commit.author_peer_id,
                        author_name: compact_commit.author_name,
                        description: compact_commit.description,
                        timestamp_ms: compact_commit.timestamp_ms,
                        tree: JjTreeEntry {
                            files,
                            sample_cas_refs: compact_commit.tree.sample_cas_refs,
                        },
                        fork_origin: compact_commit.fork_origin,
                    },
                );
            }
            let jj_repo = TonaJjRepo::from_persisted_parts(TonaJjRepoParts {
                commits,
                wc_commit_id: env.jj_repo.wc_commit_id,
                wc_change_id: env.jj_repo.wc_change_id,
                bookmarks: env.jj_repo.bookmarks,
                op_log: env.jj_repo.op_log,
                author_peer_id: env.jj_repo.author_peer_id,
                author_name: env.jj_repo.author_name,
                fork_origin: env.jj_repo.fork_origin,
                rev: env.jj_repo.rev,
                change_seq: env.jj_repo.change_seq,
                working_copy: env.jj_repo.working_copy,
            });
            Ok(PersistedStudioState {
                source: env.source,
                revision: env.revision,
                sha256_hex: env.sha256_hex,
                workspace: env.workspace,
                jj_repo,
                metadata,
                event_log: env.event_log,
                last_keyframe_revision: env.last_keyframe_revision,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi_studio_state::persistence::{build_initial_jj_repo, default_project_metadata};

    #[test]
    fn test_compact_persistence_roundtrip_and_legacy_decode() {
        let src = String::from(crate::DEFAULT_INITIAL_SCRIPT);
        let ws = crate::ffi_workspace_ext::default_studio_workspace();
        let meta = default_project_metadata();
        let mut repo = build_initial_jj_repo(&src, &ws, &meta);
        let meta_json = serde_json::to_string(&meta).expect("serialize meta");
        for i in 0..32u64 {
            let next_src = format!("bpm: {}\n", 110 + i);
            let cid = repo.snapshot_working_copy_multi(
                [
                    (String::from("main.tona"), next_src),
                    (String::from(JJ_PROJECT_META_TREE_PATH), meta_json.clone()),
                ],
                None,
                "edit",
                1000 + i,
            );
            assert_ne!(cid.as_str(), "");
        }
        let persisted = PersistedStudioState {
            source: src,
            revision: 33,
            sha256_hex: String::from("abc123"),
            workspace: ws,
            jj_repo: repo,
            metadata: meta,
            event_log: Vec::new(),
            last_keyframe_revision: 32,
        };

        let legacy_bytes = serde_json::to_vec(&persisted).expect("legacy serialize");
        let compact_bytes = serialize_persisted_state_compact(&persisted).expect("compact encode");
        assert!(
            compact_bytes.len() * 3 < legacy_bytes.len(),
            "Expected compact encoding ({}) to be < 1/3 of legacy ({})",
            compact_bytes.len(),
            legacy_bytes.len()
        );

        let decoded_compact =
            deserialize_persisted_state_disk(&compact_bytes).expect("compact decode");
        assert_eq!(decoded_compact.revision, persisted.revision);
        assert_eq!(decoded_compact.metadata, persisted.metadata);
        assert_eq!(decoded_compact.jj_repo.commits, persisted.jj_repo.commits);
        assert_eq!(decoded_compact.jj_repo.op_log, persisted.jj_repo.op_log);
        assert_eq!(
            decoded_compact.jj_repo.change_seq(),
            persisted.jj_repo.change_seq()
        );

        let decoded_legacy =
            deserialize_persisted_state_disk(&legacy_bytes).expect("legacy decode");
        assert_eq!(decoded_legacy.revision, persisted.revision);
        assert_eq!(decoded_legacy.metadata, persisted.metadata);
        assert_eq!(decoded_legacy.jj_repo.commits, persisted.jj_repo.commits);
    }
}
