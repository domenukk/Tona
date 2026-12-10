//! Atomic Local Disk (`.json` + `.wal.jsonl` + content-addressed `snapshots/<sha256>.tona`)
//! and Cloud HTTP Storage Backend for Collaborative `Tona` Sessions.

use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::types::{
    DEFAULT_SESSION_TITLE, MAX_REVISION_HISTORY, SessionRevisionEntry, SessionSnapshotRecord,
};

/// Subdirectory under `storage_dir` storing `<session_hash>.json` and `<session_hash>.wal.jsonl`.
const SESSIONS_SUBDIR: &str = "sessions";

/// Subdirectory under `storage_dir` storing content-addressed `<sha256>.tona` script snapshots.
const SNAPSHOTS_SUBDIR: &str = "snapshots";

/// Timeout in milliseconds for outbound cloud storage HTTP sync requests.
const CLOUD_HTTP_TIMEOUT_MS: u64 = 2_500;

static MONOTONIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Computes the lowercase 64-character SHA-256 hex digest of `bytes`.
#[must_use]
pub fn compute_sha256_bytes_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn non_empty_storage_env_path(key: &str) -> Option<PathBuf> {
    match std::env::var(key) {
        Ok(val) if !val.trim().is_empty() => Some(PathBuf::from(val.trim())),
        Ok(_) | Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            tracing::warn!(key, "Storage environment variable contains invalid UTF-8");
            None
        }
    }
}

/// Resolves the user-scoped durable Tona data directory (`$TONA_STORAGE_DIR/<subdir>`,
/// `$XDG_DATA_HOME/tona/<subdir>`, or `$HOME/.local/share/tona/<subdir>`), never falling
/// back to `%TEMP%` / `/tmp`.
///
/// # Errors
/// Returns a configuration error string if neither `TONA_STORAGE_DIR` nor a user home/data
/// directory environment variable can be resolved.
pub fn resolve_user_tona_data_dir(subdir: &str) -> Result<PathBuf, String> {
    if let Some(base) = non_empty_storage_env_path("TONA_STORAGE_DIR") {
        return Ok(if subdir.is_empty() {
            base
        } else {
            base.join(subdir)
        });
    }
    if let Some(xdg) = non_empty_storage_env_path("XDG_DATA_HOME") {
        let base = xdg.join("tona");
        return Ok(if subdir.is_empty() {
            base
        } else {
            base.join(subdir)
        });
    }
    if let Some(home) =
        non_empty_storage_env_path("HOME").or_else(|| non_empty_storage_env_path("USERPROFILE"))
    {
        let base = home.join(".local").join("share").join("tona");
        return Ok(if subdir.is_empty() {
            base
        } else {
            base.join(subdir)
        });
    }
    if let Some(local_app) = non_empty_storage_env_path("LOCALAPPDATA") {
        let base = local_app.join("tona");
        return Ok(if subdir.is_empty() {
            base
        } else {
            base.join(subdir)
        });
    }
    Err(String::from(
        "Configuration error: cannot resolve user data directory (set TONA_STORAGE_DIR, XDG_DATA_HOME, or HOME)",
    ))
}

/// Atomically and durably writes `bytes` to `path` (`M0.14`).
///
/// Writes to `<filename>.tmp.<pid>.<counter>`, calls `sync_all()` on the file,
/// renames into place, and calls `sync_all()` on the parent directory.
///
/// # Errors
///
/// Returns an `io::Error` if creating the parent directory, writing/syncing the temp file,
/// renaming into place, or syncing the parent directory fails.
pub fn atomic_write_durable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let file_name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Target path has no file name")
    })?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let dir_path = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if !dir_path.exists() {
        fs::create_dir_all(dir_path)?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(dir_path)?;
        if meta.permissions().mode() & 0o222 == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Directory '{}' is read-only", dir_path.display()),
            ));
        }
    }

    let pid = std::process::id();
    let seq = MONOTONIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir_path.join(format!("{file_name}.tmp.{pid}.{seq}"));

    {
        let mut tmp_file = fs::File::create(&tmp_path)?;
        tmp_file.write_all(bytes)?;
        tmp_file.sync_all()?;
    }

    if let Err(rename_err) = fs::rename(&tmp_path, path) {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!(
                "[atomic_write_durable] Failed to clean up temp file '{}': {rm_err}",
                tmp_path.display()
            );
        }
        return Err(rename_err);
    }

    #[cfg(unix)]
    {
        let dir_file = fs::File::open(dir_path)?;
        dir_file.sync_all()?;
    }
    Ok(())
}

