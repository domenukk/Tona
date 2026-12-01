//! Filesystem-backed project store implementing the [`ProjectStore`] trait.

use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[cfg(not(target_arch = "wasm32"))]
use fs2::FileExt;
use tona_studio_core::{StudioCore, StudioState, intents::reduce_intent};
use tona_studio_protocol::{ids::Rev, intent::StudioIntent};

use crate::{
    atomic::atomic_write_durable,
    error::StoreError,
    manifest::{ProjectManifest, RecoveryReport, SyncCursor},
    snapshot::{load_newest_snapshot, save_snapshot},
    wal::{OpLogRecord, WalLog, recover_wal_file},
};

#[cfg(not(target_arch = "wasm32"))]
fn try_lock_project_file(lock_file: &File, lock_path: &Path) -> Result<(), StoreError> {
    lock_file.try_lock_exclusive().map_err(|err| {
        StoreError::LockFailed(format!(
            "Failed to lock project at {}: {err}",
            lock_path.display()
        ))
    })
}

#[cfg(target_arch = "wasm32")]
fn try_lock_project_file(lock_file: &File, lock_path: &Path) -> Result<(), StoreError> {
    lock_file.sync_data().map_err(|err| {
        StoreError::LockFailed(format!(
            "Failed to sync project lock at {}: {err}",
            lock_path.display()
        ))
    })
}

/// Trait defining storage operations for a Tona project directory.
pub trait ProjectStore: Send + Sync {
    /// Absolute path to the project root directory.
    fn root(&self) -> &Path;

    /// Manifest metadata for this project.
    fn manifest(&self) -> &ProjectManifest;

    /// Current synchronization cursor with the remote server.
    fn sync_cursor(&self) -> SyncCursor;

    /// Durably persists an updated sync cursor.
    ///
    /// # Errors
    /// Returns [`StoreError`] if saving fails.
    fn save_sync_cursor(&mut self, cursor: SyncCursor) -> Result<(), StoreError>;

    /// Appends a raw operation record to the log.
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or write fails.
    fn append_op(&mut self, record: &OpLogRecord) -> Result<u64, StoreError>;

    /// Commits a high-level [`StudioIntent`], validates and applies it against state,
    /// writes it to the WAL with `sync_data()`, updates workspace text mirrors,
    /// and returns the committed record.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the intent is rejected or durability write fails.
    fn commit_intent(&mut self, intent: StudioIntent) -> Result<OpLogRecord, StoreError>;

    /// Reads all valid operation records from the WAL log segments.
    ///
    /// # Errors
    /// Returns [`StoreError`] if reading fails.
    fn read_op_log(&self) -> Result<Vec<OpLogRecord>, StoreError>;

    /// Takes a state snapshot, writes it durably to `snapshots/<rev>.snap`, updates
    /// `snapshots/CURRENT`, and prunes older snapshots keeping the last 3.
    ///
    /// # Errors
    /// Returns [`StoreError`] if snapshot persistence fails.
    fn save_snapshot(&mut self) -> Result<PathBuf, StoreError>;

    /// Loads the newest valid state snapshot from disk.
    ///
    /// # Errors
    /// Returns [`StoreError`] if reading fails.
    fn load_snapshot(&self) -> Result<Option<(Rev, StudioState)>, StoreError>;

    /// Atomically updates text mirror files in `workspace/`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if writing text mirrors fails.
    fn update_workspace_mirrors(&mut self) -> Result<(), StoreError>;

    /// Replays snapshots and WAL logs to recover state.
    ///
    /// # Errors
    /// Returns [`StoreError`] if recovery fails.
    fn recover(&mut self) -> Result<RecoveryReport, StoreError>;

    /// Reference to the active in-memory studio state.
    fn state(&self) -> &StudioState;

    /// Mutable reference to the active in-memory studio state.
    fn state_mut(&mut self) -> &mut StudioState;

    /// Reference to the underlying [`StudioCore`] engine.
    fn core(&self) -> &StudioCore;

    /// Mutable reference to the underlying [`StudioCore`] engine.
    fn core_mut(&mut self) -> &mut StudioCore;
}

