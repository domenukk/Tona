//! Synchronous OPFS (Origin Private File System) store for dedicated Web Workers.
//!
//! Provides synchronous snapshot persistence and append-only WAL logging
//! using `web_sys::FileSystemSyncAccessHandle` inside Dedicated Web Workers,
//! with session-scoped per-project in-memory fallback buffers (`M22.2`).

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    sync::Arc,
    vec::Vec,
};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

/// Project-independent global IndexedDB/OPFS key storing user-saved device presets (`M40.1`).
pub const GLOBAL_USER_DEVICE_PRESETS_KEY: &str = "__tona_user_device_presets__";

/// Project-independent global IndexedDB/OPFS key storing user-saved song/template presets.
pub const GLOBAL_USER_SONG_PRESETS_KEY: &str = "__tona_user_song_presets__";

/// Project-scoped named blob suffix storing the embedded `TonaJjRepo` history DAG (`M40.1`).
pub const JJ_REPO_NAMED_BLOB: &str = "jj_repo.json";

/// Named blob suffix for sample manifest metadata (persisted via its dedicated manifest key).
const SAMPLES_MANIFEST_NAMED_BLOB: &str = "samples_manifest.json";

static ORIGIN_BINARY_CAS: OnceLock<Mutex<BTreeMap<String, Arc<[u8]>>>> = OnceLock::new();

fn with_origin_cas<R>(f: impl FnOnce(&mut BTreeMap<String, Arc<[u8]>>) -> R) -> R {
    let lock = ORIGIN_BINARY_CAS.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut guard = match lock.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

/// Lightweight per-sample CAS index entry mapping a logical sample path to its single canonical `sha256` (`M40.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleCasIndexEntry {
    pub sha256: String,
    pub byte_len: usize,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Queued durable named-blob mutation to flush into browser `IndexedDB` / OPFS (`M40.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingNamedBlobOp {
    /// Either `"put"` or `"delete"`.
    pub op: String,
    /// Storage key (`"<project_id>/<name>"` for scoped blobs or `"__tona_user_device_presets__"` for global blobs).
    pub key: String,
    /// Raw blob payload bytes (empty on `"delete"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<u8>,
}

#[derive(Debug, Serialize)]
struct PendingNamedBlobHeaderDto<'a> {
    op: &'static str,
    key: &'a str,
}

/// Validates and normalizes a 64-character hexadecimal SHA-256 content digest (`M39.4`).
///
/// # Errors
/// Returns an error string if `raw` is not a valid 64-character hex string.
pub fn normalize_sha256_hex(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("Invalid SHA-256 hex digest: '{trimmed}'"));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Normalizes a project or `#s=<hash>` session identifier for storage scoping (`M22.2`).
#[must_use]
pub fn normalize_project_id(raw: &str) -> String {
    let mut clean = raw.trim();
    if let Some((_, after_hash)) = clean.split_once('#') {
        clean = after_hash;
    }
    if let Some(stripped) = clean.strip_prefix("s=") {
        clean = stripped;
    }
    if let Some((before_amp, _)) = clean.split_once('&') {
        clean = before_amp;
    }
    let filtered: String = clean
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if filtered.is_empty() {
        String::from("default_project")
    } else {
        filtered
    }
}

/// Synchronous storage layer backed by OPFS `FileSystemSyncAccessHandle`.
#[derive(Debug)]
pub struct OpfsStore {
    project_id: String,
    #[cfg(target_arch = "wasm32")]
    snapshot_handle: Option<web_sys::FileSystemSyncAccessHandle>,
    #[cfg(target_arch = "wasm32")]
    wal_handle: Option<web_sys::FileSystemSyncAccessHandle>,
    #[cfg(target_arch = "wasm32")]
    cas_handles: BTreeMap<String, web_sys::FileSystemSyncAccessHandle>,
    fallback_snapshots: BTreeMap<String, Vec<u8>>,
    fallback_wals: BTreeMap<String, Vec<Vec<u8>>>,
    fallback_blobs: BTreeMap<String, Vec<u8>>,
    global_blobs: BTreeMap<String, Vec<u8>>,
    named_cas_refs: BTreeMap<String, String>,
    sample_path_index: BTreeMap<String, BTreeMap<String, SampleCasIndexEntry>>,
    cas_blobs: BTreeMap<String, Arc<[u8]>>,
    pending_cas_hashes: BTreeSet<String>,
    pending_cas_deletes: Vec<String>,
    dirty_named_keys: BTreeSet<String>,
    deleted_named_keys: BTreeSet<String>,
    last_comp_path: Option<String>,
}

