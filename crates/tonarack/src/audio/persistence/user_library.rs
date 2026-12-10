//! Cross-platform user-saved preset library unifying `File > Save` with `Preset Library`.
//!
//! Stores user-saved patches as strongly typed [`crate::core::state::ProjectState`] JSON
//! documents indexed by [`UserSavedPresetIndex`]:
//! - On native desktop and Android: `<user_presets_dir>/index.json` + `<id>.json` (resolved
//!   from `TONARACK_USER_PATCHES_DIR`, `$XDG_DATA_HOME/tona/presets`, `%APPDATA%/tona/presets`,
//!   or `$HOME/.local/share/tona/presets`).
//! - On Web (`wasm32`): `localStorage` keys `tona_user_presets_index_v1` and
//!   `tona_user_preset_v1_<id>`.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::core::{data_model::GlobalSettings, state::TonaRackState};

/// Schema version for [`UserSavedPresetIndex`].
pub const USER_PRESET_INDEX_VERSION: u32 = 1;
/// Environment variable overriding the native/Android directory holding user-saved presets.
pub const USER_PATCHES_DIR_ENV: &str = "TONARACK_USER_PATCHES_DIR";
/// Maximum character count accepted for a user preset display name.
const MAX_PRESET_NAME_CHARS: usize = 64;
/// Fallback preset title used when no active patch name or custom input is supplied.
pub const DEFAULT_UNTITLED_PATCH_NAME: &str = "Untitled Patch";
/// Default BPM used when a state has not yet inserted [`GlobalSettings`].
const DEFAULT_META_BPM: f32 = 120.0;
/// Duration (seconds) that save/delete confirmation text remains visible on the top bar.
pub const STATUS_TOAST_DURATION_SECS: f64 = 2.6;
/// Prefix storing a direct user-preset load target inside [`super::events::LoadGraphEvent`].
pub const USER_PRESET_URI_PREFIX: &str = "preset://";

#[cfg(not(target_arch = "wasm32"))]
const INDEX_FILENAME: &str = "index.json";
#[cfg(not(target_arch = "wasm32"))]
const APP_SUBDIR_NAME: &str = "tona";
#[cfg(not(target_arch = "wasm32"))]
const PRESETS_SUBDIR_NAME: &str = "presets";

#[cfg(target_arch = "wasm32")]
const WEB_INDEX_STORAGE_KEY: &str = "tona_user_presets_index_v1";
#[cfg(target_arch = "wasm32")]
const WEB_ENTRY_STORAGE_PREFIX: &str = "tona_user_preset_v1_";

/// Strongly typed metadata for one user-saved preset displayed in `Preset Library`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UserSavedPresetMeta {
    /// Stable UUID identifier (`<id>.json` on native, `tona_user_preset_v1_<id>` on web).
    pub id: String,
    /// Human-readable display title shown on the preset card.
    pub name: String,
    /// Number of graph modules stored in the patch.
    pub node_count: usize,
    /// Number of patch cables stored in the patch.
    pub wire_count: usize,
    /// Tempo stored in tenths of BPM (`1200` == `120.0 BPM`) for lossless `Eq`.
    pub bpm_tenths: u32,
    /// Unix epoch timestamp (seconds) when the preset was saved.
    pub saved_epoch_secs: u64,
}

impl UserSavedPresetMeta {
    /// Formats a concise card subtitle (e.g. `"Saved · 18 modules · 120 BPM"`).
    #[must_use]
    pub fn subtitle(&self) -> String {
        let bpm_whole = self.bpm_tenths / 10;
        let bpm_frac = self.bpm_tenths % 10;
        let mod_word = if self.node_count == 1 {
            "module"
        } else {
            "modules"
        };
        if bpm_frac == 0 {
            format!("Saved · {} {mod_word} · {bpm_whole} BPM", self.node_count)
        } else {
            format!(
                "Saved · {} {mod_word} · {bpm_whole}.{bpm_frac} BPM",
                self.node_count
            )
        }
    }