/// Content-addressed blob store with SHA-256 verification on read (`M0.14`).
#[derive(Debug, Clone)]
pub struct CasStore {
    root_dir: PathBuf,
}

impl CasStore {
    /// Creates a new `CasStore` rooted at `root_dir`.
    #[must_use]
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
        }
    }

    /// Root directory of this CAS store.
    #[must_use]
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Returns the on-disk blob path for `sha256_hex`.
    #[must_use]
    pub fn blob_path(&self, sha256_hex: &str) -> PathBuf {
        let safe_sha = sanitize_identifier(sha256_hex).to_ascii_lowercase();
        self.root_dir.join(format!("{safe_sha}.blob"))
    }

    /// Writes `bytes` into the CAS store and returns its SHA-256 hex digest.
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if writing or syncing the blob file fails.
    pub fn put_blob(&self, bytes: &[u8]) -> io::Result<String> {
        fs::create_dir_all(&self.root_dir)?;
        let sha256_hex = compute_sha256_bytes_hex(bytes);
        let path = self.blob_path(&sha256_hex);
        atomic_write_durable(&path, bytes)?;
        Ok(sha256_hex)
    }

    /// Reads the blob for `sha256_hex` and verifies its SHA-256 digest.
    ///
    /// # Errors
    ///
    /// Returns `io::ErrorKind::InvalidData` (`"CAS blob SHA-256 mismatch"`) if the read bytes
    /// do not match `sha256_hex`, or any underlying file I/O error.
    pub fn get_blob(&self, sha256_hex: &str) -> io::Result<Vec<u8>> {
        let safe_sha = sanitize_identifier(sha256_hex).to_ascii_lowercase();
        let primary = self.blob_path(&safe_sha);
        let vs_fallback = self.root_dir.join(format!("{safe_sha}.tona"));
        let raw_fallback = self.root_dir.join(&safe_sha);
        let target_path = if primary.exists() {
            primary
        } else if vs_fallback.exists() {
            vs_fallback
        } else {
            raw_fallback
        };
        let bytes = fs::read(&target_path)?;
        let actual_sha = compute_sha256_bytes_hex(&bytes);
        if actual_sha != safe_sha {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "CAS blob SHA-256 mismatch",
            ));
        }
        Ok(bytes)
    }
}

/// Configuration for optional Cloud Storage HTTP synchronization (GCS/S3/HTTP object store).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudStorageConfig {
    /// Base HTTP endpoint URL (e.g. `"http://127.0.0.1:9000"`).
    pub endpoint_url: String,
    /// Target bucket or namespace name (e.g. `"tona-sessions"`).
    pub bucket_name: String,
    /// Optional Bearer token for authenticated cloud buckets.
    pub bearer_token: Option<String>,
}

/// Persistent storage backend combining atomic local disk files, append-only JSONL WAL,
/// content-addressed `.tona` blobs, and optional Cloud Storage HTTP replication.
#[derive(Debug, Clone)]
pub struct SessionStorageBackend {
    storage_dir: PathBuf,
    cloud_config: Option<CloudStorageConfig>,
}

impl SessionStorageBackend {
    /// Initializes a storage backend rooted at `storage_dir` and ensures required subdirectories exist.
    ///
    /// # Errors
    ///
    /// Returns an error string if the session or snapshot directories cannot be created.
    pub fn new(
        storage_dir: impl Into<PathBuf>,
        cloud_config: Option<CloudStorageConfig>,
    ) -> Result<Self, String> {
        let root = storage_dir.into();
        let sessions_dir = root.join(SESSIONS_SUBDIR);
        let snapshots_dir = root.join(SNAPSHOTS_SUBDIR);
        fs::create_dir_all(&sessions_dir).map_err(|e| {
            format!(
                "Failed to create sessions directory '{}': {e}",
                sessions_dir.display()
            )
        })?;
        fs::create_dir_all(&snapshots_dir).map_err(|e| {
            format!(
                "Failed to create snapshots directory '{}': {e}",
                snapshots_dir.display()
            )
        })?;
        Ok(Self {
            storage_dir: root,
            cloud_config,
        })
    }

