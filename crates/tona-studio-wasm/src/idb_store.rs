//! `IndexedDB` fallback store for Web Worker persistence.
//!
//! Provides structured record models, serialization, and a session-scoped
//! in-memory cache mirroring browser `IndexedDB` object stores (`M22.2`).

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::opfs_store::{normalize_project_id, normalize_sha256_hex};

/// Standalone binary audio blob stored in the dedicated `IndexedDB` `blobs` object store (`M39.4`).
///
/// Keyed by lowercase 64-char `sha256` digest with raw binary bytes (zero hex encoding).
#[derive(Debug, Clone, PartialEq)]
pub struct IdbBinaryBlobRecord {
    pub sha256: String,
    pub bytes: Vec<u8>,
    pub byte_len: usize,
    pub timestamp_ms: f64,
}

impl IdbBinaryBlobRecord {
    /// Creates a new [`IdbBinaryBlobRecord`].
    #[must_use]
    pub fn new(sha256: impl Into<String>, bytes: Vec<u8>, timestamp_ms: f64) -> Self {
        let byte_len = bytes.len();
        Self {
            sha256: sha256.into(),
            bytes,
            byte_len,
            timestamp_ms,
        }
    }
}

/// Record stored in the `IndexedDB` `projects` or `snapshots` object store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdbRecord {
    pub key: String,
    pub rev: u64,
    pub data: Vec<u8>,
    pub timestamp_ms: f64,
}

impl IdbRecord {
    /// Creates a new `IdbRecord`.
    #[must_use]
    pub fn new(key: impl Into<String>, rev: u64, data: Vec<u8>, timestamp_ms: f64) -> Self {
        Self {
            key: key.into(),
            rev,
            data,
            timestamp_ms,
        }
    }
}

fn default_key_prefix() -> String {
    String::from("project:default_project")
}

/// In-memory projection of an `IndexedDB` object store with session-scoped key prefixing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdbStore {
    #[serde(default = "default_key_prefix")]
    key_prefix: String,
    records: Vec<IdbRecord>,
    /// Dedicated binary `blobs` object store keyed by `sha256` (skipped in JSON snapshots to
    /// eliminate monolithic hex/JSON bloat, `M39.4`).
    #[serde(skip)]
    blobs: BTreeMap<String, IdbBinaryBlobRecord>,
}

impl Default for IdbStore {
    fn default() -> Self {
        Self::new()
    }
}

impl IdbStore {
    /// Creates a new empty `IdbStore` scoped to `"default_project"`.
    #[must_use]
    pub fn new() -> Self {
        Self::for_project("default_project")
    }

    /// Creates a new empty `IdbStore` scoped to `project_id`.
    #[must_use]
    pub fn for_project(project_id: &str) -> Self {
        let normalized = normalize_project_id(project_id);
        Self {
            key_prefix: format!("project:{normalized}"),
            records: Vec::new(),
            blobs: BTreeMap::new(),
        }
    }

    /// Returns the active key prefix (`"project:<project_id>"`).
    #[must_use]
    pub fn key_prefix(&self) -> &str {
        &self.key_prefix
    }

    /// Updates the active key prefix for `project_id`.
    pub fn set_project_id(&mut self, project_id: &str) {
        let normalized = normalize_project_id(project_id);
        self.key_prefix = format!("project:{normalized}");
    }

    /// Formats a session-scoped key under the active `key_prefix`.
    #[must_use]
    pub fn scoped_key(&self, suffix: &str) -> String {
        if suffix.is_empty() {
            self.key_prefix.clone()
        } else {
            format!("{}:{suffix}", self.key_prefix)
        }
    }

    /// Stores a snapshot record under the active session's scoped `"snapshot"` key.
    pub fn put_project_snapshot(&mut self, rev: u64, data: Vec<u8>, timestamp_ms: f64) {
        let key = self.scoped_key("snapshot");
        self.put(IdbRecord::new(key, rev, data, timestamp_ms));
    }

    /// Retrieves the snapshot record for the active session's scoped `"snapshot"` key.
    #[must_use]
    pub fn get_project_snapshot(&self) -> Option<&IdbRecord> {
        let key = self.scoped_key("snapshot");
        self.get(&key)
    }

    /// Stores a record by key.
    pub fn put(&mut self, record: IdbRecord) {
        match self.records.binary_search_by(|r| r.key.cmp(&record.key)) {
            Ok(idx) => self.records[idx] = record,
            Err(idx) => self.records.insert(idx, record),
        }
    }

    /// Retrieves a record by key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&IdbRecord> {
        match self.records.binary_search_by(|r| r.key.as_str().cmp(key)) {
            Ok(idx) => Some(&self.records[idx]),
            Err(_missing_idx) => None,
        }
    }

    /// Removes a record by key.
    pub fn delete(&mut self, key: &str) -> Option<IdbRecord> {
        match self.records.binary_search_by(|r| r.key.as_str().cmp(key)) {
            Ok(idx) => Some(self.records.remove(idx)),
            Err(_missing_idx) => None,
        }
    }

    /// Number of records stored.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.records.len()
    }

    /// True if store has no records.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Stores a standalone binary blob in the `blobs` object store keyed by `sha256` (`M39.4`).
    ///
    /// # Errors
    /// Returns an error if `sha256` is not a valid 64-character hex string or `bytes` is empty.
    pub fn put_binary_blob(
        &mut self,
        sha256: &str,
        bytes: Vec<u8>,
        timestamp_ms: f64,
    ) -> Result<(), String> {
        let key = normalize_sha256_hex(sha256)?;
        if bytes.is_empty() {
            return Err(String::from("IndexedDB binary blob cannot be empty"));
        }
        self.blobs.insert(
            key.clone(),
            IdbBinaryBlobRecord::new(key, bytes, timestamp_ms),
        );
        Ok(())
    }

    /// Retrieves a standalone binary blob from the `blobs` object store by `sha256` (`M39.4`).
    #[must_use]
    pub fn get_binary_blob(&self, sha256: &str) -> Option<&IdbBinaryBlobRecord> {
        match normalize_sha256_hex(sha256) {
            Ok(key) => self.blobs.get(&key),
            Err(err) => {
                tracing::debug!("IdbStore::get_binary_blob invalid hash: {err}");
                None
            }
        }
    }

    /// Returns `true` when `sha256` is present in the `blobs` object store (`M39.4`).
    #[must_use]
    pub fn has_binary_blob(&self, sha256: &str) -> bool {
        self.get_binary_blob(sha256).is_some()
    }

    /// Removes a standalone binary blob from the `blobs` object store by `sha256` (`M39.4`).
    pub fn delete_binary_blob(&mut self, sha256: &str) -> Option<IdbBinaryBlobRecord> {
        match normalize_sha256_hex(sha256) {
            Ok(key) => self.blobs.remove(&key),
            Err(err) => {
                tracing::debug!("IdbStore::delete_binary_blob invalid hash: {err}");
                None
            }
        }
    }

    /// Number of standalone binary blobs stored (`M39.4`).
    #[must_use]
    pub fn blob_count(&self) -> usize {
        self.blobs.keys().len()
    }

    /// Serializes the entire store to a JSON string.
    ///
    /// # Errors
    /// Returns an error if serialization fails.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Deserializes an `IdbStore` from a JSON string.
    ///
    /// # Errors
    /// Returns an error if deserialization fails.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}
