//! Native worker persistence, real `tonalang` diagnostics, CAS take storage,
//! AI agent thread journaling, per-user undo WAL, and offline sync outbox integration
//! (`MC.4`, `MC.5`, `MC.8`, `MC.10`).

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use audio_engine::engine::input_capture::RecordedTake;
use tona_project_store::{
    AgentThreadFsStore, CasStore, NativeFsStore, ProjectStore, SessionStore, UiSessionState,
    agent_threads::{AgentDiffStatus, AgentMessage, AgentRole},
    atomic_write_durable,
    user_undo::{UserUndoEntry, UserUndoManager, invert_intent_with_post},
};
use tona_studio_core::{CatchUpOutcome, StudioCore, StudioState, SyncEngine};
use tona_studio_protocol::{
    command::{AgentCommand, CollabCommand},
    ids::{ClientSeq, ClipId, OpId, TrackId},
    intent::StudioIntent,
    server::{AgentMessageEntry, ChatMessageEntry, DiagnosticItem, PeerEntry, SaveStatus},
    sync::ServerCatchUp,
};
use tracing::warn;

pub use crate::diagnostics::{collect_export_diagnostics, collect_workspace_diagnostics};

/// Default role identifier for user agent chat prompts.
const AGENT_USER_ROLE: &str = "user";

/// Default role identifier for assistant agent chat replies.
const AGENT_ASSISTANT_ROLE: &str = "assistant";

/// Default sender identifier for local collaboration chat messages.
const LOCAL_COLLAB_SENDER_ID: &str = "local";

/// Default session ID for local native studio worker.
const DEFAULT_SESSION_ID: &str = "local_session";

const HEADER_SETTING_PREFIXES: [&str; 13] = [
    "bpm:",
    "tempo:",
    "meter:",
    "time_signature:",
    "time_sig:",
    "root:",
    "key:",
    "scale:",
    "mastering:",
    "swing:",
    "groove:",
    "seed:",
    "automix:",
];

fn is_header_setting_or_import_line(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return true;
    }
    if trimmed.starts_with("use ")
        || trimmed.starts_with("harmony ")
        || trimmed.starts_with("harmony[")
    {
        return true;
    }
    let lowered = trimmed.to_ascii_lowercase();
    HEADER_SETTING_PREFIXES
        .iter()
        .any(|prefix| lowered.starts_with(prefix))
}

fn insert_audio_track_declaration_after_headers(
    source: &str,
    track_ident: &str,
    in_channel: u16,
) -> String {
    let chan = in_channel.max(1);
    let decl = format!("{track_ident} = Audio(in: {chan})\n");
    let mut byte_offset = 0usize;
    for line in source.split_inclusive('\n') {
        if !is_header_setting_or_import_line(line.trim()) {
            let mut out = String::with_capacity(source.len() + decl.len());
            out.push_str(&source[..byte_offset]);
            out.push_str(&decl);
            out.push_str(&source[byte_offset..]);
            return out;
        }
        byte_offset += line.len();
    }
    if source.is_empty() || source.ends_with('\n') {
        format!("{source}{decl}")
    } else {
        format!("{source}\n{decl}")
    }
}

fn clamped_op_seq_u32(op_seq: u128) -> u32 {
    u32::try_from(op_seq).unwrap_or_else(|err| {
        warn!("op_seq {op_seq} exceeded u32::MAX ({err}); saturating local_ops_count");
        u32::MAX
    })
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| (d.as_millis() as u64).max(1))
}

fn push_store_err<T, E: std::fmt::Display>(
    errors: &mut Vec<String>,
    context: &str,
    res: Result<T, E>,
) {
    if let Err(err) = res {
        let msg = format!("{context}: {err}");
        warn!("{msg}");
        errors.push(msg);
    }
}

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    match std::env::var(key) {
        Ok(val) if !val.trim().is_empty() => Some(PathBuf::from(val.trim())),
        Ok(_) | Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            warn!("Environment variable {key} contains invalid UTF-8");
            None
        }
    }
}

fn resolve_user_native_projects_dir(subpath: &str) -> Result<PathBuf, String> {
    if let Some(dir) =
        non_empty_env_path("TONA_PROJECT_DIR").or_else(|| non_empty_env_path("TONA_STORAGE_DIR"))
    {
        return Ok(dir.join(subpath));
    }
    if let Some(xdg) = non_empty_env_path("XDG_DATA_HOME") {
        return Ok(xdg.join("tona").join(subpath));
    }
    if let Some(home) = non_empty_env_path("HOME").or_else(|| non_empty_env_path("USERPROFILE")) {
        return Ok(home.join(".local").join("share").join("tona").join(subpath));
    }
    if let Some(local_app_data) = non_empty_env_path("LOCALAPPDATA") {
        return Ok(local_app_data.join("tona").join(subpath));
    }
    Err(String::from(
        "Configuration error: cannot resolve user data directory (set TONA_PROJECT_DIR, XDG_DATA_HOME, or HOME)",
    ))
}

