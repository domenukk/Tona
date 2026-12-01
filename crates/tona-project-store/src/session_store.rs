//! UI viewport session persistence and AI agent threads filesystem store.
//!
//! Durably persists project-scoped UI state (timeline zoom, scroll offset, open panels,
//! active/soloed tracks) in `.tona/ui/session.json` with atomic rename and parse fallback.
//! Also provides filesystem journaling for `.tona/agent/threads.jsonl`.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use tona_studio_core::agent_threads::{
    AGENT_THREADS_RELATIVE_PATH, AgentMessage, AgentThreadJournal,
};

use crate::{atomic::atomic_write_durable, error::StoreError};

/// Relative path to the UI session state inside a project root.
pub const UI_SESSION_RELATIVE_PATH: &str = ".tona/ui/session.json";

/// Project-scoped UI viewport and interaction state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSessionState {
    /// Horizontal timeline scroll position in musical beats.
    pub scroll_start_beat: f64,
    /// Timeline zoom factor in screen pixels per musical beat.
    pub px_per_beat: f64,
    /// List of identifiers of currently open/expanded studio panels.
    pub open_panels: Vec<String>,
    /// Currently focused or active track ID.
    pub active_track: Option<u32>,
    /// Track IDs currently soloed exclusively in this session.
    pub soloed_tracks: Vec<u32>,
    /// Currently selected clip ID in arrangement or session view.
    #[serde(default)]
    pub selected_clip_id: Option<u32>,
    /// Active tab in the inspector panel.
    #[serde(default)]
    pub inspector_tab: Option<String>,
    /// Unix timestamp in milliseconds when this viewport state was saved.
    #[serde(default)]
    pub updated_at_ms: u64,
}

impl Default for UiSessionState {
    fn default() -> Self {
        Self {
            scroll_start_beat: 0.0,
            px_per_beat: 64.0,
            open_panels: vec![
                String::from("timeline"),
                String::from("tracks"),
                String::from("mixer"),
            ],
            active_track: None,
            soloed_tracks: Vec::new(),
            selected_clip_id: None,
            inspector_tab: None,
            updated_at_ms: 0,
        }
    }
}

impl UiSessionState {
    /// Constructs a new [`UiSessionState`].
    #[must_use]
    pub fn new(
        scroll_start_beat: f64,
        px_per_beat: f64,
        open_panels: Vec<String>,
        active_track: Option<u32>,
        soloed_tracks: Vec<u32>,
    ) -> Self {
        let updated_at_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);

        Self {
            scroll_start_beat,
            px_per_beat,
            open_panels,
            active_track,
            soloed_tracks,
            selected_clip_id: None,
            inspector_tab: None,
            updated_at_ms,
        }
    }
}

/// Resolves the canonical path to `.tona/ui/session.json` for a project root.
#[must_use]
pub fn session_file_path(project_root: &Path) -> PathBuf {
    if project_root.ends_with(".tona") {
        project_root.join("ui").join("session.json")
    } else {
        project_root.join(".tona").join("ui").join("session.json")
    }
}

/// Filesystem persistence helper for UI viewport state.
#[derive(Debug, Clone, Copy, Default)]
pub struct UiSessionStore;

impl UiSessionStore {
    /// Atomically and durably saves the [`UiSessionState`] to disk.
    ///
    /// Writes to `<target>.tmp.<pid>.<seq>`, syncs, and renames over target.
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or filesystem write fails.
    pub fn save(path_or_root: impl AsRef<Path>, state: &UiSessionState) -> Result<(), StoreError> {
        let p = path_or_root.as_ref();
        let target_path =
            if p.is_dir() || p.ends_with(".tona") || p.extension().is_none_or(|e| e != "json") {
                session_file_path(p)
            } else {
                p.to_path_buf()
            };

        let json_bytes = serde_json::to_vec_pretty(state)?;
        atomic_write_durable(&target_path, &json_bytes)?;
        Ok(())
    }