    /// Creates a `SessionStorageBackend` without eagerly failing if `storage_dir` is read-only.
    #[must_use]
    pub fn new_unchecked(
        storage_dir: impl Into<PathBuf>,
        cloud_config: Option<CloudStorageConfig>,
    ) -> Self {
        Self {
            storage_dir: storage_dir.into(),
            cloud_config,
        }
    }

    /// Root directory path on local disk.
    #[must_use]
    pub fn storage_dir(&self) -> &Path {
        &self.storage_dir
    }

    /// Configured cloud storage settings, if any.
    #[must_use]
    pub const fn cloud_config(&self) -> Option<&CloudStorageConfig> {
        self.cloud_config.as_ref()
    }

    /// Returns a [`CasStore`] backed by `<storage_dir>/snapshots`.
    #[must_use]
    pub fn cas_store(&self) -> CasStore {
        CasStore::new(self.storage_dir.join(SNAPSHOTS_SUBDIR))
    }

    /// Atomically persists a `SessionSnapshotRecord` to `<storage_dir>/sessions/<hash>.json`,
    /// writes the content-addressed `<storage_dir>/snapshots/<sha256>.tona`, and replicates to
    /// cloud storage if configured. Returns `Ok(true)` if cloud replication also succeeded.
    ///
    /// # Errors
    ///
    /// Returns an error string if local disk serialization or atomic durable write fails.
    pub fn save_session_atomic(&self, record: &SessionSnapshotRecord) -> Result<bool, String> {
        let safe_hash = sanitize_identifier(&record.session_hash);
        let sessions_dir = self.storage_dir.join(SESSIONS_SUBDIR);
        let final_path = sessions_dir.join(format!("{safe_hash}.json"));

        let json_bytes = serde_json::to_vec_pretty(record)
            .map_err(|e| format!("Failed to serialize session '{safe_hash}': {e}"))?;

        atomic_write_durable(&final_path, &json_bytes).map_err(|e| {
            format!(
                "Failed to atomically write session file '{}': {e}",
                final_path.display()
            )
        })?;

        self.write_content_addressed_snapshot(&record.sha256_hex, &record.source)?;

        let mut cloud_synced = false;
        if let Some(cfg) = &self.cloud_config {
            match cloud_http_put(cfg, &safe_hash, &json_bytes) {
                Ok(()) => {
                    cloud_synced = true;
                }
                Err(err) => {
                    eprintln!(
                        "[collab::storage] Cloud sync warning for session '{safe_hash}': {err}"
                    );
                }
            }
        }

        Ok(cloud_synced)
    }

    /// Writes a content-addressed `.tona` script blob to `<storage_dir>/snapshots/<sha256>.tona`.
    ///
    /// # Errors
    ///
    /// Returns an error string if writing the snapshot file fails.
    pub fn write_content_addressed_snapshot(
        &self,
        sha256_hex: &str,
        source: &str,
    ) -> Result<PathBuf, String> {
        let safe_sha = sanitize_identifier(sha256_hex).to_ascii_lowercase();
        let snap_path = self
            .storage_dir
            .join(SNAPSHOTS_SUBDIR)
            .join(format!("{safe_sha}.tona"));
        let needs_write = match fs::read(&snap_path) {
            Ok(existing) => compute_sha256_bytes_hex(&existing) != safe_sha,
            Err(err) => {
                tracing::debug!("Snapshot read error (treating as missing): {err}");
                true
            }
        };
        if needs_write {
            atomic_write_durable(&snap_path, source.as_bytes()).map_err(|e| {
                format!(
                    "Failed to write content-addressed snapshot '{}': {e}",
                    snap_path.display()
                )
            })?;
        }
        Ok(snap_path)
    }

    /// Reads a content-addressed `.tona` script blob by its SHA-256 hex digest and verifies its hash.
    ///
    /// # Errors
    ///
    /// Returns an error string if an I/O failure or SHA-256 mismatch occurs.
    pub fn load_content_addressed_snapshot(
        &self,
        sha256_hex: &str,
    ) -> Result<Option<String>, String> {
        let safe_sha = sanitize_identifier(sha256_hex).to_ascii_lowercase();
        let snap_path = self
            .storage_dir
            .join(SNAPSHOTS_SUBDIR)
            .join(format!("{safe_sha}.tona"));
        if !snap_path.exists() {
            return Ok(None);
        }
        let bytes = self.cas_store().get_blob(&safe_sha).map_err(|e| {
            format!(
                "Failed to read content-addressed snapshot '{}': {e}",
                snap_path.display()
            )
        })?;
        let text = String::from_utf8(bytes).map_err(|e| {
            format!(
                "Invalid UTF-8 in content-addressed snapshot '{}': {e}",
                snap_path.display()
            )
        })?;
        Ok(Some(text))
    }