/// Filesystem-backed project store managing durable project directory state.
#[derive(Debug)]
pub struct FsProjectStore {
    root: PathBuf,
    manifest: ProjectManifest,
    sync_cursor: SyncCursor,
    core: StudioCore,
    wal: WalLog,
    _lock_file: File,
}

impl FsProjectStore {
    /// Creates and initializes a new project store in `root`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if directories cannot be created or files cannot be locked/written.
    pub fn create(
        root: impl AsRef<Path>,
        id: impl Into<String>,
        title: impl Into<String>,
    ) -> Result<Self, StoreError> {
        let root_path = root.as_ref().to_path_buf();
        fs::create_dir_all(&root_path)?;

        let lock_path = root_path.join("LOCK");
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;

        try_lock_project_file(&lock_file, &lock_path)?;

        let workspace_dir = root_path.join("workspace");
        let tracks_dir = workspace_dir.join("tracks");
        let log_dir = root_path.join("log");
        let snapshots_dir = root_path.join("snapshots");
        let quarantine_dir = root_path.join("quarantine");

        fs::create_dir_all(&workspace_dir)?;
        fs::create_dir_all(&tracks_dir)?;
        fs::create_dir_all(&log_dir)?;
        fs::create_dir_all(&snapshots_dir)?;
        fs::create_dir_all(&quarantine_dir)?;

        let manifest = ProjectManifest::new(id, title);
        manifest.save(root_path.join("project.json"))?;

        let sync_cursor = SyncCursor::default();
        sync_cursor.save(root_path.join("sync.json"))?;

        let core = StudioCore::new();
        let main_vs_path = workspace_dir.join("main.tona");
        atomic_write_durable(&main_vs_path, core.state().code_text.as_bytes())?;

        let segment_path = log_dir.join("00000000000000000001.oplog");
        let wal = WalLog::open_or_create(&segment_path)?;

        let mut store = Self {
            root: root_path,
            manifest,
            sync_cursor,
            core,
            wal,
            _lock_file: lock_file,
        };

        store.update_workspace_mirrors()?;
        Ok(store)
    }

    /// Opens an existing project store at `root`, executing full recovery.
    ///
    /// Recovery:
    /// 1. Takes exclusive filesystem lock on `LOCK`.
    /// 2. Reads `project.json` manifest.
    /// 3. Loads newest valid snapshot from `snapshots/`.
    /// 4. Replays all WAL records where `rev > snapshot.rev`.
    /// 5. Cleanly truncates any torn tail frame into `quarantine/` with a `.reason` file.
    /// 6. Generates and returns a [`RecoveryReport`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the project does not exist, lock fails, or recovery encounters an unrecoverable error.
    pub fn open(root: impl AsRef<Path>) -> Result<(Self, RecoveryReport), StoreError> {
        let root_path = root.as_ref().to_path_buf();
        if !root_path.exists() || !root_path.join("project.json").exists() {
            return Err(StoreError::ProjectNotFound(root_path));
        }

        let lock_path = root_path.join("LOCK");
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;

        try_lock_project_file(&lock_file, &lock_path)?;

        let (manifest, sync_cursor, core, wal, report) = Self::recover_from_root(&root_path)?;

        let mut store = Self {
            root: root_path,
            manifest,
            sync_cursor,
            core,
            wal,
            _lock_file: lock_file,
        };

        store.update_workspace_mirrors()?;

        Ok((store, report))
    }