    /// Loads the [`UiSessionState`] strictly from `path_or_root`.
    ///
    /// Returns `Ok(Some(state))` if present and valid, `Ok(None)` if file doesn't exist,
    /// or `Err(StoreError)` if the file is corrupted.
    ///
    /// # Errors
    /// Returns [`StoreError`] if reading fails or JSON is invalid.
    pub fn load(path_or_root: impl AsRef<Path>) -> Result<Option<UiSessionState>, StoreError> {
        let p = path_or_root.as_ref();
        let target_path =
            if p.is_dir() || p.ends_with(".tona") || p.extension().is_none_or(|e| e != "json") {
                session_file_path(p)
            } else {
                p.to_path_buf()
            };

        if !target_path.exists() {
            return Ok(None);
        }

        let bytes = fs::read(&target_path)?;
        let state: UiSessionState = serde_json::from_slice(&bytes)?;
        Ok(Some(state))
    }

    /// Loads [`UiSessionState`] with safe fallback to defaults if missing or corrupted.
    ///
    /// If the file exists but contains invalid or truncated JSON, logs a warning
    /// and safely returns `(UiSessionState::default(), true)` where `true` indicates fallback.
    #[must_use]
    pub fn load_or_default(path_or_root: impl AsRef<Path>) -> (UiSessionState, bool) {
        match Self::load(path_or_root) {
            Ok(Some(state)) => (state, false),
            Ok(None) => (UiSessionState::default(), false),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    "Corrupted ui/session.json detected; falling back to default viewport"
                );
                (UiSessionState::default(), true)
            }
        }
    }

    /// Saves [`UiSessionState`] to `.tona/ui/session.json` (`MC.10`).
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or atomic write fails.
    pub fn save_session_state(
        path_or_root: impl AsRef<Path>,
        state: &UiSessionState,
    ) -> Result<(), StoreError> {
        Self::save(path_or_root, state)
    }

    /// Loads [`UiSessionState`] from `.tona/ui/session.json` with safe fallback (`MC.10`).
    #[must_use]
    pub fn load_session_state(path_or_root: impl AsRef<Path>) -> (UiSessionState, bool) {
        Self::load_or_default(path_or_root)
    }
}

/// Filesystem persistence helper for AI Co-Producer chat threads (`.tona/agent/threads.jsonl`).
#[derive(Debug, Clone, Copy, Default)]
pub struct AgentThreadFsStore;

impl AgentThreadFsStore {
    /// Resolves canonical path to `.tona/agent/threads.jsonl`.
    #[must_use]
    pub fn file_path(project_root: &Path) -> PathBuf {
        if project_root.ends_with(".tona") {
            project_root.join("agent").join("threads.jsonl")
        } else {
            project_root.join(AGENT_THREADS_RELATIVE_PATH)
        }
    }

    /// Appends a single message durably to `.tona/agent/threads.jsonl`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if file creation, serialization, or write fails.
    pub fn append_message(project_root: &Path, message: &AgentMessage) -> Result<(), StoreError> {
        let target_path = Self::file_path(project_root);
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let line = message.to_jsonl_line()?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&target_path)?;

        file.write_all(line.as_bytes())?;
        file.sync_data()?;
        Ok(())
    }

    /// Reads and parses all recorded messages from `.tona/agent/threads.jsonl`.
    ///
    /// Returns empty journal if the file does not exist. Bypasses and quarantines any
    /// corrupt lines using the inner `AgentThreadJournal::parse_jsonl` parser.
    ///
    /// # Errors
    /// Returns [`StoreError`] if an I/O error occurs reading the file.
    pub fn load_journal(project_root: &Path) -> Result<AgentThreadJournal, StoreError> {
        let target_path = Self::file_path(project_root);
        if !target_path.exists() {
            return Ok(AgentThreadJournal::new());
        }

        let mut file = File::open(&target_path)?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;

        let (journal, report) = AgentThreadJournal::parse_jsonl(&text);
        if report.corrupted_lines_count > 0 {
            tracing::warn!(
                corrupted = report.corrupted_lines_count,
                path = %target_path.display(),
                "Recovered agent threads JSONL with bypassed corrupted lines"
            );
        }

        Ok(journal)
    }

    /// Rewrites the entire journal durably to `.tona/agent/threads.jsonl`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization or write fails.
    pub fn save_journal_atomic(
        project_root: &Path,
        journal: &AgentThreadJournal,
    ) -> Result<(), StoreError> {
        let target_path = Self::file_path(project_root);
        let content = journal.to_jsonl()?;
        atomic_write_durable(&target_path, content.as_bytes())?;
        Ok(())
    }
}