/// Stateful persistence and sync runtime hosted on the native studio worker thread.
pub struct WorkerPersistence {
    project_root: Option<PathBuf>,
    project_store: Option<NativeFsStore>,
    cas_store: Option<CasStore>,
    undo_manager: UserUndoManager,
    sync_engine: SyncEngine,
    last_save_error: Option<String>,
    has_agent_executor: bool,
    collab_transport_connected: bool,
    agent_cancel_flag: Arc<AtomicBool>,
}

impl std::fmt::Debug for WorkerPersistence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerPersistence")
            .field("project_root", &self.project_root)
            .field("has_project_store", &self.project_store.is_some())
            .field("has_cas_store", &self.cas_store.is_some())
            .field("sync_state", &self.sync_engine.state())
            .field("outbox_len", &self.sync_engine.outbox_len())
            .field("last_save_error", &self.last_save_error)
            .finish_non_exhaustive()
    }
}

impl Default for WorkerPersistence {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerPersistence {
    /// Creates a new in-memory [`WorkerPersistence`] ready to attach to a project root on demand.
    #[must_use]
    pub fn new() -> Self {
        Self {
            project_root: None,
            project_store: None,
            cas_store: None,
            undo_manager: UserUndoManager::new(),
            sync_engine: SyncEngine::new(DEFAULT_SESSION_ID, LOCAL_COLLAB_SENDER_ID),
            last_save_error: None,
            has_agent_executor: false,
            collab_transport_connected: false,
            agent_cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Borrows the [`SyncEngine`].
    #[must_use]
    pub const fn sync_engine(&self) -> &SyncEngine {
        &self.sync_engine
    }

    /// Borrows the [`UserUndoManager`].
    #[must_use]
    pub const fn undo_manager(&self) -> &UserUndoManager {
        &self.undo_manager
    }

    /// Returns the attached project root directory, if one has been opened or saved.
    #[must_use]
    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    /// Returns the most recent storage error message, if the last save/open/WAL flush failed.
    #[must_use]
    pub fn last_save_error(&self) -> Option<&str> {
        self.last_save_error.as_deref()
    }

    /// Marks whether an asynchronous remote/local Co-Producer executor is attached to complete turns.
    pub const fn set_agent_executor_attached(&mut self, attached: bool) {
        self.has_agent_executor = attached;
    }

    /// Marks whether a live remote collaboration transport is connected for `CollabCommand::Join`.
    pub const fn set_collab_transport_connected(&mut self, connected: bool) {
        self.collab_transport_connected = connected;
    }

    /// Shared cancellation flag toggled to `true` when `AgentCommand::Cancel` is processed.
    #[must_use]
    pub fn agent_cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.agent_cancel_flag)
    }

    fn finish_status(&mut self, errors: Vec<String>, op_seq: u128) -> SaveStatus {
        if errors.is_empty() {
            self.last_save_error = None;
            if self.sync_engine.is_outbox_empty() {
                SaveStatus::SavedLocal {
                    local_ops_count: clamped_op_seq_u32(op_seq),
                }
            } else {
                self.sync_engine.save_status(1)
            }
        } else {
            let message = errors.join("; ");
            self.last_save_error = Some(message.clone());
            SaveStatus::Error { message }
        }
    }

    /// Persists updated `preferences_json` / keymap bindings to the attached project store.
    pub fn persist_preferences_update(&mut self, studio_core: &StudioCore) -> SaveStatus {
        let mut errors = Vec::new();
        if let Some(store) = &mut self.project_store {
            store
                .state_mut()
                .preferences_json
                .clone_from(&studio_core.state().preferences_json);
            store.state_mut().revision = studio_core.state().revision;
            push_store_err(
                &mut errors,
                "Failed to persist preferences snapshot",
                store.save_snapshot(),
            );
        }
        if let Some(root) = &self.project_root {
            let ui_state = extract_ui_session_state(studio_core.state());
            push_store_err(
                &mut errors,
                "Failed to persist UI session state after preferences update",
                SessionStore::save_session_state(root, &ui_state),
            );
        }
        self.finish_status(errors, studio_core.state().op_seq)
    }

    /// Renders and atomically writes an export file (`WAV`, `stems`, `.mid`, `.als`, `.tona` V3,
    /// `.tona`, or `mp4`/`gif` video) to `output_path`, returning any compile or I/O diagnostics.
    #[must_use]
    pub fn export_file(
        &self,
        studio_core: &StudioCore,
        format: &str,
        output_path: &str,
        sample_rate: u32,
    ) -> Vec<DiagnosticItem> {
        crate::export::execute_export_file(
            studio_core,
            self.project_root(),
            format,
            output_path,
            sample_rate,
        )
    }