    fn recover_from_root(
        root_path: &Path,
    ) -> Result<
        (
            ProjectManifest,
            SyncCursor,
            StudioCore,
            WalLog,
            RecoveryReport,
        ),
        StoreError,
    > {
        let workspace_dir = root_path.join("workspace");
        let tracks_dir = workspace_dir.join("tracks");
        let log_dir = root_path.join("log");
        let snapshots_dir = root_path.join("snapshots");
        let quarantine_dir = root_path.join("quarantine");

        fs::create_dir_all(&workspace_dir)?;
        fs::create_dir_all(&tracks_dir)?;
        fs::create_dir_all(&log_dir)?;
        fs::create_dir_all(&snapshots_dir)?;
        fs::create_dir_all(&quarantine_dir)?;

        let manifest = ProjectManifest::load(root_path.join("project.json"))?;

        let sync_cursor_path = root_path.join("sync.json");
        let sync_cursor = if sync_cursor_path.exists() {
            match SyncCursor::load(&sync_cursor_path) {
                Ok(cursor) => cursor,
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        path = %sync_cursor_path.display(),
                        "Failed to load sync.json cursor; resetting to default"
                    );
                    SyncCursor::default()
                }
            }
        } else {
            SyncCursor::default()
        };

        // 1. Load newest valid snapshot.
        let maybe_snap = load_newest_snapshot(&snapshots_dir)?;
        let (snap_rev, base_state) = match maybe_snap {
            Some((r, s)) => (Some(r), s),
            None => (None, StudioState::new()),
        };

        // 2. Discover all WAL segment files.
        let mut segments = list_oplog_segments(&log_dir)?;
        if segments.is_empty() {
            let default_segment = log_dir.join("00000000000000000001.oplog");
            WalLog::open_or_create(&default_segment)?;
            segments.push(default_segment);
        }

        let mut torn_tail_detected = false;
        let mut total_quarantined_bytes: usize = 0;
        let mut quarantine_reason: Option<String> = None;
        let mut all_records: Vec<OpLogRecord> = Vec::new();

        for seg_path in &segments {
            let recovery = recover_wal_file(seg_path, &quarantine_dir)?;
            if recovery.torn_tail_detected {
                torn_tail_detected = true;
                total_quarantined_bytes += recovery.quarantined_bytes;
                if quarantine_reason.is_none() {
                    quarantine_reason = recovery.reason;
                }
            }
            all_records.extend(recovery.records);
        }

        // 3. Replay operations newer than the snapshot revision.
        let min_rev = snap_rev.map_or(0, |r| r.0);
        let mut core = StudioCore::with_state(base_state);
        let mut replayed_records_count: usize = 0;

        for record in all_records {
            if record.rev.0 > min_rev {
                reduce_intent(core.state_mut(), record.intent)?;
                core.state_mut().revision = record.rev;
                if record.op_id.0 >= core.state().op_seq {
                    core.state_mut().op_seq = record.op_id.0 + 1;
                }
                replayed_records_count += 1;
            }
        }

        // Prepare active WAL segment for writing.
        let active_segment_path = segments
            .last()
            .cloned()
            .unwrap_or_else(|| log_dir.join("00000000000000000001.oplog"));
        let wal = WalLog::open_or_create(&active_segment_path)?;

        let report = RecoveryReport {
            snapshot_rev: snap_rev,
            replayed_records_count,
            final_rev: core.state().revision,
            torn_tail_detected,
            quarantined_bytes: total_quarantined_bytes,
            quarantine_reason,
        };

        Ok((manifest, sync_cursor, core, wal, report))
    }

    /// Opens an existing project or creates a new one if it does not yet exist.
    ///
    /// # Errors
    /// Returns [`StoreError`] if creation or opening fails.
    pub fn open_or_create(
        root: impl AsRef<Path>,
        id: impl Into<String>,
        title: impl Into<String>,
    ) -> Result<(Self, Option<RecoveryReport>), StoreError> {
        let root_ref = root.as_ref();
        if root_ref.join("project.json").exists() {
            let (store, report) = Self::open(root_ref)?;
            Ok((store, Some(report)))
        } else {
            let store = Self::create(root_ref, id, title)?;
            Ok((store, None))
        }
    }
}

impl ProjectStore for FsProjectStore {
    fn root(&self) -> &Path {
        &self.root
    }

    fn manifest(&self) -> &ProjectManifest {
        &self.manifest
    }

    fn sync_cursor(&self) -> SyncCursor {
        self.sync_cursor
    }

    fn save_sync_cursor(&mut self, cursor: SyncCursor) -> Result<(), StoreError> {
        self.sync_cursor = cursor;
        self.sync_cursor.save(self.root.join("sync.json"))
    }

    fn append_op(&mut self, record: &OpLogRecord) -> Result<u64, StoreError> {
        self.wal.append(record)
    }

