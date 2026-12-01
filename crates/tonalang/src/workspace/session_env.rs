//! Ephemeral & Session-Local Workspace Environment (`TonaSessionEnv`).
//!
//! Tracks live runtime state that belongs right next to `main.tona` in `<storage_dir>/workspace/session_env.json`
//! and in `VIBE_*` environment variables — such as current playhead position (`playhead_beat`, `playhead_bar`),
//! transport state (`is_playing`), active section, focused track/file, cursor byte offset, cue/solo playhead,
//! and loop region — **without** polluting `.tona` source files or creating `jj` (`TonaJjRepo`) commits.

use alloc::{collections::BTreeMap, format, string::String};

use serde::{Deserialize, Serialize};

/// Canonical filename for the sidecar session environment file inside `<storage_dir>/workspace/`.
pub const SESSION_ENV_FILENAME: &str = "session_env.json";

/// Environment variable name for the current playhead position in beats (`f64`).
pub const ENV_TONA_PLAYHEAD_BEAT: &str = "TONA_PLAYHEAD_BEAT";
/// Environment variable name for the current 1-based playhead bar (`f64`).
pub const ENV_TONA_PLAYHEAD_BAR: &str = "TONA_PLAYHEAD_BAR";
/// Environment variable name for whether transport playback is active (`"1"` / `"0"` or `"true"` / `"false"`).
pub const ENV_TONA_IS_PLAYING: &str = "TONA_IS_PLAYING";
/// Environment variable name for the active or queued section name (e.g. `"intro"`, `"drop"`).
pub const ENV_TONA_ACTIVE_SECTION: &str = "TONA_ACTIVE_SECTION";
/// Environment variable name for the currently selected instrument/track identifier.
pub const ENV_TONA_ACTIVE_TRACK_ID: &str = "TONA_ACTIVE_TRACK_ID";
/// Environment variable name for the currently open `.tona` file tab (e.g. `"main.tona"`, `"tracks/sub.tona"`).
pub const ENV_TONA_ACTIVE_TRACK_FILE: &str = "TONA_ACTIVE_TRACK_FILE";
/// Environment variable name for the active code editor cursor byte offset (`usize`).
pub const ENV_TONA_CURSOR_BYTE: &str = "TONA_CURSOR_BYTE";
/// Environment variable name for the private `FreeCueSolo` (`Outputs 3/4`) playhead beat (`f64`).
pub const ENV_TONA_CUE_SOLO_BEAT: &str = "TONA_CUE_SOLO_BEAT";
/// Environment variable name for the collaboration sync participation mode (`"global_lockstep"` or `"free_cue_solo"`).
pub const ENV_TONA_SYNC_MODE: &str = "TONA_SYNC_MODE";
/// Environment variable name for the active loop start position in beats (`f64`).
pub const ENV_TONA_LOOP_START_BEAT: &str = "TONA_LOOP_START_BEAT";
/// Environment variable name for the active loop end position in beats (`f64`).
pub const ENV_TONA_LOOP_END_BEAT: &str = "TONA_LOOP_END_BEAT";
/// Environment variable name for whether arrangement loop wrap is enabled (`"true"` / `"false"`).
pub const ENV_TONA_LOOP_ENABLED: &str = "TONA_LOOP_ENABLED";

const DEFAULT_BEATS_PER_BAR: f64 = 4.0;
const DEFAULT_LOOP_END_BEAT: f64 = 16.0;
const DEFAULT_ACTIVE_TRACK_FILE: &str = "main.tona";
const DEFAULT_SYNC_MODE: &str = "global_lockstep";

const fn default_playhead_bar() -> f64 {
    1.0
}

const fn default_loop_end_beat() -> f64 {
    DEFAULT_LOOP_END_BEAT
}

fn default_active_track_file() -> String {
    String::from(DEFAULT_ACTIVE_TRACK_FILE)
}

fn default_sync_mode() -> String {
    String::from(DEFAULT_SYNC_MODE)
}

