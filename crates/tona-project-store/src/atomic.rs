//! Atomic and durable filesystem write operations.

#[cfg(unix)]
use std::fs::File;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::error::StoreError;

static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Durably writes data to `target_path` using an atomic replace strategy.
///
/// Flow:
/// 1. Ensures parent directory exists.
/// 2. Writes data to `<name>.tmp.<pid>.<seq>`.
/// 3. Flushes and syncs data and metadata via `sync_all()`.
/// 4. Atomically renames the temporary file over `target_path`.
/// 5. Durably syncs the parent directory entry.
///
/// # Errors
/// Returns [`StoreError`] if any I/O operation fails.
pub fn atomic_write_durable(target_path: impl AsRef<Path>, data: &[u8]) -> Result<(), StoreError> {
    let target = target_path.as_ref();
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| StoreError::InvalidPath(target.to_path_buf()))?;

    let pid = std::process::id();
    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("{file_name}.tmp.{pid}.{seq}");
    let tmp_path = parent.join(&tmp_name);

    let write_result = (|| -> Result<(), StoreError> {
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;

            file.write_all(data)?;
            file.sync_all()?;
        }

        fs::rename(&tmp_path, target)?;

        #[cfg(unix)]
        {
            match File::open(parent) {
                Ok(dir) => {
                    if let Err(err) = dir.sync_all() {
                        tracing::warn!(
                            ?err,
                            parent = %parent.display(),
                            "Parent directory sync_all failed"
                        );
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        parent = %parent.display(),
                        "Failed to open parent directory for sync"
                    );
                }
            }
        }

        Ok(())
    })();

    if let Err(err) = write_result {
        if let Err(cleanup_err) = fs::remove_file(&tmp_path) {
            tracing::debug!(
                ?cleanup_err,
                path = %tmp_path.display(),
                "Failed to remove temporary file after write failure"
            );
        }
        return Err(err);
    }

    Ok(())
}