    fn commit_intent(&mut self, intent: StudioIntent) -> Result<OpLogRecord, StoreError> {
        let delta = self.core.apply_intent(intent.clone())?;
        let op_id = delta
            .op_id
            .unwrap_or_else(|| self.core.state_mut().next_op_id());
        let rev = self.core.state().revision;

        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |dur| dur.as_millis() as u64);

        let record = OpLogRecord::new(op_id, rev, None, intent, delta.patch, now);
        self.wal.append(&record)?;
        self.update_workspace_mirrors()?;
        self.manifest
            .touch_and_save(self.root.join("project.json"))?;

        Ok(record)
    }

    fn read_op_log(&self) -> Result<Vec<OpLogRecord>, StoreError> {
        let log_dir = self.root.join("log");
        let segments = list_oplog_segments(&log_dir)?;
        let mut records = Vec::new();
        let quarantine_dir = self.root.join("quarantine");

        for seg in segments {
            let recovery = recover_wal_file(&seg, &quarantine_dir)?;
            records.extend(recovery.records);
        }

        Ok(records)
    }

    fn save_snapshot(&mut self) -> Result<PathBuf, StoreError> {
        let snapshots_dir = self.root.join("snapshots");
        let rev = self.core.state().revision;
        save_snapshot(&snapshots_dir, rev, self.core.state())
    }

    fn load_snapshot(&self) -> Result<Option<(Rev, StudioState)>, StoreError> {
        let snapshots_dir = self.root.join("snapshots");
        load_newest_snapshot(snapshots_dir)
    }

    fn update_workspace_mirrors(&mut self) -> Result<(), StoreError> {
        let workspace_dir = self.root.join("workspace");
        let tracks_dir = workspace_dir.join("tracks");
        fs::create_dir_all(&tracks_dir)?;

        // Materialize main.tona
        let main_vs_path = workspace_dir.join("main.tona");
        write_mirror_if_changed(&main_vs_path, self.core.state().code_text.as_bytes())?;

        // Materialize track mirrors
        for track in &self.core.state().tracks {
            let slug = slugify(&track.name);
            let filename = format!("track_{}_{}.tona", track.id.0, slug);
            let track_path = tracks_dir.join(filename);
            let content = format!(
                "// Track {}: {}\n// Type: {}\n// Volume: {:.1} dB, Pan: {:.2}\n",
                track.id.0, track.name, track.track_type, track.volume.0, track.pan.0
            );
            write_mirror_if_changed(&track_path, content.as_bytes())?;
            let slug_path = tracks_dir.join(format!("{slug}.tona"));
            write_mirror_if_changed(&slug_path, content.as_bytes())?;
            if slug.contains("drum") {
                write_mirror_if_changed(&tracks_dir.join("drums.tona"), content.as_bytes())?;
            }
            if slug.contains("bass") {
                write_mirror_if_changed(&tracks_dir.join("bass.tona"), content.as_bytes())?;
            }
        }

        Ok(())
    }

    fn recover(&mut self) -> Result<RecoveryReport, StoreError> {
        let (manifest, sync_cursor, core, wal, report) = Self::recover_from_root(&self.root)?;
        self.manifest = manifest;
        self.sync_cursor = sync_cursor;
        self.core = core;
        self.wal = wal;
        self.update_workspace_mirrors()?;
        Ok(report)
    }

    fn state(&self) -> &StudioState {
        self.core.state()
    }

    fn state_mut(&mut self) -> &mut StudioState {
        self.core.state_mut()
    }

    fn core(&self) -> &StudioCore {
        &self.core
    }

    fn core_mut(&mut self) -> &mut StudioCore {
        &mut self.core
    }
}

impl FsProjectStore {
    /// Durably persists the [`tona_studio_core::SyncEngine`] offline outbox to `.tona/outbox.bin` (`MC.8`).
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or atomic disk write fails.
    pub fn save_outbox(
        &self,
        sync_engine: &tona_studio_core::SyncEngine,
    ) -> Result<(), StoreError> {
        let outbox_path = self.root.join(".tona").join("outbox.bin");
        let bytes = sync_engine
            .serialize_outbox()
            .map_err(|e| StoreError::Other(e.to_string()))?;
        atomic_write_durable(&outbox_path, &bytes)
    }

