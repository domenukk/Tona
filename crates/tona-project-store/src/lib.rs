//! `tona_project_store`: CRC32-framed WAL, atomic snapshots, and crash recovery.
//!
//! Implements local-first persistent project storage for Tona:
//! - Append-only Write-Ahead Log (`WAL`) framed as `[magic: *b"VWAL", version: u16, length: u32, crc32: u32, payload: Postcard<OpLogRecord>]`.
//! - Durable atomic writes (`<name>.tmp.<pid>.<seq>` -> `sync_all` -> `rename` -> parent `sync_all`).
//! - Compacted snapshots (`snapshots/<rev>.snap`, `snapshots/CURRENT`, keeping last 3).
//! - Clean recovery on startup with torn-tail detection, truncation, and quarantining to `quarantine/`.
//! - Content-Addressed Storage (`CAS`) for WAV sample blobs (`.tona/samples/sha256/<xx>/<hash>.wav`).
//! - UI Viewport state persistence (`.tona/ui/session.json`) with atomic replace and parse fallback.
//! - AI Co-Producer chat journaling (`.tona/agent/threads.jsonl`) with corruption-resilient parsing.

pub mod atomic;
pub mod cas;
pub mod error;
pub mod fs_store;
pub mod manifest;
pub mod session_store;
pub mod snapshot;
pub mod wal;

pub use atomic::atomic_write_durable;
pub use cas::{CasInsertResult, CasStore, SAMPLES_CAS_RELATIVE_PATH, compute_sha256_hex};
pub use error::StoreError;
pub use fs_store::{FsProjectStore, ProjectStore};
pub use manifest::{CURRENT_FORMAT_VERSION, ProjectManifest, RecoveryReport, SyncCursor};
pub use session_store::{
    AgentThreadFsStore, UI_SESSION_RELATIVE_PATH, UiSessionState, UiSessionStore, session_file_path,
};
pub use snapshot::{
    MAX_SNAPSHOTS_KEPT, SNAPSHOT_HEADER_SIZE, SNAPSHOT_MAGIC, SNAPSHOT_VERSION_1,
    load_newest_snapshot, read_snapshot_file, save_snapshot,
};
// Re-export core user_undo and agent_threads for convenient downstream usage
pub use tona_studio_core::{agent_threads, user_undo};
pub use wal::{
    OpLogRecord, WAL_HEADER_SIZE, WAL_MAGIC, WAL_VERSION_1, WalLog, WalRecoveryResult,
    parse_wal_frames, recover_wal_file,
};

/// Canonical native filesystem project store type alias (`MC.5`).
pub type NativeFsStore = FsProjectStore;

/// Alias for [`FsProjectStore`] used by native worker persistence.
pub type PersistenceStore = FsProjectStore;

/// Alias for [`UiSessionStore`] used by native worker UI session persistence (`MC.10`).
pub type SessionStore = UiSessionStore;

/// Alias for [`WalLog`] reader/writer handle.
pub type WalReader = WalLog;