/// Non-`jj` runtime session state persisted alongside `workspace/main.tona` in `workspace/session_env.json`
/// and projected into `VIBE_*` environment variables for CLI, renderer, and `@Agent` tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonaSessionEnv {
    /// Current playhead position in musical beats (`0.0`-based).
    #[serde(default)]
    pub playhead_beat: f64,
    /// Current playhead position in 1-based bars (`1.0 + playhead_beat / 4.0`).
    #[serde(default = "default_playhead_bar")]
    pub playhead_bar: f64,
    /// Whether transport playback is currently running.
    #[serde(default)]
    pub is_playing: bool,
    /// Name of the active section at the playhead (without leading `#`), if any.
    #[serde(default)]
    pub active_section: Option<String>,
    /// Currently selected track/instrument identifier in the Studio UI, if any.
    #[serde(default)]
    pub active_track_id: Option<String>,
    /// Currently focused `.tona` file path relative to the workspace root (`"main.tona"` or `"tracks/<stem>.tona"`).
    #[serde(default = "default_active_track_file")]
    pub active_track_file: String,
    /// Current byte offset of the text cursor in the active `.tona` editor buffer.
    #[serde(default)]
    pub cursor_byte_offset: usize,
    /// Current playhead beat of the isolated `FreeCueSolo` (`Outputs 3/4`) cue bus.
    #[serde(default)]
    pub cue_solo_beat: f64,
    /// Active sync participation mode (`"global_lockstep"` or `"free_cue_solo"`).
    #[serde(default = "default_sync_mode")]
    pub sync_mode: String,
    /// Loop region start beat.
    #[serde(default)]
    pub loop_start_beat: f64,
    /// Loop region end beat.
    #[serde(default = "default_loop_end_beat")]
    pub loop_end_beat: f64,
    /// Whether loop region wrapping is active.
    #[serde(default)]
    pub loop_enabled: bool,
    /// Unix timestamp in milliseconds when this session state was last updated.
    #[serde(default)]
    pub updated_unix_ms: u64,
}

impl Default for TonaSessionEnv {
    fn default() -> Self {
        Self {
            playhead_beat: 0.0,
            playhead_bar: 1.0,
            is_playing: false,
            active_section: None,
            active_track_id: None,
            active_track_file: default_active_track_file(),
            cursor_byte_offset: 0,
            cue_solo_beat: 0.0,
            sync_mode: default_sync_mode(),
            loop_start_beat: 0.0,
            loop_end_beat: DEFAULT_LOOP_END_BEAT,
            loop_enabled: false,
            updated_unix_ms: 0,
        }
    }
}

impl TonaSessionEnv {
    /// Constructs a [`TonaSessionEnv`] initialized with transport and loop state.
    #[must_use]
    pub fn with_transport(
        playhead_beat: f64,
        is_playing: bool,
        active_section: Option<String>,
        loop_region_beats: Option<(f64, f64)>,
        loop_enabled: bool,
        updated_unix_ms: u64,
    ) -> Self {
        let (loop_start_beat, loop_end_beat) =
            loop_region_beats.unwrap_or((0.0, DEFAULT_LOOP_END_BEAT));
        let mut env = Self {
            is_playing,
            active_section: active_section.map(|s| String::from(s.trim_start_matches('#'))),
            loop_start_beat,
            loop_end_beat,
            loop_enabled,
            updated_unix_ms,
            ..Self::default()
        };
        env.set_playhead_beat(playhead_beat);
        env
    }

    /// Populates track focus, active `.tona` file, and cue/sync fields on `self`.
    #[must_use]
    pub fn with_focus(
        mut self,
        active_track_id: Option<String>,
        active_track_file: String,
        cue_solo_beat: f64,
        sync_mode: String,
    ) -> Self {
        self.active_track_id = active_track_id;
        self.active_track_file = active_track_file;
        self.cue_solo_beat = cue_solo_beat;
        self.sync_mode = sync_mode;
        self
    }

    /// Updates `playhead_beat` and recomputes the 1-based `playhead_bar`.
    pub fn set_playhead_beat(&mut self, beat: f64) {
        let clamped = if beat.is_finite() && beat >= 0.0 {
            beat
        } else {
            0.0
        };
        self.playhead_beat = clamped;
        self.playhead_bar = 1.0 + (clamped / DEFAULT_BEATS_PER_BAR);
    }