    /// Returns the `preset://<id>` URI passed to [`super::events::LoadGraphEvent`].
    #[must_use]
    pub fn load_uri(&self) -> String {
        format!("{USER_PRESET_URI_PREFIX}{}", self.id)
    }
}

/// On-disk / `localStorage` manifest listing all user-saved presets (newest first).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UserSavedPresetIndex {
    /// Schema version (`USER_PRESET_INDEX_VERSION`).
    pub version: u32,
    /// Saved presets ordered newest first.
    pub entries: Vec<UserSavedPresetMeta>,
}

impl Default for UserSavedPresetIndex {
    fn default() -> Self {
        Self {
            version: USER_PRESET_INDEX_VERSION,
            entries: Vec::new(),
        }
    }
}

/// Live Bevy resource mirroring the user's saved preset catalog.
#[derive(Resource, Clone, Debug, Default)]
pub struct UserPresetLibrary {
    /// Saved presets ordered newest first.
    pub entries: Vec<UserSavedPresetMeta>,
}

impl UserPresetLibrary {
    /// Loads the persisted index from disk or `localStorage`.
    #[must_use]
    pub fn load_from_storage() -> Self {
        let index = load_user_preset_index();
        Self {
            entries: index.entries,
        }
    }
}

/// Tracks the human-readable base title of the currently loaded factory or saved preset.
#[derive(Resource, Clone, Debug)]
pub struct ActivePatchTitle(pub String);

impl Default for ActivePatchTitle {
    fn default() -> Self {
        Self(DEFAULT_UNTITLED_PATCH_NAME.to_string())
    }
}

/// Visual severity tier for [`PersistenceStatusToast`] messages in `TopPanel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusToastSeverity {
    /// Routine confirmation or progress notice.
    #[default]
    Info,
    /// Connection rejection, invalid-cable prune, or persistence error.
    Warning,
}

/// Transient top-bar toast confirmation timer (auto-hides [`crate::ui::top_panel::RenderProgressText`]).
#[derive(Resource, Clone, Debug, Default)]
pub struct PersistenceStatusToast {
    /// Message currently displayed, paired with `Time::elapsed_secs_f64()` when posted.
    pub active: Option<(String, f64)>,
    /// Visual severity tier controlling `TopPanel` toast text color.
    pub severity: StatusToastSeverity,
}

impl PersistenceStatusToast {
    /// Posts a warning-styled status toast message timestamped at `now`.
    pub fn set_warning(&mut self, message: String, now: f64) {
        self.active = Some((message, now));
        self.severity = StatusToastSeverity::Warning;
    }
}

/// Posts a transient top-bar status message into [`PersistenceStatusToast`].
pub(crate) fn set_status_toast(
    toast: Option<&mut PersistenceStatusToast>,
    time: Option<&Time>,
    message: String,
) {
    if let Some(toast_res) = toast {
        let now = time.map_or(0.0, Time::elapsed_secs_f64);
        toast_res.active = Some((message, now));
        toast_res.severity = StatusToastSeverity::Info;
    }
}

/// Retains only index entries with safe identifiers whose backing payload still exists.
pub(crate) fn retain_valid_preset_index_entries<F>(
    entries: &mut Vec<UserSavedPresetMeta>,
    mut has_payload: F,
) where
    F: FnMut(&str) -> bool,
{
    entries.retain(|e| is_safe_preset_id(&e.id) && has_payload(&e.id));
}

/// Writes a preset payload followed by the index, rolling back the payload if the index write fails.
#[cfg(any(target_arch = "wasm32", test))]
fn persist_preset_with_rollback<WriteEntry, WriteIndex, RollbackEntry>(
    write_entry: WriteEntry,
    write_index: WriteIndex,
    rollback_entry: RollbackEntry,
) -> Result<(), String>
where
    WriteEntry: FnOnce() -> Result<(), String>,
    WriteIndex: FnOnce() -> Result<(), String>,
    RollbackEntry: FnOnce(),
{
    write_entry()?;
    if let Err(index_err) = write_index() {
        rollback_entry();
        return Err(index_err);
    }
    Ok(())
}