    /// Opens or initializes a persistent project store at `path`, restoring WAL/snapshots,
    /// `.tona/ui/session.json`, `.tona/agent/threads.jsonl`, `.tona/ops.wal`, and `.tona/outbox.bin`.
    pub fn open_project(&mut self, studio_core: &mut StudioCore, path: &str) -> SaveStatus {
        let root = match resolve_project_root(path) {
            Ok(r) => r,
            Err(message) => {
                warn!("Failed to resolve project root for '{path}': {message}");
                self.last_save_error = Some(message.clone());
                return SaveStatus::Error { message };
            }
        };
        let prev_in_memory_code = studio_core.state().code_text.clone();
        let pre_existing_mirror_main = match std::fs::read_to_string(
            root.join("workspace").join("main.tona"),
        ) {
            Ok(s) if !s.trim().is_empty() => Some(s),
            Ok(_) => None,
            Err(err) => {
                tracing::debug!(
                    root = %root.display(),
                    "No pre-existing workspace/main.vs before NativeFsStore::open_or_create: {err}"
                );
                None
            }
        };
        // Release our own exclusive LOCK fd before reopening the same root (duplicate
        // startup OpenProject or explicit reload); external instances still fail with LockFailed.
        if self.project_root.as_deref() == Some(root.as_path()) {
            self.project_store = None;
            self.project_root = None;
        }
        let mut errors = Vec::new();
        match NativeFsStore::open_or_create(&root, "native-studio", "Tona Studio Project") {
            Ok((mut store, _report)) => {
                *studio_core.state_mut() = store.state().clone();
                studio_core.state_mut().active_file = path.to_string();

                let explicit_vs_path = Path::new(path.trim());
                let disk_vs_override = if explicit_vs_path
                    .extension()
                    .is_some_and(|ext| ext == "tona" || ext == "vs")
                    && explicit_vs_path.is_file()
                {
                    match std::fs::read_to_string(explicit_vs_path) {
                        Ok(s) if !s.trim().is_empty() => Some(s),
                        Ok(_) => None,
                        Err(err) => {
                            warn!(
                                "Failed reading explicit project .vs '{}' on open_project: {err}",
                                explicit_vs_path.display()
                            );
                            None
                        }
                    }
                } else if studio_core.state().code_text.trim().is_empty() {
                    let mirror_main = root.join("workspace").join("main.tona");
                    match std::fs::read_to_string(&mirror_main) {
                        Ok(s) if !s.trim().is_empty() => Some(s),
                        Ok(_) => pre_existing_mirror_main.or_else(|| {
                            (!prev_in_memory_code.trim().is_empty()).then_some(prev_in_memory_code)
                        }),
                        Err(err) => {
                            tracing::debug!(
                                path = %mirror_main.display(),
                                "No existing workspace/main.vs mirror on open_project: {err}"
                            );
                            pre_existing_mirror_main.or_else(|| {
                                (!prev_in_memory_code.trim().is_empty())
                                    .then_some(prev_in_memory_code)
                            })
                        }
                    }
                } else {
                    None
                };
                if let Some(hydrated_code) = disk_vs_override {
                    studio_core.state_mut().code_text = hydrated_code;
                    studio_core.sync_from_code_lens();
                    *store.state_mut() = studio_core.state().clone();
                    push_store_err(
                        &mut errors,
                        "Failed saving hydrated workspace/main.vs snapshot",
                        store.save_snapshot(),
                    );
                }

                match SessionStore::load(&root) {
                    Ok(Some(ui_session)) => {
                        apply_ui_session_to_state(studio_core.state_mut(), &ui_session);
                    }
                    Ok(None) => {}
                    Err(err) => {
                        warn!(
                            "Corrupted ui/session.json at {}, falling back to defaults: {err}",
                            root.display()
                        );
                        apply_ui_session_to_state(
                            studio_core.state_mut(),
                            &UiSessionState::default(),
                        );
                    }
                }

                match AgentThreadFsStore::load_journal(&root) {
                    Ok(journal) => {
                        studio_core.state_mut().agent_messages = journal
                            .all_messages()
                            .iter()
                            .map(|m| AgentMessageEntry {
                                id: m.message_id.clone(),
                                role: m.role.to_string(),
                                content: m.content.clone(),
                                timestamp_ms: m.timestamp,
                            })
                            .collect();
                    }
                    Err(err) => push_store_err::<(), tona_project_store::StoreError>(
                        &mut errors,
                        &format!(
                            "Failed to load agent thread journal from {}",
                            root.display()
                        ),
                        Err(err),
                    ),
                }

                studio_core.seal_project_baseline();
                self.undo_manager = UserUndoManager::new();
                match store.load_user_undo() {
                    Ok(loaded_undo) => self.undo_manager = loaded_undo,
                    Err(err) => push_store_err::<(), tona_project_store::StoreError>(
                        &mut errors,
                        &format!("Failed to load user undo stack from {}", root.display()),
                        Err(err),
                    ),
                }
                self.sync_engine = SyncEngine::new(DEFAULT_SESSION_ID, LOCAL_COLLAB_SENDER_ID);
                push_store_err(
                    &mut errors,
                    &format!("Failed to load sync outbox from {}", root.display()),
                    store.load_outbox(&mut self.sync_engine),
                );
                self.sync_engine.last_seen_server_rev = studio_core.state().revision;
                crate::worker::sync_vst_preferences_from_state_json(studio_core);
                self.cas_store = Some(CasStore::for_project_root(&root));
                self.project_root = Some(root);
                self.project_store = Some(store);
            }
            Err(err) => {
                let message = format!("Failed to open NativeFsStore at {}: {err}", root.display());
                warn!("{message}");
                studio_core.state_mut().active_file = path.to_string();
                self.last_save_error = Some(message.clone());
                return SaveStatus::Error { message };
            }
        }

        self.finish_status(errors, studio_core.state().op_seq)
    }

