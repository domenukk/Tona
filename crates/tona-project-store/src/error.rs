//! Error types for the project persistence store.

use std::{fmt, io, path::PathBuf};

/// Comprehensive errors that can occur during storage and recovery operations.
#[derive(Debug)]
pub enum StoreError {
    /// Standard I/O error.
    Io(io::Error),
    /// JSON serialization or deserialization error.
    Serialization(serde_json::Error),
    /// Postcard binary decoding or encoding error.
    Postcard(postcard::Error),
    /// Frame magic mismatch.
    InvalidMagic {
        /// Expected magic bytes.
        expected: [u8; 4],
        /// Found magic bytes.
        found: [u8; 4],
    },
    /// Unsupported WAL or snapshot format version.
    UnsupportedVersion {
        /// Expected version.
        expected: u16,
        /// Found version.
        found: u16,
    },
    /// Checksum verification failure.
    CrcMismatch {
        /// Header CRC32 checksum.
        expected: u32,
        /// Computed CRC32 checksum.
        computed: u32,
    },
    /// Frame corruption or torn frame detected.
    TornFrame {
        /// Byte offset in the file where torn frame was found.
        offset: u64,
        /// Description of the corruption.
        reason: String,
    },
    /// Failed to acquire filesystem lock.
    LockFailed(String),
    /// State snapshot corruption.
    CorruptSnapshot(String),
    /// Manifest parsing or validation error.
    CorruptManifest(String),
    /// Specified project path was not found.
    ProjectNotFound(PathBuf),
    /// Path operation failed or was invalid.
    InvalidPath(PathBuf),
    /// Replay intent reject.
    IntentRejected {
        /// Reject code.
        code: u32,
        /// Reject reason.
        reason: String,
    },
    /// Other store error with a message.
    Other(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Serialization(err) => write!(f, "JSON serialization error: {err}"),
            Self::Postcard(err) => write!(f, "Postcard binary codec error: {err}"),
            Self::InvalidMagic { expected, found } => {
                write!(
                    f,
                    "Invalid magic bytes: expected {expected:?}, found {found:?}"
                )
            }
            Self::UnsupportedVersion { expected, found } => {
                write!(f, "Unsupported version: expected {expected}, found {found}")
            }
            Self::CrcMismatch { expected, computed } => {
                write!(
                    f,
                    "CRC32 mismatch: expected {expected:#x}, computed {computed:#x}"
                )
            }
            Self::TornFrame { offset, reason } => {
                write!(f, "Torn frame detected at offset {offset}: {reason}")
            }
            Self::LockFailed(msg) => write!(f, "Lock error: {msg}"),
            Self::CorruptSnapshot(msg) => write!(f, "Corrupt snapshot: {msg}"),
            Self::CorruptManifest(msg) => write!(f, "Corrupt manifest: {msg}"),
            Self::ProjectNotFound(path) => {
                write!(f, "Project not found at path: {}", path.display())
            }
            Self::InvalidPath(path) => write!(f, "Invalid path: {}", path.display()),
            Self::IntentRejected { code, reason } => {
                write!(f, "Intent replay rejected ({code}): {reason}")
            }
            Self::Other(msg) => write!(f, "Store error: {msg}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Serialization(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(err: serde_json::Error) -> Self {
        Self::Serialization(err)
    }
}

impl From<postcard::Error> for StoreError {
    fn from(err: postcard::Error) -> Self {
        Self::Postcard(err)
    }
}

impl From<tona_studio_core::Reject> for StoreError {
    fn from(reject: tona_studio_core::Reject) -> Self {
        Self::IntentRejected {
            code: reject.code,
            reason: reject.reason,
        }
    }
}