/// Event requesting that a saved user preset be removed from [`UserPresetLibrary`].
#[derive(Event, Clone, Debug)]
pub struct DeleteUserPresetEvent(pub String);
impl bevy::ecs::message::Message for DeleteUserPresetEvent {}

#[derive(Serialize)]
struct SavedPresetDocument<'a> {
    name: &'a str,
    version: &'a str,
    data: &'a TonaRackState,
}

/// Sanitizes a candidate user preset display name, trimming whitespace and control characters.
#[must_use]
pub fn sanitize_preset_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PRESET_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Generates a clean, non-colliding sequential title (`"<base> 1"`, `"<base> 2"`, ...).
#[must_use]
pub fn next_saved_preset_name(base_title: &str, existing: &[UserSavedPresetMeta]) -> String {
    let raw_base =
        sanitize_preset_name(base_title).unwrap_or_else(|| DEFAULT_UNTITLED_PATCH_NAME.to_string());
    let stem = strip_trailing_save_number(&raw_base);
    let mut idx: u32 = 1;
    loop {
        let candidate = format!("{stem} {idx}");
        let taken = existing
            .iter()
            .any(|e| e.name.eq_ignore_ascii_case(&candidate));
        if !taken {
            return candidate;
        }
        idx = idx.saturating_add(1);
    }
}

fn strip_trailing_save_number(name: &str) -> &str {
    if let Some((prefix, suffix)) = name.rsplit_once(' ')
        && !prefix.trim().is_empty()
        && !suffix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit())
    {
        prefix.trim_end()
    } else {
        name
    }
}

fn is_safe_preset_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_PRESET_NAME_CHARS
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn current_epoch_secs() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        let ms = js_sys::Date::now();
        if ms.is_finite() && ms > 0.0 {
            (ms / 1000.0) as u64
        } else {
            0
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs(),
            Err(err) => {
                warn!("System clock precedes UNIX_EPOCH: {err}");
                0
            }
        }
    }
}

fn extract_bpm_tenths(state: &TonaRackState, fallback_bpm: Option<f32>) -> u32 {
    let bpm = state
        .get_global::<GlobalSettings>()
        .map(|g| g.bpm)
        .filter(|b| b.is_finite() && *b > 0.0)
        .or_else(|| fallback_bpm.filter(|b| b.is_finite() && *b > 0.0))
        .unwrap_or(DEFAULT_META_BPM);
    (bpm * 10.0).round().clamp(200.0, 3000.0) as u32
}

#[cfg(not(target_arch = "wasm32"))]
fn non_empty_env_path(key: &str) -> Option<std::path::PathBuf> {
    let val = std::env::var_os(key)?;
    if val.is_empty() {
        return None;
    }
    let path = std::path::PathBuf::from(val);
    (!path.as_os_str().is_empty()).then_some(path)
}

/// Resolves the native/Android directory used to store user-saved presets.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn resolve_native_user_presets_dir() -> Option<std::path::PathBuf> {
    if let Some(explicit) = non_empty_env_path(USER_PATCHES_DIR_ENV) {
        return Some(explicit);
    }
    #[cfg(target_os = "windows")]
    if let Some(appdata) = non_empty_env_path("APPDATA") {
        return Some(appdata.join(APP_SUBDIR_NAME).join(PRESETS_SUBDIR_NAME));
    }
    if let Some(xdg) = non_empty_env_path("XDG_DATA_HOME") {
        return Some(xdg.join(APP_SUBDIR_NAME).join(PRESETS_SUBDIR_NAME));
    }
    if let Some(home) = non_empty_env_path("HOME") {
        #[cfg(target_os = "macos")]
        {
            return Some(
                home.join("Library")
                    .join("Application Support")
                    .join(APP_SUBDIR_NAME)
                    .join(PRESETS_SUBDIR_NAME),
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Some(
                home.join(".local")
                    .join("share")
                    .join(APP_SUBDIR_NAME)
                    .join(PRESETS_SUBDIR_NAME),
            );
        }
    }
    None
}