    /// Saves a compacted snapshot, workspace `.tona` mirrors, UI session state, undo stack, and outbox.
    pub fn save_project(&mut self, studio_core: &mut StudioCore, path: Option<&str>) -> SaveStatus {
        if let Some(explicit_path) = path.filter(|p| !p.trim().is_empty()) {
            let target_root = match resolve_project_root(explicit_path) {
                Ok(r) => r,
                Err(message) => {
                    warn!(
                        "Failed to resolve target root for SaveProject '{explicit_path}': {message}"
                    );
                    self.last_save_error = Some(message.clone());
                    return SaveStatus::Error { message };
                }
            };
            let needs_attach = self
                .project_root
                .as_ref()
                .is_none_or(|curr| curr != &target_root);
            if needs_attach {
                match NativeFsStore::open_or_create(
                    &target_root,
                    "native-studio",
                    "Tona Studio Project",
                ) {
                    Ok((mut store, _)) => {
                        *store.state_mut() = studio_core.state().clone();
                        self.cas_store = Some(CasStore::for_project_root(&target_root));
                        self.project_root = Some(target_root);
                        self.project_store = Some(store);
                    }
                    Err(err) => {
                        let message = format!(
                            "Failed to attach NativeFsStore for SaveProject at {}: {err}",
                            target_root.display()
                        );
                        warn!("{message}");
                        self.last_save_error = Some(message.clone());
                        return SaveStatus::Error { message };
                    }
                }
            }
        }

        if self.project_store.is_none() {
            let message = String::from("Cannot save project: no project store is attached");
            self.last_save_error = Some(message.clone());
            return SaveStatus::Error { message };
        }

        let mut errors = Vec::new();
        if let Some(store) = &mut self.project_store {
            *store.state_mut() = studio_core.state().clone();
            push_store_err(
                &mut errors,
                "Failed to update workspace mirrors on save",
                store.update_workspace_mirrors(),
            );
            push_store_err(
                &mut errors,
                "Failed to save compacted snapshot",
                store.save_snapshot(),
            );
            push_store_err(
                &mut errors,
                "Failed to save sync outbox",
                store.save_outbox(&self.sync_engine),
            );
            push_store_err(
                &mut errors,
                "Failed to save user undo stack",
                store.save_user_undo(&self.undo_manager),
            );
        }

        if let Some(root) = &self.project_root {
            let ui_state = extract_ui_session_state(studio_core.state());
            push_store_err(
                &mut errors,
                "Failed to save UI session state",
                SessionStore::save_session_state(root, &ui_state),
            );
        }

        if !errors.is_empty() {
            let message = errors.join("; ");
            self.last_save_error = Some(message.clone());
            return SaveStatus::Error { message };
        }

        self.last_save_error = None;
        SaveStatus::SavedLocal {
            local_ops_count: clamped_op_seq_u32(studio_core.state().op_seq),
        }
    }

    /// Records a committed [`StudioIntent`] into the per-user undo manager, offline sync outbox,
    /// and on-disk WAL + workspace mirrors when a project store is attached.
    pub fn record_applied_intent(
        &mut self,
        pre_state: &StudioState,
        post_state: &StudioState,
        intent: &StudioIntent,
    ) -> SaveStatus {
        let now_ms = now_unix_ms().max(self.sync_engine.clock_ms());
        self.sync_engine.set_clock_ms(now_ms);
        let op_id = OpId(post_state.op_seq);
        let rev = post_state.revision;
        if let Some(inverse) = invert_intent_with_post(pre_state, post_state, intent) {
            let entry = UserUndoEntry::new(
                op_id,
                self.sync_engine.client_id.clone(),
                rev,
                intent.clone(),
                inverse,
                now_ms,
                format!("{intent:?}"),
            );
            self.undo_manager.record_applied_op(entry);
        }

        self.sync_engine.set_base_state(pre_state.clone());
        self.sync_engine
            .queue_committed_op(op_id, rev, intent.clone(), None);

        let mut errors = Vec::new();
        if let Some(store) = &mut self.project_store {
            push_store_err(
                &mut errors,
                "Failed to commit intent to NativeFsStore WAL",
                store.commit_intent(intent.clone()),
            );
            push_store_err(
                &mut errors,
                "Failed to persist outbox after intent",
                store.save_outbox(&self.sync_engine),
            );
            push_store_err(
                &mut errors,
                "Failed to persist user undo after intent",
                store.save_user_undo(&self.undo_manager),
            );
        }

        if let Some(root) = &self.project_root {
            let ui_state = extract_ui_session_state(post_state);
            push_store_err(
                &mut errors,
                "Failed to save UI session state after intent",
                SessionStore::save_session_state(root, &ui_state),
            );
        }

        self.finish_status(errors, post_state.op_seq)
    }

