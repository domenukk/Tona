//! Compacted state snapshot management.
//!
//! Maintains `<rev>.snap` files and `snapshots/CURRENT` pointing at the newest valid snapshot.
//! Automatically prunes older snapshots to keep the last 3 valid snapshots.
//!
//! # Examples
//!
//! ```rust
//! use tona_project_store::{load_newest_snapshot, save_snapshot};
//! use tona_studio_core::StudioState;
//! use tona_studio_protocol::ids::Rev;
//!
//! let dir = tempfile::tempdir()?;
//! let state = StudioState::new();
//! save_snapshot(dir.path(), Rev(1), &state)?;
//! let loaded = load_newest_snapshot(dir.path())?;
//! assert_eq!(loaded, Some((Rev(1), state)));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
};

use tona_studio_core::StudioState;
use tona_studio_protocol::ids::Rev;

use crate::{atomic::atomic_write_durable, error::StoreError};

/// Magic identifier for snapshot files (`b"VSNP"`).
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"VSNP";

/// Format version 1 for snapshot files.
pub const SNAPSHOT_VERSION_1: u16 = 1;

/// Fixed header length for snapshot files:
/// - magic: 4 bytes
/// - version: 2 bytes
/// - rev: 8 bytes
/// - length: 4 bytes
/// - crc32: 4 bytes
pub const SNAPSHOT_HEADER_SIZE: usize = 22;

/// Number of recent snapshots kept on disk.
pub const MAX_SNAPSHOTS_KEPT: usize = 3;

/// Encodes and atomically writes a snapshot to `snapshots/<rev>.snap`,
/// updates `snapshots/CURRENT`, and prunes older snapshots keeping the last 3.
///
/// # Errors
/// Returns [`StoreError`] if encoding or atomic write fails.
pub fn save_snapshot(
    snapshots_dir: impl AsRef<Path>,
    rev: Rev,
    state: &StudioState,
) -> Result<PathBuf, StoreError> {
    let dir = snapshots_dir.as_ref();
    fs::create_dir_all(dir)?;

    let payload = postcard::to_allocvec(state)?;
    let payload_len = u32::try_from(payload.len())
        .map_err(|err| StoreError::Other(format!("Snapshot payload exceeds u32 limit: {err}")))?;

    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&payload);
    let crc = hasher.finalize();

    let mut frame = Vec::with_capacity(SNAPSHOT_HEADER_SIZE + payload.len());
    frame.extend_from_slice(&SNAPSHOT_MAGIC);
    frame.extend_from_slice(&SNAPSHOT_VERSION_1.to_le_bytes());
    frame.extend_from_slice(&rev.0.to_le_bytes());
    frame.extend_from_slice(&payload_len.to_le_bytes());
    frame.extend_from_slice(&crc.to_le_bytes());
    frame.extend_from_slice(&payload);

    let snap_filename = format!("{:020}.snap", rev.0);
    let snap_path = dir.join(&snap_filename);

    atomic_write_durable(&snap_path, &frame)?;

    let current_path = dir.join("CURRENT");
    let current_content = format!("{snap_filename}\n");
    atomic_write_durable(&current_path, current_content.as_bytes())?;

    prune_snapshots(dir, MAX_SNAPSHOTS_KEPT)?;

    Ok(snap_path)
}

/// Reads and decodes a specific snapshot file.
///
/// # Errors
/// Returns [`StoreError`] if file cannot be read, header is invalid, checksum fails,
/// or postcard decoding fails.
pub fn read_snapshot_file(snap_path: &Path) -> Result<(Rev, StudioState), StoreError> {
    let data = fs::read(snap_path)?;
    if data.len() < SNAPSHOT_HEADER_SIZE {
        return Err(StoreError::CorruptSnapshot(format!(
            "Snapshot file {} is shorter than header size",
            snap_path.display()
        )));
    }

    let magic: [u8; 4] = [data[0], data[1], data[2], data[3]];
    if magic != SNAPSHOT_MAGIC {
        return Err(StoreError::InvalidMagic {
            expected: SNAPSHOT_MAGIC,
            found: magic,
        });
    }

    let version = u16::from_le_bytes([data[4], data[5]]);
    if version != SNAPSHOT_VERSION_1 {
        return Err(StoreError::UnsupportedVersion {
            expected: SNAPSHOT_VERSION_1,
            found: version,
        });
    }

    let rev = Rev(u64::from_le_bytes([
        data[6], data[7], data[8], data[9], data[10], data[11], data[12], data[13],
    ]));

    let payload_len = u32::from_le_bytes([data[14], data[15], data[16], data[17]]) as usize;
    let expected_crc = u32::from_le_bytes([data[18], data[19], data[20], data[21]]);

    let total_required = SNAPSHOT_HEADER_SIZE + payload_len;
    if data.len() < total_required {
        return Err(StoreError::CorruptSnapshot(format!(
            "Snapshot file {} payload truncated: expected {payload_len} bytes",
            snap_path.display()
        )));
    }

    let payload = &data[SNAPSHOT_HEADER_SIZE..total_required];
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(payload);
    let computed_crc = hasher.finalize();

    if computed_crc != expected_crc {
        return Err(StoreError::CrcMismatch {
            expected: expected_crc,
            computed: computed_crc,
        });
    }

    let state = postcard::from_bytes::<StudioState>(payload)?;
    Ok((rev, state))
}