/// Loads [`UserSavedPresetIndex`] from a specific directory (also used directly by unit tests).
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn load_user_preset_index_from_dir(dir: &std::path::Path) -> UserSavedPresetIndex {
    let index_path = dir.join(INDEX_FILENAME);
    if !index_path.exists() {
        return UserSavedPresetIndex::default();
    }
    let raw = match std::fs::read_to_string(&index_path) {
        Ok(s) => s,
        Err(err) => {
            warn!(
                "Failed reading user preset index {}: {err}",
                index_path.display()
            );
            return UserSavedPresetIndex::default();
        }
    };
    match serde_json::from_str::<UserSavedPresetIndex>(&raw) {
        Ok(mut idx) => {
            retain_valid_preset_index_entries(&mut idx.entries, |id| {
                dir.join(format!("{id}.json")).exists()
            });
            idx
        }
        Err(err) => {
            warn!(
                "Failed parsing user preset index {}: {err}",
                index_path.display()
            );
            UserSavedPresetIndex::default()
        }
    }
}

/// Saves `state` into `dir` as a named user preset, updating `index.json` atomically.
///
/// # Errors
///
/// Returns an error if creating `dir`, serializing JSON, or writing the preset or index file fails.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_user_preset_in_dir(
    dir: &std::path::Path,
    name: &str,
    state: &TonaRackState,
    fallback_bpm: Option<f32>,
) -> Result<UserSavedPresetMeta, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Failed creating presets directory {}: {e}", dir.display()))?;
    let clean_name =
        sanitize_preset_name(name).unwrap_or_else(|| DEFAULT_UNTITLED_PATCH_NAME.to_string());
    let mut index = load_user_preset_index_from_dir(dir);
    let existing_id = index
        .entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(&clean_name))
        .map(|e| e.id.clone());
    let id = existing_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let doc = SavedPresetDocument {
        name: &clean_name,
        version: env!("CARGO_PKG_VERSION"),
        data: state,
    };
    let patch_json = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("Failed serializing preset '{clean_name}': {e}"))?;
    let patch_path = dir.join(format!("{id}.json"));
    super::save::write_json_to_file_checked(&patch_path, &patch_json)?;

    let meta = UserSavedPresetMeta {
        id: id.clone(),
        name: clean_name,
        node_count: state.nodes.len(),
        wire_count: state.wires.len(),
        bpm_tenths: extract_bpm_tenths(state, fallback_bpm),
        saved_epoch_secs: current_epoch_secs(),
    };
    index.entries.retain(|e| e.id != id);
    index.entries.insert(0, meta.clone());
    index.version = USER_PRESET_INDEX_VERSION;

    let index_json = serde_json::to_string_pretty(&index)
        .map_err(|e| format!("Failed serializing preset index: {e}"))?;
    super::save::write_json_to_file_checked(&dir.join(INDEX_FILENAME), &index_json)?;
    Ok(meta)
}

/// Reads a saved preset's JSON document from `dir` by ID, enforcing [`super::load::MAX_PATCH_JSON_BYTES`].
///
/// # Errors
///
/// Returns an error if `id` is malformed, the file cannot be opened, or the payload exceeds the size limit.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_user_preset_json_from_dir(dir: &std::path::Path, id: &str) -> Result<String, String> {
    if !is_safe_preset_id(id) {
        return Err(format!("Rejected malformed preset identifier '{id}'"));
    }
    let path = dir.join(format!("{id}.json"));
    let file = std::fs::File::open(&path)
        .map_err(|e| format!("Failed opening saved preset {}: {e}", path.display()))?;
    super::load::read_bounded_patch_reader(
        file,
        &path.to_string_lossy(),
        super::load::MAX_PATCH_JSON_BYTES,
    )
}