    /// Synchronizes the per-user undo stack and on-disk project store after an undo or redo.
    pub fn record_undo_or_redo(&mut self, studio_core: &StudioCore, is_undo: bool) {
        let client_id = self.sync_engine.client_id.clone();
        if is_undo {
            let undo_res = self
                .undo_manager
                .selective_undo(&client_id, studio_core.state(), &[]);
            tracing::debug!("UserUndoManager selective_undo on native undo: {undo_res:?}");
        } else {
            let redo_res = self.undo_manager.redo(&client_id);
            tracing::debug!("UserUndoManager redo on native redo: {redo_res:?}");
        }

        let mut errors = Vec::new();
        if let Some(store) = &mut self.project_store {
            *store.state_mut() = studio_core.state().clone();
            push_store_err(
                &mut errors,
                "Failed to update workspace mirrors after undo/redo",
                store.update_workspace_mirrors(),
            );
            push_store_err(
                &mut errors,
                "Failed to save user undo after undo/redo",
                store.save_user_undo(&self.undo_manager),
            );
        }
        if !errors.is_empty() {
            self.last_save_error = Some(errors.join("; "));
        }
    }

    /// Stores recorded audio takes into the CAS (`.tona/samples/sha256/<xx>/<hash>.wav`),
    /// writes the workspace alias files durably, and inserts the song clips into [`StudioCore`].
    pub fn commit_recorded_takes(
        &mut self,
        studio_core: &mut StudioCore,
        takes: &[RecordedTake],
        bpm: f64,
    ) {
        let base_dir = match self.project_root.clone() {
            Some(root) => root,
            None => match Path::new(&studio_core.state().active_file)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                Some(parent) => parent.to_path_buf(),
                None => match resolve_user_native_projects_dir("recorded_takes") {
                    Ok(dir) => {
                        self.project_root = Some(dir.clone());
                        if self.cas_store.is_none() {
                            self.cas_store = Some(CasStore::for_project_root(&dir));
                        }
                        dir
                    }
                    Err(err) => {
                        warn!("Cannot commit recorded takes to disk: {err}");
                        self.last_save_error = Some(err);
                        return;
                    }
                },
            },
        };

        let cas = self
            .cas_store
            .clone()
            .unwrap_or_else(|| CasStore::for_project_root(&base_dir));

        let mut working_code = studio_core.state().code_text.clone();
        for take in takes {
            if let Err(err) = cas.store_wav(&take.wav_bytes) {
                warn!("Failed to store recorded take WAV in CasStore: {err}");
            }
            for rel in [&take.cas_relative_path, &take.alias_path] {
                let full_path = base_dir.join(rel);
                if let Err(err) = atomic_write_durable(&full_path, &take.wav_bytes) {
                    let msg = format!(
                        "Failed to durably write take WAV to {}: {err}",
                        full_path.display()
                    );
                    warn!("{msg}");
                    self.last_save_error = Some(msg);
                }
            }
            let lens = tonalang::lens::extract_document_lens(&working_code);
            if !lens
                .instruments
                .iter()
                .any(|i| i.instrument_id.eq_ignore_ascii_case(&take.track_id))
            {
                let in_chan = crate::worker::resolve_preferred_input_index_for_track(
                    &studio_core.state().preferences_json,
                    &take.track_id,
                );
                working_code = insert_audio_track_declaration_after_headers(
                    &working_code,
                    &take.track_id,
                    in_chan,
                );
            }
            let updated_lens = tonalang::lens::extract_document_lens(&working_code);
            let track_row = tonalang::lens::workspace::song_track_overlap::audio_file_track_row(
                &take.track_id,
                &take.alias_path,
                bpm,
            );
            match tonalang::lens::workspace::song_track_overlap::place_track_row_last_wins(
                &working_code,
                &updated_lens,
                track_row,
                (take.punch_in_beat, take.duration_beats),
            ) {
                Ok(placed) => working_code = placed,
                Err(err) => {
                    warn!("Failed to place recorded take via place_track_row_last_wins: {err}");
                }
            }
        }
        working_code = tonalang::formatter::format_script(&working_code);
        if let Err(err) = studio_core.apply_intent(StudioIntent::EditCodeText {
            new_text: working_code,
        }) {
            warn!("Failed to apply EditCodeText for recorded takes: {err}");
        }
    }