    /// Appends a single revision entry to `<storage_dir>/sessions/<hash>.wal.jsonl` and calls `sync_all()`.
    ///
    /// # Errors
    ///
    /// Returns an error string if the WAL file cannot be opened, written, or synced.
    pub fn append_wal_entry(
        &self,
        session_hash: &str,
        entry: &SessionRevisionEntry,
    ) -> Result<(), String> {
        let safe_hash = sanitize_identifier(session_hash);
        let sessions_dir = self.storage_dir.join(SESSIONS_SUBDIR);
        fs::create_dir_all(&sessions_dir).map_err(|e| {
            format!(
                "Failed to create sessions directory '{}': {e}",
                sessions_dir.display()
            )
        })?;
        let wal_path = sessions_dir.join(format!("{safe_hash}.wal.jsonl"));
        let mut line = serde_json::to_string(entry)
            .map_err(|e| format!("Failed to serialize WAL entry: {e}"))?;
        line.push('\n');

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&wal_path)
            .map_err(|e| format!("Failed to open WAL file '{}': {e}", wal_path.display()))?;
        file.write_all(line.as_bytes())
            .map_err(|e| format!("Failed to append WAL entry '{}': {e}", wal_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("Failed to fsync WAL file '{}': {e}", wal_path.display()))?;
        Ok(())
    }

    /// Reads all WAL entries recorded for `session_hash` (checking both `.wal.jsonl` and `.wal`).
    ///
    /// # Errors
    ///
    /// Returns an error string if reading or parsing the WAL file fails.
    pub fn read_wal_entries(
        &self,
        session_hash: &str,
    ) -> Result<Vec<SessionRevisionEntry>, String> {
        let safe_hash = sanitize_identifier(session_hash);
        let sessions_dir = self.storage_dir.join(SESSIONS_SUBDIR);
        let primary_wal = sessions_dir.join(format!("{safe_hash}.wal.jsonl"));
        let fallback_wal = sessions_dir.join(format!("{safe_hash}.wal"));
        let wal_path = if primary_wal.exists() {
            primary_wal
        } else if fallback_wal.exists() {
            fallback_wal
        } else {
            return Ok(Vec::new());
        };
        let raw = fs::read_to_string(&wal_path)
            .map_err(|e| format!("Failed to read WAL file '{}': {e}", wal_path.display()))?;
        let mut entries = Vec::new();
        for (idx, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let entry: SessionRevisionEntry = serde_json::from_str(trimmed).map_err(|e| {
                format!(
                    "Failed to parse WAL line {} in '{}': {e}",
                    idx + 1,
                    wal_path.display()
                )
            })?;
            entries.push(entry);
        }
        Ok(entries)
    }