/// Deletes a saved preset from `dir` and updates `index.json` atomically.
///
/// # Errors
///
/// Returns an error if `id` is malformed or writing the updated `index.json` fails.
#[cfg(not(target_arch = "wasm32"))]
pub fn delete_user_preset_in_dir(
    dir: &std::path::Path,
    id: &str,
) -> Result<UserSavedPresetIndex, String> {
    if !is_safe_preset_id(id) {
        return Err(format!("Rejected malformed preset identifier '{id}'"));
    }
    let mut index = load_user_preset_index_from_dir(dir);
    index.entries.retain(|e| e.id != id);
    let patch_path = dir.join(format!("{id}.json"));
    if patch_path.exists()
        && let Err(err) = std::fs::remove_file(&patch_path)
    {
        warn!(
            "Failed removing saved preset file {}: {err}",
            patch_path.display()
        );
    }
    if dir.exists() {
        let index_json = serde_json::to_string_pretty(&index)
            .map_err(|e| format!("Failed serializing preset index: {e}"))?;
        super::save::write_json_to_file_checked(&dir.join(INDEX_FILENAME), &index_json)?;
    }
    Ok(index)
}

/// Loads [`UserSavedPresetIndex`] from the platform storage backend.
#[must_use]
pub fn load_user_preset_index() -> UserSavedPresetIndex {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(dir) = resolve_native_user_presets_dir() else {
            warn!("User presets directory unavailable; set {USER_PATCHES_DIR_ENV} or HOME");
            return UserSavedPresetIndex::default();
        };
        load_user_preset_index_from_dir(&dir)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let Some(storage) = open_web_local_storage() else {
            return UserSavedPresetIndex::default();
        };
        let raw = match storage.get_item(WEB_INDEX_STORAGE_KEY) {
            Ok(Some(s)) if !s.trim().is_empty() => s,
            Ok(_) => return UserSavedPresetIndex::default(),
            Err(err) => {
                warn!("Failed reading localStorage '{WEB_INDEX_STORAGE_KEY}': {err:?}");
                return UserSavedPresetIndex::default();
            }
        };
        match serde_json::from_str::<UserSavedPresetIndex>(&raw) {
            Ok(mut idx) => {
                retain_valid_preset_index_entries(&mut idx.entries, |id| {
                    let key = format!("{WEB_ENTRY_STORAGE_PREFIX}{id}");
                    match storage.get_item(&key) {
                        Ok(Some(v)) => !v.trim().is_empty(),
                        Ok(None) => false,
                        Err(err) => {
                            warn!("Failed checking localStorage payload '{key}': {err:?}");
                            false
                        }
                    }
                });
                idx
            }
            Err(err) => {
                warn!("Failed parsing localStorage '{WEB_INDEX_STORAGE_KEY}': {err}");
                UserSavedPresetIndex::default()
            }
        }
    }
}