impl OpfsStore {
    /// Creates a new `OpfsStore` for the specified project.
    #[must_use]
    pub fn new(project_id: impl Into<String>) -> Self {
        let raw = project_id.into();
        Self {
            project_id: normalize_project_id(&raw),
            #[cfg(target_arch = "wasm32")]
            snapshot_handle: None,
            #[cfg(target_arch = "wasm32")]
            wal_handle: None,
            #[cfg(target_arch = "wasm32")]
            cas_handles: BTreeMap::new(),
            fallback_snapshots: BTreeMap::new(),
            fallback_wals: BTreeMap::new(),
            fallback_blobs: BTreeMap::new(),
            global_blobs: BTreeMap::new(),
            named_cas_refs: BTreeMap::new(),
            sample_path_index: BTreeMap::new(),
            cas_blobs: BTreeMap::new(),
            pending_cas_hashes: BTreeSet::new(),
            pending_cas_deletes: Vec::new(),
            dirty_named_keys: BTreeSet::new(),
            deleted_named_keys: BTreeSet::new(),
            last_comp_path: None,
        }
    }

    /// Bound project identifier.
    #[must_use]
    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    /// Updates the bound project identifier, detaching any previous project's OPFS handles.
    pub fn set_project_id(&mut self, project_id: impl Into<String>) {
        let raw = project_id.into();
        let normalized = normalize_project_id(&raw);
        if self.project_id != normalized {
            #[cfg(target_arch = "wasm32")]
            self.detach_sync_handle();
            self.project_id = normalized;
            self.last_comp_path = None;
        }
    }

    /// Stores the most recently allocated canonical `render_comp_takes` output path.
    pub(crate) fn set_last_comp_path(&mut self, path: Option<String>) {
        self.last_comp_path = path;
    }

    /// Drains the most recently allocated canonical `render_comp_takes` output path.
    #[must_use]
    pub(crate) const fn take_last_comp_path(&mut self) -> Option<String> {
        self.last_comp_path.take()
    }

    /// Attaches an active snapshot `FileSystemSyncAccessHandle` obtained inside a Dedicated Worker.
    #[cfg(target_arch = "wasm32")]
    pub fn attach_sync_handle(&mut self, handle: web_sys::FileSystemSyncAccessHandle) {
        self.attach_snapshot_handle(handle);
    }

    /// Attaches an active snapshot `FileSystemSyncAccessHandle` obtained inside a Dedicated Worker.
    #[cfg(target_arch = "wasm32")]
    pub fn attach_snapshot_handle(&mut self, handle: web_sys::FileSystemSyncAccessHandle) {
        if let Some(prev) = self.snapshot_handle.replace(handle) {
            prev.close();
        }
    }

    /// Attaches an active WAL `FileSystemSyncAccessHandle` obtained inside a Dedicated Worker.
    #[cfg(target_arch = "wasm32")]
    pub fn attach_wal_handle(&mut self, handle: web_sys::FileSystemSyncAccessHandle) {
        if let Some(prev) = self.wal_handle.replace(handle) {
            prev.close();
        }
    }

    /// Detaches and closes the active snapshot `FileSystemSyncAccessHandle`.
    #[cfg(target_arch = "wasm32")]
    pub fn detach_snapshot_handle(&mut self) {
        if let Some(handle) = self.snapshot_handle.take() {
            handle.close();
        }
    }

    /// Detaches and closes the active WAL `FileSystemSyncAccessHandle`.
    #[cfg(target_arch = "wasm32")]
    pub fn detach_wal_handle(&mut self) {
        if let Some(handle) = self.wal_handle.take() {
            handle.close();
        }
    }

    /// Detaches and closes both snapshot and WAL `FileSystemSyncAccessHandle` instances.
    #[cfg(target_arch = "wasm32")]
    pub fn detach_sync_handle(&mut self) {
        self.detach_snapshot_handle();
        self.detach_wal_handle();
    }

