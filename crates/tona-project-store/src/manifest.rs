//! Project manifest, sync cursor, and recovery reporting.

use std::{fs, path::Path, time::SystemTime};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::ids::Rev;

use crate::{atomic::atomic_write_durable, error::StoreError};

/// Canonical format version for project manifests.
pub const CURRENT_FORMAT_VERSION: u32 = 1;

/// Project manifest persisted at `project.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectManifest {
    /// Unique project identifier (UUID or stable slug).
    pub id: String,
    /// Human-readable title of the project.
    pub title: String,
    /// Project format schema version.
    pub format_version: u32,
    /// Creation timestamp in milliseconds since Unix epoch.
    pub created_at_ms: u64,
    /// Last update timestamp in milliseconds since Unix epoch.
    pub updated_at_ms: u64,
    /// Optional remote collaboration server endpoint URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_url: Option<String>,
    /// Optional remote session hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_hash: Option<String>,
}

impl ProjectManifest {
    /// Creates a new [`ProjectManifest`] with current timestamps and default format version.
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |dur| dur.as_millis() as u64);

        Self {
            id: id.into(),
            title: title.into(),
            format_version: CURRENT_FORMAT_VERSION,
            created_at_ms: now,
            updated_at_ms: now,
            server_url: None,
            session_hash: None,
        }
    }

    /// Atomically persists this manifest to disk at `path`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or write fails.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), StoreError> {
        let json_bytes = serde_json::to_vec_pretty(self)?;
        atomic_write_durable(path, &json_bytes)
    }

    /// Loads and parses a manifest from disk.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the file cannot be read or JSON parsing fails.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path_ref = path.as_ref();
        let bytes = fs::read(path_ref)?;
        let manifest = serde_json::from_slice::<Self>(&bytes).map_err(|err| {
            StoreError::CorruptManifest(format!(
                "Failed to parse manifest at {}: {err}",
                path_ref.display()
            ))
        })?;
        Ok(manifest)
    }

    /// Touches the updated timestamp and persists to disk.
    ///
    /// # Errors
    /// Returns [`StoreError`] if write fails.
    pub fn touch_and_save(&mut self, path: impl AsRef<Path>) -> Result<(), StoreError> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |dur| dur.as_millis() as u64);
        self.updated_at_ms = now;
        self.save(path)
    }
}

/// Sync cursor state persisted at `sync.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SyncCursor {
    /// Highest revision confirmed / acknowledged by the remote server.
    pub server_rev_acked: u64,
    /// Highest client sequence acknowledged by the remote server.
    pub last_client_seq_acked: u64,
}

impl SyncCursor {
    /// Creates a new [`SyncCursor`].
    #[must_use]
    pub const fn new(server_rev_acked: u64, last_client_seq_acked: u64) -> Self {
        Self {
            server_rev_acked,
            last_client_seq_acked,
        }
    }

    /// Atomically saves the sync cursor to disk at `path`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or write fails.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), StoreError> {
        let json_bytes = serde_json::to_vec_pretty(self)?;
        atomic_write_durable(path, &json_bytes)
    }

    /// Loads the sync cursor from disk.
    ///
    /// # Errors
    /// Returns [`StoreError`] if reading or parsing fails.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let bytes = fs::read(path)?;
        let cursor = serde_json::from_slice::<Self>(&bytes)?;
        Ok(cursor)
    }
}

/// Comprehensive report generated during store opening and recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryReport {
    /// Revision of the snapshot loaded, or `None` if starting from cold state.
    pub snapshot_rev: Option<Rev>,
    /// Number of operations replayed from the WAL.
    pub replayed_records_count: usize,
    /// Final state revision reached after snapshot + replay.
    pub final_rev: Rev,
    /// Whether any torn tail or corrupt frames were detected and truncated.
    pub torn_tail_detected: bool,
    /// Number of corrupt bytes moved to quarantine.
    pub quarantined_bytes: usize,
    /// Quarantine explanation reason if corruption was detected.
    pub quarantine_reason: Option<String>,
}

impl RecoveryReport {
    /// Returns true if recovery succeeded cleanly without finding any torn frames.
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        !self.torn_tail_detected
    }
}