/// Saves `state` as a user preset in the platform storage backend.
///
/// # Errors
///
/// Returns an error if the platform storage backend is unavailable, serialization fails, or writing fails.
pub fn save_user_preset(
    name: &str,
    state: &TonaRackState,
    fallback_bpm: Option<f32>,
) -> Result<UserSavedPresetMeta, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = resolve_native_user_presets_dir().ok_or_else(|| {
            format!("User presets directory unavailable; set {USER_PATCHES_DIR_ENV} or HOME")
        })?;
        save_user_preset_in_dir(&dir, name, state, fallback_bpm)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let storage = open_web_local_storage()
            .ok_or_else(|| "Browser localStorage unavailable".to_string())?;
        let clean_name =
            sanitize_preset_name(name).unwrap_or_else(|| DEFAULT_UNTITLED_PATCH_NAME.to_string());
        let mut index = load_user_preset_index();
        let existing_id = index
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(&clean_name))
            .map(|e| e.id.clone());
        let is_overwrite = existing_id.is_some();
        let id = existing_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let doc = SavedPresetDocument {
            name: &clean_name,
            version: env!("CARGO_PKG_VERSION"),
            data: state,
        };
        let patch_json = serde_json::to_string(&doc)
            .map_err(|e| format!("Failed serializing preset '{clean_name}': {e}"))?;
        let entry_key = format!("{WEB_ENTRY_STORAGE_PREFIX}{id}");
        let previous_payload = if is_overwrite {
            match storage.get_item(&entry_key) {
                Ok(v) => v,
                Err(err) => {
                    warn!("Failed reading previous localStorage payload '{entry_key}': {err:?}");
                    None
                }
            }
        } else {
            None
        };

        let meta = UserSavedPresetMeta {
            id: id.clone(),
            name: clean_name.clone(),
            node_count: state.nodes.len(),
            wire_count: state.wires.len(),
            bpm_tenths: extract_bpm_tenths(state, fallback_bpm),
            saved_epoch_secs: current_epoch_secs(),
        };
        index.entries.retain(|e| e.id != id);
        index.entries.insert(0, meta.clone());
        index.version = USER_PRESET_INDEX_VERSION;
        let index_json = serde_json::to_string(&index)
            .map_err(|e| format!("Failed serializing preset index: {e}"))?;

        persist_preset_with_rollback(
            || {
                storage.set_item(&entry_key, &patch_json).map_err(|e| {
                    format!("Failed storing preset '{clean_name}' in localStorage: {e:?}")
                })
            },
            || {
                storage
                    .set_item(WEB_INDEX_STORAGE_KEY, &index_json)
                    .map_err(|e| format!("Failed updating preset index in localStorage: {e:?}"))
            },
            || match previous_payload {
                Some(prev) => {
                    if let Err(rb_err) = storage.set_item(&entry_key, &prev) {
                        warn!("Failed restoring localStorage payload '{entry_key}': {rb_err:?}");
                    }
                }
                None => {
                    if let Err(rb_err) = storage.remove_item(&entry_key) {
                        warn!(
                            "Failed rolling back orphan localStorage key '{entry_key}': {rb_err:?}"
                        );
                    }
                }
            },
        )?;
        Ok(meta)
    }
}

/// Reads a saved preset JSON payload by ID from the platform storage backend.
///
/// # Errors
///
/// Returns an error if `id` is malformed, storage is unavailable, the preset is missing, or it exceeds the size limit.
pub fn read_user_preset_json(id: &str) -> Result<String, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = resolve_native_user_presets_dir().ok_or_else(|| {
            format!("User presets directory unavailable; set {USER_PATCHES_DIR_ENV} or HOME")
        })?;
        read_user_preset_json_from_dir(&dir, id)
    }
    #[cfg(target_arch = "wasm32")]
    {
        if !is_safe_preset_id(id) {
            return Err(format!("Rejected malformed preset identifier '{id}'"));
        }
        let storage = open_web_local_storage()
            .ok_or_else(|| "Browser localStorage unavailable".to_string())?;
        let key = format!("{WEB_ENTRY_STORAGE_PREFIX}{id}");
        let raw = storage
            .get_item(&key)
            .map_err(|e| format!("Failed reading saved preset '{id}': {e:?}"))?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("Saved preset '{id}' not found"))?;
        if raw.len() > super::load::MAX_PATCH_JSON_BYTES {
            return Err(format!(
                "Saved preset '{id}' exceeds maximum allowed size of {} bytes",
                super::load::MAX_PATCH_JSON_BYTES
            ));
        }
        Ok(raw)
    }
}