    /// Synchronously writes a snapshot to storage for the active `project_id`.
    ///
    /// # Errors
    /// Returns an error string if writing to OPFS fails.
    pub fn save_snapshot(&mut self, data: &[u8]) -> Result<usize, String> {
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = &self.snapshot_handle {
            handle
                .truncate_with_f64(0.0)
                .map_err(|e| format!("OPFS truncate failed: {e:?}"))?;
            let written = handle
                .write_with_u8_array(data)
                .map_err(|e| format!("OPFS write failed: {e:?}"))?;
            handle
                .flush()
                .map_err(|e| format!("OPFS flush failed: {e:?}"))?;
            return usize::try_from(written as u64).map_err(|e| format!("Invalid write size: {e}"));
        }

        let buf = self
            .fallback_snapshots
            .entry(self.project_id.clone())
            .or_default();
        buf.clear();
        buf.extend_from_slice(data);
        Ok(data.len())
    }

    /// Synchronously reads the latest snapshot from storage for the active `project_id`.
    ///
    /// # Errors
    /// Returns an error string if reading from OPFS fails.
    pub fn read_snapshot(&mut self) -> Result<Vec<u8>, String> {
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = &self.snapshot_handle {
            let size_f64 = handle
                .get_size()
                .map_err(|e| format!("OPFS get_size failed: {e:?}"))?;
            let size = usize::try_from(size_f64 as u64)
                .map_err(|e| format!("Invalid OPFS file size: {e}"))?;
            let mut buf = alloc::vec![0u8; size];
            let read = handle
                .read_with_u8_array(&mut buf)
                .map_err(|e| format!("OPFS read failed: {e:?}"))?;
            let read_bytes =
                usize::try_from(read as u64).map_err(|e| format!("Invalid read size: {e}"))?;
            buf.truncate(read_bytes);
            return Ok(buf);
        }

        Ok(match self.fallback_snapshots.get(&self.project_id) {
            Some(bytes) => bytes.clone(),
            None => Vec::new(),
        })
    }

    /// Synchronously appends an encoded WAL record for the active `project_id`.
    ///
    /// # Errors
    /// Returns an error string if appending to OPFS fails.
    pub fn append_wal(&mut self, record: &[u8]) -> Result<usize, String> {
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = &self.wal_handle {
            let written = handle
                .write_with_u8_array(record)
                .map_err(|e| format!("OPFS append failed: {e:?}"))?;
            handle
                .flush()
                .map_err(|e| format!("OPFS flush failed: {e:?}"))?;
            return usize::try_from(written as u64)
                .map_err(|e| format!("Invalid append size: {e}"));
        }

        self.fallback_wals
            .entry(self.project_id.clone())
            .or_default()
            .push(record.to_vec());
        Ok(record.len())
    }

    /// Synchronously reads all WAL records stored in the fallback buffer for the active `project_id`.
    #[must_use]
    pub fn read_all_fallback_wal(&self) -> &[Vec<u8>] {
        self.fallback_wals
            .get(&self.project_id)
            .map_or(&[], Vec::as_slice)
    }

    /// Builds the project-scoped key for a named binary or JSON blob (such as `samples_manifest` or `.wav` bytes).
    #[must_use]
    pub fn scoped_blob_key(&self, name: &str) -> String {
        format!("{}/{}", self.project_id, name.trim())
    }