    /// Loads a `SessionSnapshotRecord` from disk and replays any newer WAL entries (`M0.16`).
    ///
    /// # Errors
    ///
    /// Returns an error string if a local file is corrupted or cannot be read.
    pub fn load_session(
        &self,
        session_hash: &str,
    ) -> Result<Option<SessionSnapshotRecord>, String> {
        let safe_hash = sanitize_identifier(session_hash);
        let local_path = self
            .storage_dir
            .join(SESSIONS_SUBDIR)
            .join(format!("{safe_hash}.json"));
        let mut snapshot_opt: Option<SessionSnapshotRecord> = if local_path.exists() {
            let bytes = fs::read(&local_path).map_err(|e| {
                format!(
                    "Failed to read session file '{}': {e}",
                    local_path.display()
                )
            })?;
            let record: SessionSnapshotRecord = serde_json::from_slice(&bytes).map_err(|e| {
                format!(
                    "Failed to parse session JSON '{}': {e}",
                    local_path.display()
                )
            })?;
            Some(record)
        } else {
            None
        };

        if snapshot_opt.is_none()
            && let Some(cfg) = &self.cloud_config
        {
            match cloud_http_get(cfg, &safe_hash) {
                Ok(Some(bytes)) => {
                    let record: SessionSnapshotRecord = serde_json::from_slice(&bytes)
                        .map_err(|e| format!("Failed to parse cloud session JSON: {e}"))?;
                    if let Err(err) = self.save_session_atomic(&record) {
                        eprintln!(
                            "[collab::storage] Failed to cache cloud session '{safe_hash}': {err}"
                        );
                    }
                    snapshot_opt = Some(record);
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!(
                        "[collab::storage] Cloud fetch warning for session '{safe_hash}': {err}"
                    );
                }
            }
        }

        let wal_entries = self.read_wal_entries(&safe_hash)?;
        if snapshot_opt.is_none() && wal_entries.is_empty() {
            return Ok(None);
        }

        let mut record = snapshot_opt.unwrap_or_else(|| SessionSnapshotRecord {
            session_hash: safe_hash,
            title: DEFAULT_SESSION_TITLE.to_string(),
            revision: 0,
            sha256_hex: String::new(),
            source: String::new(),
            updated_at_unix_ms: 0,
            history: Vec::new(),
            comment_threads: alloc::collections::BTreeMap::new(),
            chat_messages: Vec::new(),
            revision_dag: None,
            sample_cas_refs: alloc::collections::BTreeMap::new(),
            track_locks: alloc::collections::BTreeMap::new(),
            peer_roles: alloc::collections::BTreeMap::new(),
            agent_room_policy: crate::agent_tools::SharedRoomAgentPolicy::Everyone,
        });

        let mut replayed_files = record.files();
        let mut replayed_any = false;
        for entry in wal_entries {
            let is_override_rev1 = entry.revision == 1
                && record.revision == 1
                && record.history.last().is_some_and(|h| {
                    h.author_peer_id == "system" && entry.author_peer_id != "system"
                });
            if entry.revision > record.revision || is_override_rev1 {
                replayed_any = true;
                let rel_path = if entry.relative_path.trim().is_empty() {
                    super::types::default_relative_path()
                } else {
                    String::from(entry.relative_path.trim())
                };
                replayed_files.insert(rel_path.clone(), entry.source_snapshot.clone());
                record.revision = entry.revision;
                if rel_path == "main.tona" {
                    record.sha256_hex.clone_from(&entry.sha256_hex);
                    record.source.clone_from(&entry.source_snapshot);
                } else if record.source.is_empty()
                    && let Some(main_src) = replayed_files.get("main.tona")
                {
                    record.source.clone_from(main_src);
                    record.sha256_hex = super::compute_sha256_hex(main_src);
                }
                record.updated_at_unix_ms = entry.timestamp_unix_ms;
                let dag = record.revision_dag.get_or_insert_with(|| {
                    super::span_ot_dag::MultiFileRevisionDag::new(replayed_files.clone())
                });
                let parent_rev = (dag.head_rev_id != entry.revision).then_some(dag.head_rev_id);
                let tree_hash = super::span_ot_dag::compute_tree_sha256(&replayed_files);
                dag.nodes.insert(
                    entry.revision,
                    super::span_ot_dag::RevisionDagNode {
                        rev_id: entry.revision,
                        parent_rev_id: parent_rev,
                        branch_name: dag.active_branch.clone(),
                        files_snapshot: replayed_files.clone(),
                        tree_hash,
                        applied_edit: None,
                    },
                );
                dag.head_rev_id = entry.revision;
                dag.advance_next_rev_id_past(entry.revision);
                if is_override_rev1 {
                    record.history.clear();
                }
                record.history.push(entry);
                if record.history.len() > MAX_REVISION_HISTORY {
                    let excess = record.history.len() - MAX_REVISION_HISTORY;
                    record.history.drain(0..excess);
                }
            }
        }
        if replayed_any && super::types::is_placeholder_session_title(&record.title) {
            record.title = super::types::resolve_session_display_title(None, &record.source);
        }
        if replayed_any && replayed_files.len() > 1 {
            let cur_main = replayed_files
                .get("main.tona")
                .cloned()
                .unwrap_or_else(|| record.source.clone());
            let track_files: alloc::collections::BTreeMap<String, String> = replayed_files
                .iter()
                .filter(|(k, _)| k.as_str() != "main.tona")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let ws = crate::workspace::TonaWorkspace::from_bare_sources(cur_main, track_files);
            let lane_ws = crate::workspace::lanes::LaneWorkspace::from_tona_workspace(&ws);
            let recomposed = crate::workspace::lanes::join_lane_files(&lane_ws);
            record.sha256_hex = super::compute_sha256_hex(&recomposed);
            record.source = recomposed;
        }

        Ok(Some(record))
    }

