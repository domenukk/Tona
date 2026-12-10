//! Authoritative multi-file workspace synchronization, path normalization, and SHA-256 helpers.

use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::{
    super::{
        CollabServerEvent, CollabSessionManager, MultiFileSurgicalEdit, SESSION_HASH_HEX_LEN,
        SNAPSHOT_CHECKPOINT_INTERVAL, SessionRevisionEntry, default_relative_path, lock_unpoisoned,
    },
    append_dag_node_and_trim_history, recompose_session_source_from_files,
};

impl CollabSessionManager {
    /// # Errors
    /// Returns an `io::Error` if appending a WAL entry or saving a snapshot fails.
    pub fn try_sync_authoritative_workspace_files(
        &self,
        target_hash: &str,
        main_source: &str,
        workspace_files: &std::collections::BTreeMap<String, String>,
        desc: &str,
    ) -> std::io::Result<()> {
        if target_hash.trim().is_empty() {
            return Ok(());
        }
        let norm_hash = normalize_session_hash(target_hash);
        let synced_state = self.with_session_mut(&norm_hash, |s| {
            let mut target_files = std::collections::BTreeMap::new();
            target_files.insert(default_relative_path(), main_source.to_string());
            if workspace_files.is_empty() {
                for (k, v) in &s.files {
                    if k != "main.tona" {
                        target_files.insert(k.clone(), v.clone());
                    }
                }
            } else {
                for (raw_key, content) in workspace_files {
                    let norm_key = normalize_collab_workspace_path(raw_key);
                    if norm_key != "main.tona" {
                        target_files.insert(norm_key, content.clone());
                    }
                }
            }

            let mut changed_entries: Vec<(String, String, String)> = Vec::new();
            for (rel_path, new_src) in &target_files {
                let old_src = s.files.get(rel_path).cloned().unwrap_or_else(|| {
                    if rel_path == "main.tona" {
                        s.source.clone()
                    } else {
                        String::new()
                    }
                });
                if old_src != *new_src {
                    changed_entries.push((rel_path.clone(), old_src, new_src.clone()));
                }
            }
            let removed_keys: Vec<String> = if workspace_files.is_empty() {
                Vec::new()
            } else {
                s.files
                    .keys()
                    .filter(|k| k.as_str() != "main.tona" && !target_files.contains_key(*k))
                    .cloned()
                    .collect()
            };

            if changed_entries.is_empty() && removed_keys.is_empty() {
                if s.files.len() == 1 && s.source == main_source {
                    return Ok(None);
                }
                if s.files == target_files {
                    return Ok(None);
                }
                let old_src = s.source.clone();
                if old_src == main_source {
                    return Ok(None);
                }
                changed_entries.push((default_relative_path(), old_src, main_source.to_string()));
            }

            if changed_entries.is_empty() && !removed_keys.is_empty() {
                let old_main = s
                    .files
                    .get("main.tona")
                    .cloned()
                    .unwrap_or_else(|| s.source.clone());
                changed_entries.push((default_relative_path(), old_main, main_source.to_string()));
            }

            for k in &removed_keys {
                s.files.remove(k);
            }

            for (rel_path, old_src, new_src) in changed_entries {
                let file_sha = compute_sha256_hex(&new_src);
                let now = current_unix_ms();
                let prev_len = old_src.len();
                let next_rev = s.revision + 1;
                let (jj_change_id, jj_commit_id, jj_unified_diff) =
                    s.record_jj_revision_for_file(&rel_path, &old_src, &new_src, desc, now);
                let rev_entry = SessionRevisionEntry {
                    revision: next_rev,
                    sha256_hex: file_sha.clone(),
                    author_peer_id: "local_studio".to_string(),
                    timestamp_unix_ms: now,
                    description: desc.to_string(),
                    relative_path: rel_path.clone(),
                    edit_start_byte: 0,
                    edit_end_byte: prev_len,
                    replacement_len: new_src.len(),
                    source_snapshot: new_src.clone(),
                    jj_change_id: jj_change_id.clone(),
                    jj_commit_id: jj_commit_id.clone(),
                    jj_unified_diff: jj_unified_diff.clone(),
                };
                self.storage.append_wal_entry(&norm_hash, &rev_entry)?;
                s.files.insert(rel_path.clone(), new_src.clone());
                recompose_session_source_from_files(s, main_source, &file_sha);
                s.revision = next_rev;
                s.updated_at_unix_ms = now;
                s.sync_lens_and_hot_reload_runtime();
                append_dag_node_and_trim_history(
                    s,
                    next_rev,
                    MultiFileSurgicalEdit {
                        peer_id: "local_studio".to_string(),
                        base_revision: next_rev.saturating_sub(1),
                        relative_file_path: rel_path.clone(),
                        start_byte: 0,
                        end_byte: prev_len,
                        replacement_text: new_src.clone(),
                        timestamp_us: now.saturating_mul(1_000),
                    },
                    rev_entry,
                );
                s.broadcast(&CollabServerEvent::EditApplied {
                    relative_path: rel_path,
                    revision: s.revision,
                    sha256_hex: file_sha,
                    author_peer_id: "local_studio".to_string(),
                    description: desc.to_string(),
                    rebased_start_byte: 0,
                    rebased_end_byte: prev_len,
                    replacement_text: new_src.clone(),
                    source: new_src,
                    lens: Box::new(s.lens.clone()),
                    jj_change_id,
                    jj_commit_id,
                    jj_unified_diff,
                });
            }

            if s.revision.is_multiple_of(SNAPSHOT_CHECKPOINT_INTERVAL)
                || s.files.len() > 1
                || !removed_keys.is_empty()
            {
                self.storage.save_session_atomic(&s.to_snapshot_record())?;
            }
            Ok(Some((
                s.files.clone(),
                s.source.clone(),
                s.revision,
                s.title.clone(),
                s.history.clone(),
            )))
        });

        match synced_state {
            Ok(Some((files, composed_src, rev, title, history))) => {
                if let Some(actor_arc) = self.get_actor(&norm_hash) {
                    let mut actor = lock_unpoisoned(&actor_arc);
                    actor.sync_from_external_commit(files, composed_src, rev, None);
                    actor.sync_metadata(title, history);
                }
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(msg) if msg.contains("not found") => Ok(()),
            Err(msg) => Err(std::io::Error::other(msg)),
        }
    }

    pub fn sync_authoritative_workspace_files(
        &self,
        target_hash: &str,
        main_source: &str,
        workspace_files: &std::collections::BTreeMap<String, String>,
        desc: &str,
    ) {
        if let Err(err) = self.try_sync_authoritative_workspace_files(
            target_hash,
            main_source,
            workspace_files,
            desc,
        ) {
            eprintln!("[collab::sync_authoritative_workspace_files] Persistence error: {err}");
        }
    }

    /// # Errors
    /// Returns an `io::Error` if appending the WAL entry or saving a periodic snapshot fails.
    pub fn try_sync_authoritative_source(
        &self,
        target_hash: &str,
        source: &str,
        desc: &str,
    ) -> std::io::Result<()> {
        self.try_sync_authoritative_workspace_files(
            target_hash,
            source,
            &std::collections::BTreeMap::new(),
            desc,
        )
    }

    pub fn sync_authoritative_source(&self, target_hash: &str, source: &str, desc: &str) {
        if let Err(err) = self.try_sync_authoritative_source(target_hash, source, desc) {
            eprintln!("[collab::sync_authoritative_source] Persistence error: {err}");
        }
    }
}

pub(super) fn normalize_collab_workspace_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches("./");
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("main.tona")
        || trimmed.eq_ignore_ascii_case("main.vs")
    {
        return String::from("main.tona");
    }
    let has_vs_ext = std::path::Path::new(trimmed)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs"));
    let mut clean_rel = trimmed;
    while let Some(rest) = clean_rel.strip_prefix("tracks/") {
        clean_rel = rest;
    }
    if has_vs_ext {
        return format!("tracks/{clean_rel}");
    }
    format!("tracks/{clean_rel}.tona")
}

/// Normalizes a session hash or `#s=<hash>` URL fragment into a clean lowercase alphanumeric key.
#[must_use]
pub fn normalize_session_hash(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches("#s=").trim_start_matches('#');
    let cleaned: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if cleaned.is_empty() {
        "default00001".to_string()
    } else {
        cleaned
    }
}

/// Computes the lowercase 64-character SHA-256 hex digest of `content`.
#[must_use]
pub fn compute_sha256_hex(content: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn generate_session_hash(title: &str, source: &str) -> String {
    let full = compute_sha256_hex(&format!("{title}:{}:{source}", current_unix_ms()));
    full[..SESSION_HASH_HEX_LEN].to_string()
}

#[must_use]
pub fn current_unix_ms() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }
    #[cfg(target_arch = "wasm32")]
    {
        0
    }
}