    /// Loads and restores the [`tona_studio_core::SyncEngine`] offline outbox from `.tona/outbox.bin` (`MC.8`).
    ///
    /// # Errors
    /// Returns [`StoreError`] if reading fails.
    pub fn load_outbox(
        &self,
        sync_engine: &mut tona_studio_core::SyncEngine,
    ) -> Result<usize, StoreError> {
        let outbox_path = self.root.join(".tona").join("outbox.bin");
        if !outbox_path.exists() {
            return Ok(0);
        }
        let bytes = fs::read(&outbox_path)?;
        sync_engine
            .load_outbox_from_bytes(&bytes)
            .map_err(|e| StoreError::Other(e.to_string()))
    }

    /// Durably persists the per-user undo stack manager to `.tona/ops.wal` (`MC.10`).
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or atomic disk write fails.
    pub fn save_user_undo(
        &self,
        undo_mgr: &tona_studio_core::UserUndoManager,
    ) -> Result<(), StoreError> {
        let ops_wal_path = self.root.join(".tona").join("ops.wal");
        let bytes = serde_json::to_vec(undo_mgr)?;
        atomic_write_durable(&ops_wal_path, &bytes)
    }

    /// Loads the per-user undo stack manager from `.tona/ops.wal` (`MC.10`).
    ///
    /// # Errors
    /// Returns [`StoreError`] if reading fails.
    pub fn load_user_undo(&self) -> Result<tona_studio_core::UserUndoManager, StoreError> {
        let ops_wal_path = self.root.join(".tona").join("ops.wal");
        if !ops_wal_path.exists() {
            return Ok(tona_studio_core::UserUndoManager::new());
        }
        let bytes = fs::read(&ops_wal_path)?;
        match serde_json::from_slice(&bytes) {
            Ok(mgr) => Ok(mgr),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %ops_wal_path.display(),
                    "Failed to parse .tona/ops.wal undo stack; resetting to empty stack"
                );
                Ok(tona_studio_core::UserUndoManager::new())
            }
        }
    }
}

/// Lists all `*.oplog` segment files in `log_dir`, sorted alphabetically.
fn list_oplog_segments(log_dir: &Path) -> Result<Vec<PathBuf>, StoreError> {
    let mut segments = Vec::new();
    if !log_dir.exists() {
        return Ok(segments);
    }

    for entry_res in fs::read_dir(log_dir)? {
        let entry = entry_res?;
        let path = entry.path();
        let is_oplog = path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext == "oplog");
        if is_oplog {
            segments.push(path);
        }
    }

    segments.sort();
    Ok(segments)
}

/// Converts a track name into a safe filesystem slug.
fn slugify(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();

    if clean.is_empty() {
        String::from("track")
    } else {
        clean
    }
}

/// Durably writes `bytes` to `path` via `atomic_write_durable` only if the file does not exist
/// or its existing content differs from `bytes`.
fn write_mirror_if_changed(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    match fs::read(path) {
        Ok(existing) if existing == bytes => return Ok(()),
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(
                ?err,
                path = %path.display(),
                "Failed to read existing mirror file before atomic update; rewriting"
            );
        }
    }
    atomic_write_durable(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_recover_on_open_fs_project_store_reuses_lock() {
        let dir =
            std::env::temp_dir().join(format!("tona_fs_store_recover_test_{}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).expect("remove stale test dir before test");
        }

        let mut store =
            FsProjectStore::create(&dir, "proj_1", "Recover Lock Test").expect("create store");
        store
            .commit_intent(StudioIntent::SetTempoBpm { bpm: 135.0 })
            .expect("commit first intent");
        store.save_snapshot().expect("save snapshot");
        store
            .commit_intent(StudioIntent::SetTempoBpm { bpm: 150.0 })
            .expect("commit second intent");

        let report = store
            .recover()
            .expect("recover on open store must reuse lock and succeed");
        assert_eq!(report.snapshot_rev, Some(Rev(2)));
        assert_eq!(report.replayed_records_count, 1);
        assert_eq!(report.final_rev, Rev(3));
        assert!((store.state().transport.bpm - 150.0).abs() < 1e-6);

        drop(store);
        fs::remove_dir_all(&dir).expect("clean up test dir");
    }
}