    /// Lists all persisted sessions on local disk, including WAL-only sessions that do not yet have a `.json` snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error string if reading the sessions directory fails.
    pub fn list_persisted_sessions(&self) -> Result<Vec<SessionSnapshotRecord>, String> {
        let sessions_dir = self.storage_dir.join(SESSIONS_SUBDIR);
        if !sessions_dir.exists() {
            return Ok(Vec::new());
        }
        let dir_iter = fs::read_dir(&sessions_dir).map_err(|e| {
            format!(
                "Failed to read sessions directory '{}': {e}",
                sessions_dir.display()
            )
        })?;
        let mut session_hashes = BTreeSet::new();
        for entry_res in dir_iter {
            let entry = match entry_res {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("[collab::storage] Directory entry read warning: {e}");
                    continue;
                }
            };
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if file_name.contains(".tmp.") {
                continue;
            }
            if let Some(stem) = file_name.strip_suffix(".wal.jsonl") {
                session_hashes.insert(stem.to_string());
            } else if let Some(stem) = file_name.strip_suffix(".wal") {
                session_hashes.insert(stem.to_string());
            } else if let Some(stem) = file_name.strip_suffix(".json") {
                session_hashes.insert(stem.to_string());
            }
        }

        let mut records = Vec::new();
        for hash in session_hashes {
            match self.load_session(&hash) {
                Ok(Some(rec)) => records.push(rec),
                Ok(None) => {}
                Err(e) => {
                    eprintln!("[collab::storage] Skipping corrupted session '{hash}': {e}");
                }
            }
        }
        records.sort_by_key(|a| std::cmp::Reverse(a.updated_at_unix_ms));
        Ok(records)
    }
}

fn sanitize_identifier(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches("#s=").trim_start_matches('#');
    let filtered: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if filtered.is_empty() {
        "default_session".to_string()
    } else {
        filtered
    }
}

fn parse_http_url(endpoint: &str) -> Result<(String, u16, String), String> {
    let without_scheme = endpoint
        .strip_prefix("http://")
        .ok_or_else(|| format!("Unsupported cloud endpoint scheme in '{endpoint}'"))?;
    let (host_port, base_path) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, ""),
    };
    let (host, port) = match host_port.find(':') {
        Some(idx) => {
            let p = host_port[idx + 1..]
                .parse::<u16>()
                .map_err(|e| format!("Invalid port in '{endpoint}': {e}"))?;
            (host_port[..idx].to_string(), p)
        }
        None => (host_port.to_string(), 80),
    };
    Ok((host, port, base_path.trim_end_matches('/').to_string()))
}