/// Deletes a saved preset by ID from the platform storage backend and returns the updated index.
///
/// # Errors
///
/// Returns an error if `id` is malformed, storage is unavailable, or persisting the updated index fails.
pub fn delete_user_preset(id: &str) -> Result<UserSavedPresetIndex, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = resolve_native_user_presets_dir().ok_or_else(|| {
            format!("User presets directory unavailable; set {USER_PATCHES_DIR_ENV} or HOME")
        })?;
        delete_user_preset_in_dir(&dir, id)
    }
    #[cfg(target_arch = "wasm32")]
    {
        if !is_safe_preset_id(id) {
            return Err(format!("Rejected malformed preset identifier '{id}'"));
        }
        let storage = open_web_local_storage()
            .ok_or_else(|| "Browser localStorage unavailable".to_string())?;
        let mut index = load_user_preset_index();
        index.entries.retain(|e| e.id != id);
        let key = format!("{WEB_ENTRY_STORAGE_PREFIX}{id}");
        if let Err(err) = storage.remove_item(&key) {
            warn!("Failed removing localStorage key '{key}': {err:?}");
        }
        let index_json = serde_json::to_string(&index)
            .map_err(|e| format!("Failed serializing preset index: {e}"))?;
        storage
            .set_item(WEB_INDEX_STORAGE_KEY, &index_json)
            .map_err(|e| format!("Failed writing preset index: {e:?}"))?;
        Ok(index)
    }
}

#[cfg(target_arch = "wasm32")]
fn open_web_local_storage() -> Option<web_sys::Storage> {
    let window = web_sys::window()?;
    match window.local_storage() {
        Ok(Some(s)) => Some(s),
        Ok(None) => {
            warn!("Browser localStorage returned None");
            None
        }
        Err(err) => {
            warn!("Failed accessing browser localStorage: {err:?}");
            None
        }
    }
}