    fn append_agent_journal_entry(
        &self,
        message_id: String,
        role: AgentRole,
        content: String,
        diff_status: AgentDiffStatus,
        ts: u64,
    ) {
        if let Some(root) = &self.project_root {
            let record = AgentMessage::new(
                message_id,
                self.sync_engine.session_id.clone(),
                role,
                content,
                Vec::new(),
                diff_status,
                ts,
            );
            if let Err(err) = AgentThreadFsStore::append_message(root, &record) {
                warn!("Failed to append agent message to threads.jsonl: {err}");
            }
        }
    }

    /// Applies an AI Co-Producer command and journals the turn to `.tona/agent/threads.jsonl`.
    /// Returns `Some(diagnostic_message)` when a standalone prompt immediately finishes with a diagnostic.
    pub fn handle_agent_chat(
        &mut self,
        studio_core: &mut StudioCore,
        cmd: &AgentCommand,
    ) -> Option<String> {
        let ts = now_unix_ms();
        match cmd {
            AgentCommand::Prompt {
                prompt,
                context_clip_id,
            } => {
                self.agent_cancel_flag.store(false, Ordering::SeqCst);
                let op_seq = studio_core.state_mut().next_op_id().0;
                let msg_id = format!("msg_{op_seq}");
                studio_core
                    .state_mut()
                    .agent_messages
                    .push(AgentMessageEntry {
                        id: msg_id.clone(),
                        role: String::from(AGENT_USER_ROLE),
                        content: prompt.clone(),
                        timestamp_ms: ts,
                    });
                self.append_agent_journal_entry(
                    msg_id,
                    AgentRole::User,
                    prompt.clone(),
                    AgentDiffStatus::None,
                    ts,
                );

                if self.has_agent_executor && !prompt.trim().is_empty() {
                    studio_core.state_mut().agent_is_busy = true;
                    None
                } else {
                    studio_core.state_mut().agent_is_busy = false;
                    let diag_content = if prompt.trim().is_empty() {
                        String::from("Diagnostic error: Agent prompt cannot be empty.")
                    } else if let Some(clip) = context_clip_id {
                        format!(
                            "Diagnostic: No Co-Producer LLM executor is attached to the standalone native worker (context clip {}). Configure an agent endpoint in Studio Settings.",
                            clip.0
                        )
                    } else {
                        String::from(
                            "Diagnostic: No Co-Producer LLM executor is attached to the standalone native worker. Configure an agent endpoint in Studio Settings.",
                        )
                    };
                    let reply_seq = studio_core.state_mut().next_op_id().0;
                    let reply_id = format!("msg_diag_{reply_seq}");
                    studio_core
                        .state_mut()
                        .agent_messages
                        .push(AgentMessageEntry {
                            id: reply_id.clone(),
                            role: String::from(AGENT_ASSISTANT_ROLE),
                            content: diag_content.clone(),
                            timestamp_ms: ts,
                        });
                    self.append_agent_journal_entry(
                        reply_id,
                        AgentRole::Assistant,
                        diag_content.clone(),
                        AgentDiffStatus::None,
                        ts,
                    );
                    Some(diag_content)
                }
            }
            AgentCommand::Cancel { request_id } => {
                self.agent_cancel_flag.store(true, Ordering::SeqCst);
                studio_core.state_mut().agent_is_busy = false;
                if let Some(store) = &mut self.project_store {
                    store.state_mut().agent_is_busy = false;
                }
                self.append_agent_journal_entry(
                    format!("cancel_{request_id}"),
                    AgentRole::System,
                    format!("Cancelled agent request {request_id}"),
                    AgentDiffStatus::None,
                    ts,
                );
                None
            }
            AgentCommand::AcceptDiff { request_id } => {
                studio_core.state_mut().agent_pending_diff = None;
                studio_core.state_mut().agent_is_busy = false;
                if let Some(store) = &mut self.project_store {
                    store.state_mut().agent_pending_diff = None;
                    store.state_mut().agent_is_busy = false;
                    if let Err(err) = store.update_workspace_mirrors() {
                        warn!("Failed to update workspace mirrors after AcceptDiff: {err}");
                    }
                }
                self.append_agent_journal_entry(
                    format!("diff_accept_{request_id}"),
                    AgentRole::System,
                    format!("Accepted diff {request_id}"),
                    AgentDiffStatus::Applied,
                    ts,
                );
                None
            }
            AgentCommand::RejectDiff { request_id } => {
                studio_core.state_mut().agent_pending_diff = None;
                studio_core.state_mut().agent_is_busy = false;
                if let Some(store) = &mut self.project_store {
                    store.state_mut().agent_pending_diff = None;
                    store.state_mut().agent_is_busy = false;
                }
                self.append_agent_journal_entry(
                    format!("diff_reject_{request_id}"),
                    AgentRole::System,
                    format!("Rejected diff {request_id}"),
                    AgentDiffStatus::Rejected,
                    ts,
                );
                None
            }
        }
    }