    /// Synchronously persists a named blob scoped to the active `project_id` and marks it dirty
    /// for durable `IndexedDB` flushing (`M40.1`).
    ///
    /// # Errors
    /// Returns an error string if `name` is empty after trimming.
    pub fn save_named_blob(&mut self, name: &str, data: &[u8]) -> Result<usize, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(String::from("OPFS blob name cannot be empty"));
        }
        let key = self.scoped_blob_key(trimmed);
        self.named_cas_refs.remove(&key);
        let buf = self.fallback_blobs.entry(key.clone()).or_default();
        buf.clear();
        buf.extend_from_slice(data);
        if trimmed != SAMPLES_MANIFEST_NAMED_BLOB && !trimmed.starts_with("samples/") {
            self.deleted_named_keys.remove(&key);
            self.dirty_named_keys.insert(key);
        }
        Ok(data.len())
    }

    /// Associates a project-scoped named blob path (e.g. `samples/foo.wav`) with an existing
    /// canonical `sha256` CAS entry without copying the audio byte payload (`M40.1`).
    ///
    /// # Errors
    /// Returns an error if `name` is empty or `sha256` is not a valid 64-character hex digest.
    pub fn save_named_cas_alias(&mut self, name: &str, sha256: &str) -> Result<(), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(String::from("OPFS CAS alias name cannot be empty"));
        }
        let norm_sha = normalize_sha256_hex(sha256)?;
        let key = self.scoped_blob_key(trimmed);
        self.fallback_blobs.remove(&key);
        self.named_cas_refs.insert(key, norm_sha);
        Ok(())
    }

    /// Records a lightweight `logical_path -> sha256` mapping for the active project (`M40.1`).
    pub fn record_sample_cas_index(&mut self, logical_path: &str, entry: SampleCasIndexEntry) {
        let clean = logical_path.trim();
        if clean.is_empty() {
            return;
        }
        self.sample_path_index
            .entry(self.project_id.clone())
            .or_default()
            .insert(String::from(clean), entry);
    }

    /// Returns the active project's lightweight `logical_path -> sha256` index (`M40.1`).
    #[must_use]
    pub fn active_sample_cas_index(&self) -> Option<&BTreeMap<String, SampleCasIndexEntry>> {
        self.sample_path_index.get(&self.project_id)
    }

    /// Builds a typed `logical_path -> sha256` map of the active project's CAS samples (`M40.8b`).
    #[must_use]
    pub fn active_sample_cas_refs_map(&self) -> BTreeMap<String, String> {
        self.active_sample_cas_index()
            .map_or_else(BTreeMap::new, |idx| {
                idx.iter()
                    .filter(|(_, entry)| !entry.sha256.is_empty())
                    .map(|(path, entry)| (path.clone(), entry.sha256.clone()))
                    .collect()
            })
    }

    /// Clears the active project's `logical_path -> sha256` sample index (`M40.1`).
    pub fn clear_active_sample_cas_index(&mut self) {
        self.sample_path_index.remove(&self.project_id);
    }

    /// Returns the number of raw non-CAS fallback named blob entries (for deduplication audits).
    #[must_use]
    pub fn raw_fallback_blob_count(&self) -> usize {
        self.fallback_blobs.keys().len()
    }

    /// Deletes a project-scoped named blob and queues a durable `IndexedDB` deletion (`M40.1`).
    pub fn delete_named_blob(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let key = self.scoped_blob_key(trimmed);
        let removed_raw = self.fallback_blobs.remove(&key).is_some();
        let removed_ref = self.named_cas_refs.remove(&key).is_some();
        self.dirty_named_keys.remove(&key);
        if removed_raw && trimmed != SAMPLES_MANIFEST_NAMED_BLOB && !trimmed.starts_with("samples/")
        {
            self.deleted_named_keys.insert(key);
        }
        removed_raw || removed_ref
    }

    /// Synchronously reads a named blob scoped to the active `project_id`, transparently resolving
    /// zero-copy `named_cas_refs` aliases against the canonical binary CAS store (`M40.1`).
    #[must_use]
    pub fn read_named_blob(&self, name: &str) -> Option<Vec<u8>> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let key = self.scoped_blob_key(trimmed);
        if let Some(bytes) = self.fallback_blobs.get(&key) {
            return Some(bytes.clone());
        }
        if let Some(sha) = self.named_cas_refs.get(&key) {
            return self.read_cas_blob_arc(sha).map(|arc| arc.to_vec());
        }
        None
    }

    /// Persists a project-independent global blob (such as `__tona_user_device_presets__`) and
    /// queues it for durable browser `IndexedDB` persistence (`M40.1`).
    ///
    /// # Errors
    /// Returns an error if `key` is empty.
    pub fn save_global_blob(&mut self, key: &str, data: &[u8]) -> Result<usize, String> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(String::from("Global blob key cannot be empty"));
        }
        let owned_key = String::from(trimmed);
        let buf = self.global_blobs.entry(owned_key.clone()).or_default();
        buf.clear();
        buf.extend_from_slice(data);
        self.deleted_named_keys.remove(&owned_key);
        self.dirty_named_keys.insert(owned_key);
        Ok(data.len())
    }

    /// Reads a project-independent global blob (`M40.1`).
    #[must_use]
    pub fn read_global_blob(&self, key: &str) -> Option<Vec<u8>> {
        self.global_blobs.get(key.trim()).cloned()
    }

    /// Deletes a project-independent global blob and queues a durable `IndexedDB` delete (`M40.1`).
    pub fn delete_global_blob(&mut self, key: &str) -> bool {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return false;
        }
        let owned_key = String::from(trimmed);
        let removed = self.global_blobs.remove(&owned_key).is_some();
        self.dirty_named_keys.remove(&owned_key);
        if removed {
            self.deleted_named_keys.insert(owned_key);
        }
        removed
    }

    /// Reads any persisted scoped or global named blob by its full storage `key` (`M40.1`).
    #[must_use]
    pub fn read_persisted_blob_by_key(&self, key: &str) -> Option<Vec<u8>> {
        let trimmed = key.trim();
        if let Some(bytes) = self.global_blobs.get(trimmed) {
            return Some(bytes.clone());
        }
        self.fallback_blobs.get(trimmed).cloned()
    }

    /// Hydrates a persisted scoped (`"<project_id>/<name>"`) or global (`"__tona_*__"`) blob
    /// loaded from browser `IndexedDB` on worker startup without re-marking it dirty (`M40.1`).
    pub fn hydrate_persisted_blob(&mut self, key: &str, data: &[u8]) -> bool {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return false;
        }
        let owned_key = String::from(trimmed);
        self.dirty_named_keys.remove(&owned_key);
        self.deleted_named_keys.remove(&owned_key);
        if trimmed.starts_with("__") || !trimmed.contains('/') {
            self.global_blobs.insert(owned_key, data.to_vec());
        } else {
            self.named_cas_refs.remove(&owned_key);
            self.fallback_blobs.insert(owned_key, data.to_vec());
        }
        true
    }

    /// Drains all pending durable named-blob `put` and `delete` operations (`M40.1`).
    pub fn take_pending_named_blob_ops(&mut self) -> Vec<PendingNamedBlobOp> {
        let dirty = core::mem::take(&mut self.dirty_named_keys);
        let deleted = core::mem::take(&mut self.deleted_named_keys);
        let mut ops = Vec::with_capacity(dirty.len() + deleted.len());
        for key in dirty {
            if let Some(data) = self.read_persisted_blob_by_key(&key) {
                ops.push(PendingNamedBlobOp {
                    op: String::from("put"),
                    key,
                    data,
                });
            }
        }
        for key in deleted {
            ops.push(PendingNamedBlobOp {
                op: String::from("delete"),
                key,
                data: Vec::new(),
            });
        }
        ops
    }

    /// Drains pending named-blob operation headers (`{ op, key }`) while leaving blob data readable
    /// via [`OpfsStore::read_persisted_blob_by_key`] for zero-JSON binary `Uint8Array` extraction (`M40.1`).
    pub(crate) fn take_pending_named_blob_headers_json(&mut self) -> String {
        let dirty = core::mem::take(&mut self.dirty_named_keys);
        let deleted = core::mem::take(&mut self.deleted_named_keys);
        if dirty.is_empty() && deleted.is_empty() {
            return String::from("[]");
        }
        let mut headers: Vec<PendingNamedBlobHeaderDto<'_>> =
            Vec::with_capacity(dirty.len() + deleted.len());
        for key in &dirty {
            if self.global_blobs.contains_key(key) || self.fallback_blobs.contains_key(key) {
                headers.push(PendingNamedBlobHeaderDto { op: "put", key });
            }
        }
        for key in &deleted {
            headers.push(PendingNamedBlobHeaderDto { op: "delete", key });
        }
        serde_json::to_string(&headers).unwrap_or_else(|err| {
            tracing::warn!("take_pending_named_blob_headers_json serialize error: {err}");
            String::from("[]")
        })
    }

    /// Attaches a per-asset binary CAS `FileSystemSyncAccessHandle` (`tona_cas/<sha256>.bin`) (`M39.4`).
    ///
    /// # Errors
    /// Returns an error if `sha256` is not a valid 64-char hex digest.
    #[cfg(target_arch = "wasm32")]
    pub fn attach_cas_blob_handle(
        &mut self,
        sha256: &str,
        handle: web_sys::FileSystemSyncAccessHandle,
    ) -> Result<(), String> {
        let key = normalize_sha256_hex(sha256)?;
        if let Some(prev) = self.cas_handles.insert(key, handle) {
            prev.close();
        }
        Ok(())
    }

    /// Detaches and closes all open per-asset binary CAS handles (`M39.4`).
    #[cfg(target_arch = "wasm32")]
    pub fn detach_cas_blob_handles(&mut self) {
        let handles = core::mem::take(&mut self.cas_handles);
        for (_, handle) in handles {
            handle.close();
        }
    }

    /// Persists a standalone binary audio asset keyed strictly by content `sha256`, sharing one
    /// canonical `Arc<[u8]>` allocation and queuing `sha256` for browser OPFS/IDB durability (`M39.4`, `M40.1`).
    ///
    /// # Errors
    /// Returns an error if `sha256` is invalid, `data` is empty, or an attached OPFS handle fails.
    pub fn save_cas_blob(&mut self, sha256: &str, data: &[u8]) -> Result<usize, String> {
        self.save_cas_blob_with_pending(sha256, data, true)
    }

    /// Persists or hydrates a binary CAS asset, marking it pending for browser OPFS/IDB write only
    /// when `mark_pending` is `true` (`M40.1`).
    ///
    /// # Errors
    /// Returns an error if `sha256` is invalid, `data` is empty, or an attached OPFS handle fails.
    pub fn save_cas_blob_with_pending(
        &mut self,
        sha256: &str,
        data: &[u8],
        mark_pending: bool,
    ) -> Result<usize, String> {
        let key = normalize_sha256_hex(sha256)?;
        if data.is_empty() {
            return Err(String::from("CAS binary blob cannot be empty"));
        }
        let shared: Arc<[u8]> = if let Some(existing) = self.cas_blobs.get(&key) {
            Arc::clone(existing)
        } else {
            with_origin_cas(|m| {
                if let Some(existing) = m.get(&key) {
                    Arc::clone(existing)
                } else {
                    let created: Arc<[u8]> = Arc::from(data);
                    m.insert(key.clone(), Arc::clone(&created));
                    created
                }
            })
        };

        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = self.cas_handles.get(&key) {
            handle
                .truncate_with_f64(0.0)
                .map_err(|e| format!("OPFS CAS truncate failed: {e:?}"))?;
            let written = handle
                .write_with_u8_array(data)
                .map_err(|e| format!("OPFS CAS write failed: {e:?}"))?;
            handle
                .flush()
                .map_err(|e| format!("OPFS CAS flush failed: {e:?}"))?;
            let written_len = usize::try_from(written as u64)
                .map_err(|e| format!("Invalid OPFS CAS write size: {e}"))?;
            self.cas_blobs.insert(key.clone(), shared);
            self.pending_cas_deletes.retain(|queued| queued != &key);
            if mark_pending {
                self.pending_cas_hashes.insert(key);
            }
            return Ok(written_len);
        }

        self.cas_blobs.insert(key.clone(), shared);
        self.pending_cas_deletes.retain(|queued| queued != &key);
        if mark_pending {
            self.pending_cas_hashes.insert(key);
        }
        Ok(data.len())
    }

    /// Reads the shared zero-copy `Arc<[u8]>` handle for a CAS blob if present (`M40.1`).
    #[must_use]
    pub fn read_cas_blob_arc(&self, sha256: &str) -> Option<Arc<[u8]>> {
        let key = match normalize_sha256_hex(sha256) {
            Ok(k) => k,
            Err(err) => {
                tracing::debug!("OpfsStore::read_cas_blob_arc invalid sha256: {err}");
                return None;
            }
        };
        if let Some(arc) = self.cas_blobs.get(&key) {
            return Some(Arc::clone(arc));
        }
        with_origin_cas(|m| m.get(&key).cloned())
    }

    /// Drains all newly generated `(sha256, wav_bytes)` binary CAS blobs awaiting durable browser
    /// OPFS + `IndexedDB` persistence (covering `bounce_in_place`, `render_comp_takes`,
    /// `freeze_track`, audio `consolidate`, `create_empty_lane_clip`, and recorded takes, `M40.1`).
    pub fn take_pending_cas_blobs(&mut self) -> Vec<(String, Vec<u8>)> {
        let hashes = core::mem::take(&mut self.pending_cas_hashes);
        let mut out = Vec::with_capacity(hashes.len());
        for sha in hashes {
            if let Some(arc) = self.read_cas_blob_arc(&sha) {
                out.push((sha, arc.to_vec()));
            }
        }
        out
    }

    /// Drains only the SHA-256 hex digests of pending CAS blobs so JS workers can pull each binary
    /// payload as a zero-JSON `Uint8Array` via [`tona_studio_wasm_read_cas_blob_bytes`] (`M40.1`).
    pub fn take_pending_cas_hashes(&mut self) -> Vec<String> {
        core::mem::take(&mut self.pending_cas_hashes)
            .into_iter()
            .collect()
    }

    /// Reads a standalone binary asset keyed by `sha256` from OPFS handle or origin binary CAS (`M39.4`).
    ///
    /// # Errors
    /// Returns an error if `sha256` is invalid or reading an attached OPFS handle fails.
    pub fn read_cas_blob(&self, sha256: &str) -> Result<Option<Vec<u8>>, String> {
        let key = normalize_sha256_hex(sha256)?;
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = self.cas_handles.get(&key) {
            let size_f64 = handle
                .get_size()
                .map_err(|e| format!("OPFS CAS get_size failed: {e:?}"))?;
            let size = usize::try_from(size_f64 as u64)
                .map_err(|e| format!("Invalid OPFS CAS size: {e}"))?;
            if size > 0 {
                let mut buf = alloc::vec![0u8; size];
                let read = handle
                    .read_with_u8_array(&mut buf)
                    .map_err(|e| format!("OPFS CAS read failed: {e:?}"))?;
                let read_bytes = usize::try_from(read as u64)
                    .map_err(|e| format!("Invalid OPFS CAS read size: {e}"))?;
                buf.truncate(read_bytes);
                return Ok(Some(buf));
            }
        }
        if let Some(bytes) = self.cas_blobs.get(&key) {
            return Ok(Some(bytes.to_vec()));
        }
        Ok(with_origin_cas(|m| m.get(&key).map(|arc| arc.to_vec())))
    }

    /// Returns `true` when binary bytes for `sha256` exist in local or origin CAS (`M39.4`).
    #[must_use]
    pub fn has_cas_blob(&self, sha256: &str) -> bool {
        let key = match normalize_sha256_hex(sha256) {
            Ok(k) => k,
            Err(err) => {
                tracing::debug!("OpfsStore::has_cas_blob rejected invalid hash: {err}");
                return false;
            }
        };
        self.cas_blobs.contains_key(&key) || with_origin_cas(|m| m.contains_key(&key))
    }

    /// Returns `true` when any surviving project sample index or named alias references `sha256`.
    #[must_use]
    pub(crate) fn is_cas_hash_referenced(&self, sha256: &str) -> bool {
        let Ok(key) = normalize_sha256_hex(sha256) else {
            return false;
        };
        self.sample_path_index
            .values()
            .any(|idx| idx.values().any(|entry| entry.sha256 == key))
            || self.named_cas_refs.values().any(|sha| sha == &key)
    }

    /// Removes a binary CAS blob from both local store and origin cache, recording unreferenced
    /// evicted hashes in `pending_cas_deletes` for durable browser OPFS/IDB removal (`M39.4`, `M40.8b`).
    pub fn evict_cas_blob(&mut self, sha256: &str) -> bool {
        let key = match normalize_sha256_hex(sha256) {
            Ok(k) => k,
            Err(err) => {
                tracing::debug!("OpfsStore::evict_cas_blob rejected invalid hash: {err}");
                return false;
            }
        };
        let unreferenced = !self.is_cas_hash_referenced(&key);
        if unreferenced {
            self.pending_cas_hashes.remove(&key);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = self.cas_handles.remove(&key) {
            handle.close();
        }
        let local_removed = self.cas_blobs.remove(&key).is_some();
        let origin_removed = with_origin_cas(|m| m.remove(&key).is_some());
        let removed = local_removed || origin_removed;
        if removed && unreferenced && !self.pending_cas_deletes.iter().any(|h| h == &key) {
            self.pending_cas_deletes.push(key);
        }
        removed
    }

    /// Drains all unreferenced evicted CAS SHA-256 digests awaiting durable JS/OPFS/IDB removal (`M40.8b`).
    pub fn take_pending_cas_deletes(&mut self) -> Vec<String> {
        core::mem::take(&mut self.pending_cas_deletes)
    }

    /// Lists all locally stored binary CAS SHA-256 digests (`M39.4`).
    #[must_use]
    pub fn list_cas_hashes(&self) -> Vec<String> {
        self.cas_blobs.keys().cloned().collect()
    }

    /// Removes all in-memory fallback snapshot, WAL, and `<project_id>/*` named blob entries
    /// belonging to `raw_project_id`, and truncates open handles if it is the active project.
    pub fn delete_project_data(&mut self, raw_project_id: &str) {
        let norm = normalize_project_id(raw_project_id);
        if self.project_id == norm
            && let Err(err) = self.clear()
        {
            tracing::warn!(project_id = %norm, error = %err, "OpfsStore::delete_project_data clear warning");
        }
        self.fallback_snapshots.remove(&norm);
        self.fallback_wals.remove(&norm);
        self.sample_path_index.remove(&norm);
        let prefix = format!("{norm}/");
        let removed_keys: Vec<String> = self
            .fallback_blobs
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        for key in removed_keys {
            self.fallback_blobs.remove(&key);
            self.dirty_named_keys.remove(&key);
            self.deleted_named_keys.insert(key);
        }
        self.named_cas_refs.retain(|k, _| !k.starts_with(&prefix));
    }

    /// Clears all project-scoped snapshot, WAL, and named blob records from storage for the active
    /// `project_id` while preserving project-independent `global_blobs` (such as user presets).
    ///
    /// # Errors
    /// Returns an error string if truncating OPFS fails.
    pub fn clear(&mut self) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = &self.snapshot_handle {
            handle
                .truncate_with_f64(0.0)
                .map_err(|e| format!("OPFS snapshot truncate failed: {e:?}"))?;
            handle
                .flush()
                .map_err(|e| format!("OPFS snapshot flush failed: {e:?}"))?;
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = &self.wal_handle {
            handle
                .truncate_with_f64(0.0)
                .map_err(|e| format!("OPFS WAL truncate failed: {e:?}"))?;
            handle
                .flush()
                .map_err(|e| format!("OPFS WAL flush failed: {e:?}"))?;
        }

        self.fallback_snapshots.remove(&self.project_id);
        self.fallback_wals.remove(&self.project_id);
        self.sample_path_index.remove(&self.project_id);
        self.last_comp_path = None;
        let prefix = format!("{}/", self.project_id);
        self.fallback_blobs.retain(|k, _| !k.starts_with(&prefix));
        self.named_cas_refs.retain(|k, _| !k.starts_with(&prefix));
        self.dirty_named_keys.retain(|k| !k.starts_with(&prefix));
        Ok(())
    }
}