fn cloud_http_put(cfg: &CloudStorageConfig, session_hash: &str, body: &[u8]) -> Result<(), String> {
    let (host, port, base_path) = parse_http_url(&cfg.endpoint_url)?;
    let path = format!("{base_path}/{}/{session_hash}.json", cfg.bucket_name);
    let mut stream = TcpStream::connect((host.as_str(), port))
        .map_err(|e| format!("Failed to connect to cloud storage {host}:{port}: {e}"))?;
    let timeout = Some(Duration::from_millis(CLOUD_HTTP_TIMEOUT_MS));
    if let Err(e) = stream.set_read_timeout(timeout) {
        eprintln!("collab timeout: {e}");
    }
    if let Err(e) = stream.set_write_timeout(timeout) {
        eprintln!("collab timeout: {e}");
    }

    let auth_header = cfg
        .bearer_token
        .as_ref()
        .map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
    let req_head = format!(
        "PUT {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{auth_header}Connection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(req_head.as_bytes())
        .and_then(|()| stream.write_all(body))
        .and_then(|()| stream.flush())
        .map_err(|e| format!("Failed to send cloud PUT request: {e}"))?;

    let mut resp = String::new();
    stream
        .read_to_string(&mut resp)
        .map_err(|e| format!("Failed to read cloud PUT response: {e}"))?;
    let status_line = resp.lines().next().unwrap_or("");
    if status_line.contains(" 200 ")
        || status_line.contains(" 201 ")
        || status_line.contains(" 204 ")
    {
        Ok(())
    } else {
        Err(format!("Cloud PUT rejected with status '{status_line}'"))
    }
}

fn cloud_http_get(cfg: &CloudStorageConfig, session_hash: &str) -> Result<Option<Vec<u8>>, String> {
    let (host, port, base_path) = parse_http_url(&cfg.endpoint_url)?;
    let path = format!("{base_path}/{}/{session_hash}.json", cfg.bucket_name);
    let mut stream = TcpStream::connect((host.as_str(), port))
        .map_err(|e| format!("Failed to connect to cloud storage {host}:{port}: {e}"))?;
    let timeout = Some(Duration::from_millis(CLOUD_HTTP_TIMEOUT_MS));
    if let Err(e) = stream.set_read_timeout(timeout) {
        eprintln!("collab timeout: {e}");
    }
    if let Err(e) = stream.set_write_timeout(timeout) {
        eprintln!("collab timeout: {e}");
    }

    let auth_header = cfg
        .bearer_token
        .as_ref()
        .map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
    let req_head = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\n{auth_header}Connection: close\r\n\r\n"
    );
    stream
        .write_all(req_head.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|e| format!("Failed to send cloud GET request: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("Failed to read cloud GET response: {e}"))?;

    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response from cloud storage".to_string())?;
    let head_str = String::from_utf8_lossy(&raw[..header_end]);
    let status_line = head_str.lines().next().unwrap_or("");
    if status_line.contains(" 404 ") {
        return Ok(None);
    }
    if !status_line.contains(" 200 ") {
        return Err(format!("Cloud GET failed with status '{status_line}'"));
    }
    Ok(Some(raw[header_end + 4..].to_vec()))
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;

    use super::SessionStorageBackend;
    use crate::collab::{
        CollabClientMessage, CollabIntentOp, CollabSessionManager, OpLogRecord, ServerEnvelope,
        SessionRole, SurgicalSpanEditOp, TextSpanPatch, compute_sha256_hex,
    };

    #[test]
    fn gate_r_h2_h5_actor_title_history_locks_roles_wal_recompose_and_restore_oplog() {
        let dir = tempfile::tempdir().expect("tempdir");
        let hash = "h2h5persist01";
        let main_src = r#"use "tracks/lead.tona"
bpm: 124
#main 2bars { }
song { #main }
"#;
        let lead_v1 = r#"lead = PolySynth(cutoff: 1000hz)
#main { lead [C4 E4 G4 B4] }
"#;
        let lead_v2 = r#"lead = PolySynth(cutoff: 1850hz)
#main { lead [C4 E4 G4 B4] }
"#;

        // 1. Seed session with custom title, locks, and peer roles; submit lane OpLogRecord.
        {
            let mgr = CollabSessionManager::new(
                SessionStorageBackend::new(dir.path(), None).expect("storage"),
            );
            let _created = mgr
                .create_or_get_session(Some(hash), Some("Berlin Custom Title"), Some(main_src))
                .expect("create");
            let _tree = mgr
                .seed_multi_file_workspace(
                    hash,
                    BTreeMap::from([
                        (String::from("main.tona"), String::from(main_src)),
                        (String::from("tracks/lead.tona"), String::from(lead_v1)),
                    ]),
                )
                .expect("seed");

            // Set peer role & track lock via SessionActor and verify persistence.
            let _role_ev = mgr
                .submit_session_op(
                    hash,
                    OpLogRecord::new_intent(
                        "op_role",
                        "@alice",
                        1,
                        CollabIntentOp::SetPeerRole {
                            target_peer_id: String::from("@bob"),
                            role: SessionRole::Jammer,
                        },
                    ),
                )
                .expect("set role");
            let _lock_ev = mgr
                .submit_session_op(
                    hash,
                    OpLogRecord::new_intent(
                        "op_lock",
                        "@alice",
                        1,
                        CollabIntentOp::SetTrackLock {
                            track_id: String::from("lead"),
                            owner: Some(String::from("@alice")),
                        },
                    ),
                )
                .expect("set lock");

            // SubmitOp editing lane file tracks/lead.tona must recompose actor.source() and full_source_hash!
            let p1000 = lead_v1.find("1000hz").expect("1000hz");
            let op_env = mgr
                .submit_session_op(
                    hash,
                    OpLogRecord::new_span_patch(
                        "op_lane_1850",
                        "@alice",
                        1,
                        TextSpanPatch::for_file("tracks/lead.tona", p1000, p1000 + 6, "1850hz"),
                    ),
                )
                .expect("submit lane op");
            assert!(matches!(op_env, ServerEnvelope::OpCommitted(_)));

            let actor_arc = mgr.session_actor(hash).expect("actor");
            let actor = actor_arc.lock().expect("lock");
            assert_eq!(
                actor.full_source_hash(),
                compute_sha256_hex(actor.source()),
                "SessionActor full_source_hash must always match sha256(recomposed source)"
            );
            assert!(
                actor.source().contains("1.85khz") || actor.source().contains("1850hz"),
                "SessionActor source must contain recomposed lane edit: {}",
                actor.source()
            );
            let snap = actor.to_snapshot_record();
            drop(actor);
            assert_eq!(snap.title, "Berlin Custom Title");
            assert_ne!(snap.history.len(), 0);
            assert_eq!(
                snap.track_locks.get("lead").map(String::as_str),
                Some("@alice")
            );
            assert_eq!(snap.peer_roles.get("bob"), Some(&SessionRole::Jammer));
        }

        // 2. Restart server (and test LRU eviction with cap=1): locks, roles, title, and WAL-replayed source survive!
        let mgr2 = CollabSessionManager::with_max_resident_sessions(
            SessionStorageBackend::new(dir.path(), None).expect("storage 2"),
            1,
        );
        // Force LRU eviction by creating another session.
        let _other = mgr2
            .create_or_get_session(Some("evictor99999"), Some("Other"), Some("bpm: 99\n"))
            .expect("evictor");

        let reloaded = mgr2.get_session(hash).expect("get").expect("present");
        assert_eq!(reloaded.title, "Berlin Custom Title");
        assert_eq!(reloaded.sha256_hex, compute_sha256_hex(&reloaded.source));
        assert!(
            reloaded.source.contains("1.85khz") || reloaded.source.contains("1850hz"),
            "Reloaded source must contain recomposed lane edit: {}",
            reloaded.source
        );
        assert_eq!(
            mgr2.peer_session_role(hash, "@bob").expect("bob role"),
            SessionRole::Jammer
        );

        // Track lock must still block @bob after restart + LRU eviction!
        let bob_blocked = mgr2
            .apply_surgical_edit(
                hash,
                SurgicalSpanEditOp::for_file(
                    "@bob",
                    reloaded.revision,
                    "tracks/lead.tona",
                    0,
                    4,
                    "lead",
                    "bob blocked after restart",
                ),
            )
            .expect("bob edit");
        assert!(matches!(
            bob_blocked,
            crate::collab::CollabServerEvent::Reject { .. }
        ));

        // 3. WAL-only lane replay (delete snapshot json AFTER recording WAL edit at rev 3) recomposes record.source!
        let _r3 = mgr2
            .apply_surgical_edit(
                hash,
                SurgicalSpanEditOp::for_file(
                    "@alice",
                    reloaded.revision,
                    "tracks/lead.tona",
                    0,
                    lead_v2.len(),
                    r#"lead = PolySynth(cutoff: 2400hz)
#main { lead [C4 E4 G4 B4] }
"#,
                    "r3 lane edit",
                ),
            )
            .expect("r3");
        let disk_replayed = mgr2
            .storage()
            .load_session(hash)
            .expect("load wal replayed")
            .expect("present");
        assert_eq!(disk_replayed.revision, 3);
        assert_eq!(
            disk_replayed.sha256_hex,
            compute_sha256_hex(&disk_replayed.source)
        );
        assert!(
            disk_replayed.source.contains("2.4khz") || disk_replayed.source.contains("2400hz"),
            "WAL replay must recompose lane edit into record.source: {}",
            disk_replayed.source
        );

        // 4. RestoreRevision appends OpLogRecord to SessionActor.oplog so concurrent older-rev SubmitOp rebases!
        let _restored = mgr2
            .handle_client_message(
                hash,
                CollabClientMessage::RestoreRevision {
                    peer_id: String::from("@alice"),
                    target_revision: 2,
                },
            )
            .expect("restore rev 2");
        let actor2_arc = mgr2.session_actor(hash).expect("actor2");
        let oplog_has_restore = actor2_arc
            .lock()
            .expect("lock")
            .oplog()
            .iter()
            .any(|rec| rec.committed_rev == 4 && rec.relative_path == "tracks/lead.tona");
        assert!(
            oplog_has_restore,
            "RestoreRevision must append an OpLogRecord at rev 4 into SessionActor.oplog"
        );
    }
}