    /// Exports this session state as a canonical map of `VIBE_*` environment variables.
    #[must_use]
    pub fn to_env_vars(&self) -> BTreeMap<String, String> {
        let mut vars = BTreeMap::new();
        vars.insert(
            String::from(ENV_TONA_PLAYHEAD_BEAT),
            format!("{:.4}", self.playhead_beat),
        );
        vars.insert(
            String::from(ENV_TONA_PLAYHEAD_BAR),
            format!("{:.4}", self.playhead_bar),
        );
        vars.insert(
            String::from(ENV_TONA_IS_PLAYING),
            String::from(if self.is_playing { "true" } else { "false" }),
        );
        if let Some(ref sec) = self.active_section
            && !sec.trim().is_empty()
        {
            vars.insert(String::from(ENV_TONA_ACTIVE_SECTION), sec.clone());
        }
        if let Some(ref tid) = self.active_track_id
            && !tid.trim().is_empty()
        {
            vars.insert(String::from(ENV_TONA_ACTIVE_TRACK_ID), tid.clone());
        }
        vars.insert(
            String::from(ENV_TONA_ACTIVE_TRACK_FILE),
            self.active_track_file.clone(),
        );
        vars.insert(
            String::from(ENV_TONA_CURSOR_BYTE),
            format!("{}", self.cursor_byte_offset),
        );
        vars.insert(
            String::from(ENV_TONA_CUE_SOLO_BEAT),
            format!("{:.4}", self.cue_solo_beat),
        );
        vars.insert(String::from(ENV_TONA_SYNC_MODE), self.sync_mode.clone());
        vars.insert(
            String::from(ENV_TONA_LOOP_START_BEAT),
            format!("{:.4}", self.loop_start_beat),
        );
        vars.insert(
            String::from(ENV_TONA_LOOP_END_BEAT),
            format!("{:.4}", self.loop_end_beat),
        );
        vars.insert(
            String::from(ENV_TONA_LOOP_ENABLED),
            String::from(if self.loop_enabled { "true" } else { "false" }),
        );
        vars
    }

    /// Applies any present `VIBE_*` key-value pairs from `vars` onto `self`.
    pub fn apply_env_overrides(&mut self, vars: &BTreeMap<String, String>) {
        if let Some(raw_bar) = vars.get(ENV_TONA_PLAYHEAD_BAR)
            && let Ok(bar) = raw_bar.trim().parse::<f64>()
            && bar.is_finite()
            && bar >= 1.0
        {
            self.set_playhead_beat((bar - 1.0) * DEFAULT_BEATS_PER_BAR);
        }
        if let Some(raw_beat) = vars.get(ENV_TONA_PLAYHEAD_BEAT)
            && let Ok(beat) = raw_beat.trim().parse::<f64>()
            && beat.is_finite()
            && beat >= 0.0
        {
            self.set_playhead_beat(beat);
        }
        if let Some(raw_playing) = vars.get(ENV_TONA_IS_PLAYING) {
            self.is_playing = parse_bool_flag(raw_playing);
        }
        if let Some(sec) = vars.get(ENV_TONA_ACTIVE_SECTION) {
            let trimmed = sec.trim().trim_start_matches('#');
            self.active_section = (!trimmed.is_empty()).then(|| String::from(trimmed));
        }
        if let Some(tid) = vars.get(ENV_TONA_ACTIVE_TRACK_ID) {
            let trimmed = tid.trim();
            self.active_track_id = (!trimmed.is_empty()).then(|| String::from(trimmed));
        }
        if let Some(file) = vars.get(ENV_TONA_ACTIVE_TRACK_FILE) {
            let trimmed = file.trim();
            if !trimmed.is_empty() {
                self.active_track_file = String::from(trimmed);
            }
        }
        if let Some(raw_cursor) = vars.get(ENV_TONA_CURSOR_BYTE)
            && let Ok(cursor) = raw_cursor.trim().parse::<usize>()
        {
            self.cursor_byte_offset = cursor;
        }
        if let Some(raw_cue) = vars.get(ENV_TONA_CUE_SOLO_BEAT)
            && let Ok(cue) = raw_cue.trim().parse::<f64>()
            && cue.is_finite()
            && cue >= 0.0
        {
            self.cue_solo_beat = cue;
        }
        if let Some(mode) = vars.get(ENV_TONA_SYNC_MODE) {
            let trimmed = mode.trim();
            if !trimmed.is_empty() {
                self.sync_mode = String::from(trimmed);
            }
        }
        if let Some(raw_lstart) = vars.get(ENV_TONA_LOOP_START_BEAT)
            && let Ok(lstart) = raw_lstart.trim().parse::<f64>()
            && lstart.is_finite()
            && lstart >= 0.0
        {
            self.loop_start_beat = lstart;
        }
        if let Some(raw_lend) = vars.get(ENV_TONA_LOOP_END_BEAT)
            && let Ok(lend) = raw_lend.trim().parse::<f64>()
            && lend.is_finite()
            && lend > self.loop_start_beat
        {
            self.loop_end_beat = lend;
        }
        if let Some(raw_lenabled) = vars.get(ENV_TONA_LOOP_ENABLED) {
            self.loop_enabled = parse_bool_flag(raw_lenabled);
        }
    }