/// Drains newly generated binary CAS SHA-256 hashes as a JSON string array (`M40.1`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_take_pending_cas_hashes_json() -> String {
    crate::with_worker(|w| {
        let hashes = w.opfs.take_pending_cas_hashes();
        if hashes.is_empty() {
            return String::from("[]");
        }
        serde_json::to_string(&hashes).unwrap_or_else(|err| {
            tracing::warn!("tona_studio_wasm_take_pending_cas_hashes_json error: {err}");
            String::from("[]")
        })
    })
}

/// Drains unreferenced evicted binary CAS SHA-256 hashes as a JSON string array (`M40.8b`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_take_pending_cas_deletes_json() -> String {
    crate::with_worker(|w| {
        let hashes = w.opfs.take_pending_cas_deletes();
        if hashes.is_empty() {
            return String::from("[]");
        }
        serde_json::to_string(&hashes).unwrap_or_else(|err| {
            tracing::warn!("tona_studio_wasm_take_pending_cas_deletes_json error: {err}");
            String::from("[]")
        })
    })
}

/// Returns raw binary bytes for a content-addressed `sha256` blob as a zero-JSON `Uint8Array` (`M40.1`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_read_cas_blob_bytes(sha256: &str) -> Vec<u8> {
    crate::with_worker(|w| match w.opfs.read_cas_blob(sha256) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => Vec::new(),
        Err(err) => {
            tracing::debug!("tona_studio_wasm_read_cas_blob_bytes('{sha256}'): {err}");
            Vec::new()
        }
    })
}

/// Drains pending durable named-blob mutations (`[{ op: "put"|"delete", key }]`) as JSON (`M40.1`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_take_pending_named_blob_ops_json() -> String {
    crate::with_worker(|w| {
        w.flush_dirty_jj_repo_to_stores();
        w.opfs.take_pending_named_blob_headers_json()
    })
}

/// Reads raw bytes of a scoped or global durable named blob as a zero-JSON `Uint8Array` (`M40.1`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_read_persisted_blob_bytes(key: &str) -> Vec<u8> {
    crate::with_worker(|w| {
        if let Some(bytes) = w.opfs.read_persisted_blob_by_key(key) {
            bytes
        } else {
            tracing::debug!("tona_studio_wasm_read_persisted_blob_bytes miss for '{key}'");
            Vec::new()
        }
    })
}

/// Hydrates a durable scoped (`"<project_id>/jj_repo.json"`) or global
/// (`"__tona_user_device_presets__"`) blob into the active worker at startup (`M40.1`).
#[must_use]
#[wasm_bindgen]
pub fn tona_studio_wasm_hydrate_persisted_blob_bytes(key: &str, data: &[u8]) -> bool {
    crate::with_worker(|w| w.hydrate_persisted_named_blob(key, data))
}