    /// Processes an authoritative remote [`ServerCatchUp`] and optional server ACK cursor,
    /// draining only confirmed outbox operations (`MC.8`).
    ///
    /// # Errors
    /// Returns an error string if the sync state transition or outbox persistence fails.
    pub fn complete_remote_catchup_and_ack(
        &mut self,
        studio_core: &mut StudioCore,
        catch_up: ServerCatchUp,
        acked_through: Option<ClientSeq>,
    ) -> Result<SaveStatus, String> {
        let outcome = self
            .sync_engine
            .process_server_catchup(catch_up, studio_core.state_mut())
            .map_err(|e| format!("SyncEngine catchup failed: {e}"))?;
        if let CatchUpOutcome::Synced(_) = outcome
            && let Some(seq) = acked_through
        {
            self.sync_engine.ack_through_client_seq(seq);
        }
        if let Some(store) = &self.project_store {
            store
                .save_outbox(&self.sync_engine)
                .map_err(|e| format!("Failed to persist outbox after remote catchup: {e}"))?;
        }
        let peer_count = studio_core.state().collab_peers.len().max(1) as u32;
        Ok(self.sync_engine.save_status(peer_count))
    }

    /// Applies a collaboration command, advancing the [`SyncEngine`] state machine (`MC.8`)
    /// without ever wiping unacknowledged offline outbox edits.
    pub fn handle_collab(
        &mut self,
        studio_core: &mut StudioCore,
        cmd: &CollabCommand,
    ) -> Option<SaveStatus> {
        let ts = now_unix_ms();
        match cmd {
            CollabCommand::SendChat { text, .. } => {
                let msg_id = format!("chat_{}", studio_core.state().op_seq);
                studio_core
                    .state_mut()
                    .collab_chat_messages
                    .push(ChatMessageEntry {
                        id: msg_id,
                        sender_id: String::from(LOCAL_COLLAB_SENDER_ID),
                        text: text.clone(),
                        timestamp_ms: ts,
                    });
                None
            }
            CollabCommand::Join {
                peer_id,
                display_name,
                color_hex,
            } => {
                if !studio_core
                    .state()
                    .collab_peers
                    .iter()
                    .any(|p| p.peer_id == *peer_id)
                {
                    let first_track = studio_core.state().tracks.first().map(|t| t.id);
                    studio_core.state_mut().collab_peers.push(PeerEntry {
                        peer_id: peer_id.clone(),
                        display_name: display_name.clone(),
                        color_hex: color_hex.clone(),
                        cursor_byte: 0,
                        active_section: None,
                        active_track: first_track,
                    });
                }

                self.sync_engine.client_id.clone_from(peer_id);
                if self.collab_transport_connected {
                    if let Err(err) = self.sync_engine.connect() {
                        tracing::debug!("SyncEngine connect transition notice: {err}");
                    }
                    if let Err(err) = self.sync_engine.initiate_handshake() {
                        tracing::debug!("SyncEngine initiate_handshake notice: {err}");
                    }
                } else {
                    self.sync_engine.disconnect();
                }

                if let Some(store) = &self.project_store
                    && let Err(err) = store.save_outbox(&self.sync_engine)
                {
                    let message = format!("Failed to save outbox on collab join: {err}");
                    warn!("{message}");
                    self.last_save_error = Some(message.clone());
                    return Some(SaveStatus::Error { message });
                }
                let peer_count = studio_core.state().collab_peers.len().max(1) as u32;
                Some(self.sync_engine.save_status(peer_count))
            }
            CollabCommand::Leave { peer_id } => {
                studio_core
                    .state_mut()
                    .collab_peers
                    .retain(|p| p.peer_id != *peer_id);
                self.sync_engine.disconnect();
                if let Some(store) = &self.project_store
                    && let Err(err) = store.save_outbox(&self.sync_engine)
                {
                    let message = format!("Failed to save outbox on collab leave: {err}");
                    warn!("{message}");
                    self.last_save_error = Some(message.clone());
                    return Some(SaveStatus::Error { message });
                }
                let peer_count = studio_core.state().collab_peers.len().max(1) as u32;
                Some(self.sync_engine.save_status(peer_count))
            }
            CollabCommand::Heartbeat {
                peer_id,
                cursor_byte,
                active_section,
                active_track,
            } => {
                if let Some(peer) = studio_core
                    .state_mut()
                    .collab_peers
                    .iter_mut()
                    .find(|p| p.peer_id == *peer_id)
                {
                    peer.cursor_byte = *cursor_byte;
                    peer.active_section.clone_from(active_section);
                    peer.active_track = *active_track;
                }
                None
            }
        }
    }
}

fn resolve_project_root(path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(String::from("Project path cannot be empty"));
    }
    let candidate = Path::new(trimmed);
    if candidate
        .extension()
        .is_some_and(|ext| ext == "tona" || ext == "vs")
    {
        if let Some(parent) = candidate.parent() {
            if parent.ends_with("tracks")
                && let Some(ws) = parent.parent()
                && let Some(root) = ws.parent()
            {
                return Ok(root.to_path_buf());
            }
            if parent.ends_with("workspace")
                && let Some(root) = parent.parent()
            {
                return Ok(root.to_path_buf());
            }
            if !parent.as_os_str().is_empty() {
                return Ok(parent.to_path_buf());
            }
        }
        return resolve_user_native_projects_dir("projects/default");
    }
    Ok(candidate.to_path_buf())
}