    /// Formats a concise single-line context summary suitable for `@Agent` Co-Producer prompts.
    #[must_use]
    pub fn format_agent_context_line(&self) -> String {
        let sec = self.active_section.as_deref().unwrap_or("global");
        let track = self.active_track_id.as_deref().unwrap_or("none");
        format!(
            "playhead={:.2} beats (bar {:.2}), playing={}, section={}, active_track={}, file={}, loop={:.1}..{:.1} (enabled={})",
            self.playhead_beat,
            self.playhead_bar,
            self.is_playing,
            sec,
            track,
            self.active_track_file,
            self.loop_start_beat,
            self.loop_end_beat,
            self.loop_enabled,
        )
    }

    /// Overlays any `VIBE_*` variables present in the OS process environment onto `self`.
    #[cfg(feature = "std")]
    pub fn apply_process_env_overrides(&mut self) {
        let keys = [
            ENV_TONA_PLAYHEAD_BEAT,
            ENV_TONA_PLAYHEAD_BAR,
            ENV_TONA_IS_PLAYING,
            ENV_TONA_ACTIVE_SECTION,
            ENV_TONA_ACTIVE_TRACK_ID,
            ENV_TONA_ACTIVE_TRACK_FILE,
            ENV_TONA_CURSOR_BYTE,
            ENV_TONA_CUE_SOLO_BEAT,
            ENV_TONA_SYNC_MODE,
            ENV_TONA_LOOP_START_BEAT,
            ENV_TONA_LOOP_END_BEAT,
            ENV_TONA_LOOP_ENABLED,
        ];
        let mut map = BTreeMap::new();
        for key in keys {
            match std::env::var(key) {
                Ok(val) => {
                    map.insert(String::from(key), val);
                }
                Err(std::env::VarError::NotPresent) => {}
                Err(std::env::VarError::NotUnicode(_)) => {
                    tracing::warn!(key, "Session env override contains invalid UTF-8");
                }
            }
        }
        if !map.is_empty() {
            self.apply_env_overrides(&map);
        }
    }

    /// Returns the canonical path `<storage_dir>/workspace/session_env.json`.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn session_env_file_path(storage_dir: &std::path::Path) -> std::path::PathBuf {
        storage_dir.join("workspace").join(SESSION_ENV_FILENAME)
    }

    /// Atomically writes `self` to `<storage_dir>/workspace/session_env.json` without creating a `jj` commit.
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if directory creation, JSON serialization, or atomic write fails.
    #[cfg(feature = "std")]
    pub fn save_to_workspace_dir(&self, storage_dir: &std::path::Path) -> std::io::Result<()> {
        let ws_dir = storage_dir.join("workspace");
        std::fs::create_dir_all(&ws_dir)?;
        let path = Self::session_env_file_path(storage_dir);
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp_path = ws_dir.join(format!(".{SESSION_ENV_FILENAME}.tmp"));
        std::fs::write(&tmp_path, &bytes)?;
        std::fs::rename(&tmp_path, &path)?;
        Ok(())
    }

    /// Loads `<storage_dir>/workspace/session_env.json` if present and overlays any `VIBE_*` OS env overrides.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn load_from_workspace_dir(storage_dir: &std::path::Path) -> Option<Self> {
        let path = Self::session_env_file_path(storage_dir);
        let mut env = if path.exists() {
            match std::fs::read(&path) {
                Ok(bytes) => match serde_json::from_slice::<Self>(&bytes) {
                    Ok(mut parsed) => {
                        parsed.set_playhead_beat(parsed.playhead_beat);
                        Some(parsed)
                    }
                    Err(err) => {
                        eprintln!(
                            "[TonaSessionEnv::load_from_workspace_dir] Failed to parse '{}': {err}",
                            path.display()
                        );
                        None
                    }
                },
                Err(err) => {
                    eprintln!(
                        "[TonaSessionEnv::load_from_workspace_dir] Failed to read '{}': {err}",
                        path.display()
                    );
                    None
                }
            }
        } else {
            None
        };

        let mut probe = env.clone().unwrap_or_else(Self::default);
        let before = probe.clone();
        probe.apply_process_env_overrides();
        if probe != before {
            env = Some(probe);
        }
        env
    }
}