/// Bevy system processing [`DeleteUserPresetEvent`] and updating [`UserPresetLibrary`].
pub fn delete_user_preset_system(
    mut events: MessageReader<DeleteUserPresetEvent>,
    mut library: ResMut<UserPresetLibrary>,
    mut toast: Option<ResMut<PersistenceStatusToast>>,
    time: Option<Res<Time>>,
) {
    for ev in events.read() {
        let removed_name = library
            .entries
            .iter()
            .find(|e| e.id == ev.0)
            .map(|e| e.name.clone());
        match delete_user_preset(&ev.0) {
            Ok(updated) => {
                library.entries = updated.entries;
                if let Some(name) = removed_name {
                    set_status_toast(
                        toast.as_deref_mut(),
                        time.as_deref(),
                        format!("Deleted: {name}"),
                    );
                }
            }
            Err(err) => {
                error!("Failed deleting saved preset '{}': {err}", ev.0);
                set_status_toast(
                    toast.as_deref_mut(),
                    time.as_deref(),
                    format!("Delete failed: {err}"),
                );
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn test_user_preset_save_list_read_overwrite_and_delete_roundtrip() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("presets");
        assert_eq!(load_user_preset_index_from_dir(&dir).entries.len(), 0);

        let mut registry = crate::core::module::ModuleRegistry::default();
        crate::register_default_modules(&mut registry);
        let state = crate::ui::library::Preset::BassFace.build_state(&registry);
        let expected_nodes = state.nodes.len();
        let expected_wires = state.wires.len();

        let auto_1 = next_saved_preset_name("Bass Face", &[]);
        assert_eq!(auto_1, "Bass Face 1");
        let meta_1 =
            save_user_preset_in_dir(&dir, &auto_1, &state, Some(128.0)).expect("save preset 1");
        assert_eq!(meta_1.name, "Bass Face 1");
        assert_eq!(meta_1.node_count, expected_nodes);
        assert_eq!(meta_1.wire_count, expected_wires);

        let idx_after_1 = load_user_preset_index_from_dir(&dir);
        assert_eq!(idx_after_1.entries.len(), 1);
        let auto_2 = next_saved_preset_name(&meta_1.name, &idx_after_1.entries);
        assert_eq!(auto_2, "Bass Face 2");

        let meta_2 = save_user_preset_in_dir(&dir, "My Custom Lead", &state, Some(135.5))
            .expect("save preset 2");
        assert_eq!(meta_2.name, "My Custom Lead");
        let idx_after_2 = load_user_preset_index_from_dir(&dir);
        assert_eq!(idx_after_2.entries.len(), 2);
        assert_eq!(idx_after_2.entries[0].id, meta_2.id, "Newest first");

        // Saving with the same title updates in place rather than duplicating.
        let meta_2b = save_user_preset_in_dir(&dir, "my custom lead", &state, Some(140.0))
            .expect("overwrite same title");
        assert_eq!(meta_2b.id, meta_2.id);
        assert_eq!(load_user_preset_index_from_dir(&dir).entries.len(), 2);

        // Full JSON parse + integrity check roundtrip.
        let json = read_user_preset_json_from_dir(&dir, &meta_2b.id).expect("read saved json");
        let (reloaded, title) =
            super::super::load::parse_state_json_with_title(&json, &registry).expect("parse json");
        assert_eq!(title.as_deref(), Some("my custom lead"));
        assert_eq!(reloaded.nodes.len(), expected_nodes);
        assert_eq!(reloaded.wires.len(), expected_wires);

        // Path traversal / malformed ID rejection.
        assert!(read_user_preset_json_from_dir(&dir, "../etc/passwd").is_err());
        assert!(delete_user_preset_in_dir(&dir, "../etc/passwd").is_err());

        // Delete removes file and updates index cleanly.
        let after_del = delete_user_preset_in_dir(&dir, &meta_2b.id).expect("delete preset 2");
        assert_eq!(after_del.entries.len(), 1);
        assert_eq!(after_del.entries[0].id, meta_1.id);
        assert!(!dir.join(format!("{}.json", meta_2b.id)).exists());
    }

    #[test]
    fn test_retain_valid_index_entries_filters_orphans_and_malformed_ids() {
        let mut entries = vec![
            UserSavedPresetMeta {
                id: "valid-present-1".to_string(),
                name: "Valid".to_string(),
                node_count: 1,
                wire_count: 0,
                bpm_tenths: 1200,
                saved_epoch_secs: 1,
            },
            UserSavedPresetMeta {
                id: "orphan-missing-2".to_string(),
                name: "Orphan".to_string(),
                node_count: 1,
                wire_count: 0,
                bpm_tenths: 1200,
                saved_epoch_secs: 2,
            },
            UserSavedPresetMeta {
                id: "../escape".to_string(),
                name: "Traversal".to_string(),
                node_count: 1,
                wire_count: 0,
                bpm_tenths: 1200,
                saved_epoch_secs: 3,
            },
        ];

        retain_valid_preset_index_entries(&mut entries, |id| id == "valid-present-1");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "valid-present-1");
    }

    #[test]
    fn test_persist_preset_with_rollback_reverts_entry_when_index_write_fails() {
        let store = std::cell::RefCell::new(std::collections::HashMap::<String, String>::new());
        let res = persist_preset_with_rollback(
            || {
                let prev = store
                    .borrow_mut()
                    .insert("entry_1".to_string(), "{\"patch\":1}".to_string());
                assert!(prev.is_none());
                Ok(())
            },
            || Err("QuotaExceededError".to_string()),
            || {
                let removed = store.borrow_mut().remove("entry_1");
                assert!(removed.is_some());
            },
        );
        let err = res.expect_err("Index write failure must return an error");
        assert!(
            err.contains("QuotaExceededError"),
            "Unexpected error returned: {err}"
        );
        assert!(
            !store.borrow().contains_key("entry_1"),
            "Orphaned entry must be rolled back when index persistence fails"
        );
    }

    #[test]
    fn test_delete_user_preset_system_surfaces_error_to_toast() {
        let mut app = App::new();
        app.add_message::<DeleteUserPresetEvent>()
            .init_resource::<UserPresetLibrary>()
            .init_resource::<PersistenceStatusToast>()
            .add_systems(Update, delete_user_preset_system);

        let msg_id = app
            .world_mut()
            .write_message(DeleteUserPresetEvent("../bad-id".to_string()));
        assert!(msg_id.is_some());
        app.update();

        let toast = app.world().resource::<PersistenceStatusToast>();
        let (msg, _) = toast
            .active
            .as_ref()
            .expect("Delete failure must surface in PersistenceStatusToast");
        assert!(
            msg.starts_with("Delete failed:"),
            "Unexpected toast message: {msg}"
        );
    }
}