fn extract_ui_session_state(state: &StudioState) -> UiSessionState {
    let soloed_tracks = state
        .tracks
        .iter()
        .filter(|t| t.soloed)
        .map(|t| t.id.0)
        .collect();
    let active_track = state
        .active_track
        .or(state.active_pattern_track)
        .map(|t| t.0);
    let px_per_beat = if state.px_per_beat.is_finite() && state.px_per_beat > 0.0 {
        state.px_per_beat
    } else {
        64.0
    };
    let mut ui = UiSessionState::new(
        state.scroll_start_beat,
        px_per_beat,
        state.open_panels.clone(),
        active_track,
        soloed_tracks,
    );
    ui.selected_clip_id = state.active_pattern_clip.map(|c| c.0);
    ui
}

fn apply_ui_session_to_state(state: &mut StudioState, ui: &UiSessionState) {
    state.scroll_start_beat = ui.scroll_start_beat;
    if ui.px_per_beat.is_finite() && ui.px_per_beat > 0.0 {
        state.px_per_beat = ui.px_per_beat;
    }
    state.open_panels.clone_from(&ui.open_panels);
    state.active_track = ui.active_track.map(TrackId);
    if let Some(tid) = ui.active_track {
        state.active_pattern_track = Some(TrackId(tid));
    }
    if let Some(cid) = ui.selected_clip_id {
        state.active_pattern_clip = Some(ClipId(cid));
    }
    for track in &mut state.tracks {
        track.soloed = ui.soloed_tracks.contains(&track.id.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_and_apply_ui_session_state_roundtrip() {
        let mut state = StudioState::new();
        state.scroll_start_beat = 16.0;
        state.px_per_beat = 92.5;
        state.open_panels = vec![String::from("timeline"), String::from("devices")];
        state.active_track = Some(TrackId(1));
        state.active_pattern_clip = Some(ClipId(4));
        state.tracks[0].soloed = true;

        let extracted = extract_ui_session_state(&state);
        assert_eq!(extracted.scroll_start_beat, 16.0);
        assert_eq!(extracted.px_per_beat, 92.5);
        assert_eq!(extracted.active_track, Some(1));
        assert_eq!(extracted.selected_clip_id, Some(4));
        assert_eq!(extracted.soloed_tracks, vec![1]);

        let mut restored = StudioState::new();
        apply_ui_session_to_state(&mut restored, &extracted);
        assert_eq!(restored.scroll_start_beat, 16.0);
        assert_eq!(restored.px_per_beat, 92.5);
        assert_eq!(restored.open_panels, state.open_panels);
        assert_eq!(restored.active_track, Some(TrackId(1)));
        assert_eq!(restored.active_pattern_clip, Some(ClipId(4)));
        assert!(restored.tracks[0].soloed);
    }

    #[test]
    fn gate_r_commit_recorded_takes_persists_fallback_project_root() {
        use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};

        let mut persistence = WorkerPersistence::new();
        assert!(persistence.project_root().is_none());

        let mut core = StudioCore::new();
        core.state_mut().active_file = String::from("untitled.tona");
        core.state_mut().code_text = String::from("bpm: 120\n");

        let samples: Vec<f32> = (0..128).map(|i| (i as f32 * 0.05).sin() * 0.25).collect();
        let (wav_bytes, sha) = encode_wav_bytes(&samples, 1, 48_000, WavEncodingFormat::Pcm16);
        let suffix = std::process::id();
        let alias = format!("audio/rec/gate_r_take_{suffix}.wav");
        let cas_rel = format!(".tona/samples/sha256/{}/{sha}.wav", &sha[..2]);
        let take = RecordedTake {
            track_id: String::from("vox"),
            take_number: 1,
            punch_in_beat: 0.0,
            duration_beats: 4.0,
            sample_rate: 48_000,
            channels: 1,
            sha256_hex: sha,
            cas_relative_path: cas_rel.clone(),
            alias_path: alias.clone(),
            peak_dbfs: -12.0,
            rms_dbfs: -18.0,
            wav_bytes,
        };

        persistence.commit_recorded_takes(&mut core, &[take], 120.0);

        let root = persistence
            .project_root()
            .expect("commit_recorded_takes fallback must set project_root for audio sync")
            .to_path_buf();
        let alias_file = root.join(&alias);
        let cas_file = root.join(&cas_rel);
        assert!(
            alias_file.is_file(),
            "Recorded take alias must exist under persisted project_root: {}",
            alias_file.display()
        );
        for cleanup in [&alias_file, &cas_file] {
            if let Err(err) = std::fs::remove_file(cleanup) {
                tracing::debug!(path = %cleanup.display(), error = %err, "Cleanup test take file");
            }
        }
    }
}