/// Loads the newest valid snapshot from `snapshots_dir`.
///
/// Tries reading `snapshots/CURRENT` first. If missing or corrupted, scans all `*.snap`
/// files sorted descending by revision and returns the newest valid snapshot.
///
/// # Errors
/// Returns [`StoreError`] if directory traversal fails.
pub fn load_newest_snapshot(
    snapshots_dir: impl AsRef<Path>,
) -> Result<Option<(Rev, StudioState)>, StoreError> {
    let dir = snapshots_dir.as_ref();
    if !dir.exists() {
        return Ok(None);
    }

    let current_path = dir.join("CURRENT");
    match fs::read_to_string(&current_path) {
        Ok(content) => {
            let filename = content.trim();
            if !filename.is_empty() {
                let target = dir.join(filename);
                match read_snapshot_file(&target) {
                    Ok(res) => return Ok(Some(res)),
                    Err(err) => {
                        tracing::warn!(
                            ?err,
                            target = %target.display(),
                            "Failed to load snapshot referenced by CURRENT, falling back to directory scan"
                        );
                    }
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(
                ?err,
                path = %current_path.display(),
                "Failed to read CURRENT snapshot pointer, falling back to directory scan"
            );
        }
    }

    // Fallback: scan directory for all valid snapshots.
    let mut snapshots = list_snapshot_files(dir)?;
    snapshots.sort_by_key(|a| std::cmp::Reverse(a.0)); // descending by revision

    for (_rev, path) in snapshots {
        match read_snapshot_file(&path) {
            Ok((rev, state)) => {
                // Heal CURRENT pointer.
                if let Some(filename) = path.file_name().and_then(|n| n.to_str()) {
                    let current_content = format!("{filename}\n");
                    if let Err(err) =
                        atomic_write_durable(&current_path, current_content.as_bytes())
                    {
                        tracing::warn!(
                            ?err,
                            "Failed to update CURRENT snapshot pointer during heal"
                        );
                    }
                }
                return Ok(Some((rev, state)));
            }
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %path.display(),
                    "Skipping corrupt snapshot during recovery fallback"
                );
            }
        }
    }

    Ok(None)
}

/// Lists all `*.snap` files in `snapshots_dir` with parsed revisions.
fn list_snapshot_files(dir: &Path) -> Result<Vec<(u64, PathBuf)>, StoreError> {
    let mut results = Vec::new();
    let entries = fs::read_dir(dir)?;

    for entry_res in entries {
        let entry = entry_res?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = filename.strip_suffix(".snap") else {
            continue;
        };
        match stem.parse::<u64>() {
            Ok(rev_num) => results.push((rev_num, path)),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %path.display(),
                    "Ignoring non-numeric .snap file in snapshots directory"
                );
            }
        }
    }

    Ok(results)
}

/// Prunes older snapshot files, keeping only the newest `keep_count` snapshots.
fn prune_snapshots(dir: &Path, keep_count: usize) -> Result<(), StoreError> {
    let mut snapshots = list_snapshot_files(dir)?;
    snapshots.sort_by_key(|a| std::cmp::Reverse(a.0)); // descending by revision

    if snapshots.len() > keep_count {
        for (_rev, path) in snapshots.into_iter().skip(keep_count) {
            if let Err(err) = fs::remove_file(&path) {
                tracing::warn!(
                    ?err,
                    path = %path.display(),
                    "Failed to delete pruned snapshot file"
                );
            }
        }
    }

    Ok(())
}