fn parse_bool_flag(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_env_roundtrip_and_env_vars() {
        let mut env = TonaSessionEnv::default();
        env.set_playhead_beat(12.5);
        env.is_playing = true;
        env.active_section = Some(String::from("drop"));
        env.active_track_id = Some(String::from("sub"));
        env.active_track_file = String::from("tracks/sub.tona");
        env.cursor_byte_offset = 148;
        env.cue_solo_beat = 4.0;
        env.sync_mode = String::from("free_cue_solo");
        env.loop_start_beat = 4.0;
        env.loop_end_beat = 20.0;
        env.loop_enabled = true;

        assert!((env.playhead_bar - 4.125).abs() < 1e-6);

        let vars = env.to_env_vars();
        assert_eq!(
            vars.get(ENV_TONA_PLAYHEAD_BEAT).map(String::as_str),
            Some("12.5000")
        );
        assert_eq!(
            vars.get(ENV_TONA_PLAYHEAD_BAR).map(String::as_str),
            Some("4.1250")
        );
        assert_eq!(
            vars.get(ENV_TONA_IS_PLAYING).map(String::as_str),
            Some("true")
        );
        assert_eq!(
            vars.get(ENV_TONA_ACTIVE_SECTION).map(String::as_str),
            Some("drop")
        );
        assert_eq!(
            vars.get(ENV_TONA_ACTIVE_TRACK_ID).map(String::as_str),
            Some("sub")
        );
        assert_eq!(
            vars.get(ENV_TONA_ACTIVE_TRACK_FILE).map(String::as_str),
            Some("tracks/sub.tona")
        );

        let mut restored = TonaSessionEnv::default();
        restored.apply_env_overrides(&vars);
        assert!((restored.playhead_beat - 12.5).abs() < 1e-4);
        assert!((restored.playhead_bar - 4.125).abs() < 1e-4);
        assert!(restored.is_playing);
        assert_eq!(restored.active_section.as_deref(), Some("drop"));
        assert_eq!(restored.active_track_id.as_deref(), Some("sub"));
        assert_eq!(restored.active_track_file, "tracks/sub.tona");
        assert_eq!(restored.cursor_byte_offset, 148);
        assert!((restored.cue_solo_beat - 4.0).abs() < 1e-4);
        assert_eq!(restored.sync_mode, "free_cue_solo");
        assert!((restored.loop_start_beat - 4.0).abs() < 1e-4);
        assert!((restored.loop_end_beat - 20.0).abs() < 1e-4);
        assert!(restored.loop_enabled);
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_session_env_workspace_sidecar_file_persistence() {
        let tmp_dir = std::env::temp_dir().join("tona_test_session_env_sidecar");
        if tmp_dir.exists() {
            std::fs::remove_dir_all(&tmp_dir).expect("remove stale session_env sidecar dir");
        }

        let mut env = TonaSessionEnv::default();
        env.set_playhead_beat(16.0);
        env.is_playing = true;
        env.active_section = Some(String::from("intro"));
        env.active_track_id = Some(String::from("kick"));
        env.loop_start_beat = 8.0;
        env.loop_end_beat = 24.0;
        env.loop_enabled = true;

        env.save_to_workspace_dir(&tmp_dir)
            .expect("save session_env.json");
        let path = TonaSessionEnv::session_env_file_path(&tmp_dir);
        assert!(path.exists());

        let loaded =
            TonaSessionEnv::load_from_workspace_dir(&tmp_dir).expect("load session_env.json");
        assert!((loaded.playhead_beat - 16.0).abs() < 1e-6);
        assert!((loaded.playhead_bar - 5.0).abs() < 1e-6);
        assert!(loaded.is_playing);
        assert_eq!(loaded.active_section.as_deref(), Some("intro"));
        assert_eq!(loaded.active_track_id.as_deref(), Some("kick"));
        assert!((loaded.loop_start_beat - 8.0).abs() < 1e-6);
        assert!((loaded.loop_end_beat - 24.0).abs() < 1e-6);
        assert!(loaded.loop_enabled);

        std::fs::remove_dir_all(&tmp_dir).expect("cleanup session_env sidecar dir");
    }

    #[cfg(feature = "server")]
    #[test]
    fn test_studio_instance_tracks_playhead_in_session_env_without_jj_commit() {
        use crate::ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance};

        let tmp_dir = std::env::temp_dir().join("tona_test_studio_session_env_no_jj");
        if tmp_dir.exists() {
            std::fs::remove_dir_all(&tmp_dir).expect("remove stale studio session_env dir");
        }

        let instance =
            TonaNativeStudioInstance::new(48_000.0, tmp_dir.clone()).expect("create studio");
        let initial_state = match instance.execute_command(StudioBridgeRequest::GetStudioState) {
            StudioBridgeResponse::DocumentUpdated { studio_state, .. } => {
                studio_state.expect("studio_state present")
            }
            other => panic!("Unexpected response: {other:?}"),
        };
        let initial_jj_ops = initial_state.jj_op_count;

        // Seek playhead to Beat 8.0 (Bar 3.0) and focus tracks/sub.tona
        let seek_resp =
            instance.execute_command(StudioBridgeRequest::SeekToBeat { target_beat: 8.0 });
        assert!(matches!(seek_resp, StudioBridgeResponse::Telemetry { .. }));
        let focus_resp = instance.execute_command(StudioBridgeRequest::FocusWorkspaceFile {
            track_file: String::from("tracks/sub.tona"),
            main_source: None,
        });
        assert!(matches!(
            focus_resp,
            StudioBridgeResponse::WorkspaceUpdated { .. }
        ));

        let after_seek_state = match instance.execute_command(StudioBridgeRequest::GetStudioState) {
            StudioBridgeResponse::DocumentUpdated { studio_state, .. } => {
                studio_state.expect("studio_state present")
            }
            other => panic!("Unexpected response: {other:?}"),
        };
        // Zero JJ commits created by playhead seek or track file focus change!
        assert_eq!(after_seek_state.jj_op_count, initial_jj_ops);
        assert!((after_seek_state.session_env.playhead_beat - 8.0).abs() < 0.05);
        assert!(
            (after_seek_state.session_env.playhead_beat - after_seek_state.current_beat).abs()
                < 1e-6
        );
        assert!((after_seek_state.session_env.playhead_bar - 3.0).abs() < 0.02);
        assert_eq!(
            after_seek_state.session_env.active_track_file,
            "tracks/sub.tona"
        );
        assert!(
            after_seek_state
                .session_env_vars
                .contains_key(ENV_TONA_PLAYHEAD_BEAT)
        );
        assert!(
            after_seek_state
                .session_env_vars
                .contains_key(ENV_TONA_PLAYHEAD_BAR)
        );

        // Verify workspace/session_env.json exists right next to workspace/main.tona
        assert!(tmp_dir.join("workspace").join("main.tona").exists());
        assert!(TonaSessionEnv::session_env_file_path(&tmp_dir).exists());

        // Re-open studio instance on the same directory -> playhead and active track file restore!
        let saved_beat = after_seek_state.session_env.playhead_beat;
        drop(instance);
        let reopened =
            TonaNativeStudioInstance::new(48_000.0, tmp_dir.clone()).expect("reopen studio");
        let reopened_state = match reopened.execute_command(StudioBridgeRequest::GetStudioState) {
            StudioBridgeResponse::DocumentUpdated { studio_state, .. } => {
                studio_state.expect("studio_state present")
            }
            other => panic!("Unexpected response: {other:?}"),
        };
        assert_eq!(reopened_state.jj_op_count, initial_jj_ops);
        assert!((reopened_state.current_beat - saved_beat).abs() < 1e-4);
        assert!((reopened_state.session_env.playhead_beat - saved_beat).abs() < 1e-4);
        assert_eq!(
            reopened_state.session_env.active_track_file,
            "tracks/sub.tona"
        );

        std::fs::remove_dir_all(&tmp_dir).expect("cleanup studio session_env dir");
    }
}
