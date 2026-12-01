use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

/// Audio sample rate supported for device configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DeviceSampleRate {
    #[serde(rename = "44100")]
    Hz44100 = 44100,
    #[default]
    #[serde(rename = "48000")]
    Hz48000 = 48000,
    #[serde(rename = "96000")]
    Hz96000 = 96000,
}

/// Default brand-free studio keymap profile label.
pub const DEFAULT_STUDIO_KEYMAP_PROFILE: &str = "Studio Live";

/// Default local OpenAI-compatible / Ollama endpoint URL.
pub const DEFAULT_LOCAL_AGENT_ENDPOINT_URL: &str = "http://127.0.0.1:11434";

/// Keymap profile preset choices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KeymapProfile {
    Default,
    #[default]
    #[serde(alias = "Studio Live")]
    StudioLive,
    #[serde(alias = "Modular Grid")]
    ModularGrid,
    Vim,
}

/// Device-Local configuration (`device_config.json` / `IndexedDB` `settings:device`).
///
/// Contains audio hardware routing, buffer sizes, sample rate, UI zoom and GPU flags.
/// Never broadcast to peers, stored strictly in local device storage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceConfig {
    pub output_device_id: String,
    pub input_device_id: String,
    pub driver: String,
    pub sample_rate: u32,
    pub buffer_size: u32,
    pub output_channels: usize,
    pub input_channels: usize,
    pub exclusive_mode: bool,
    pub master_monitor_trim_db: f32,
    pub midi_input_devices: Vec<String>,
    pub midi_output_devices: Vec<String>,
    pub enable_mpe: bool,
    pub midi_clock_sync: bool,
    pub midi_cc_learn_table: BTreeMap<String, u32>,
    pub ui_scale_percent: u32,
    pub ui_layout_scale_percent: u32,
    pub high_contrast_oled: bool,
    pub enable_gpu_shader_stage: bool,
    pub fps_cap: u32,
    pub local_storage_path: String,
    pub enable_hardware_acceleration: bool,
    pub sandbox_crash_isolation: bool,
    pub enable_remote_vst_bridge: bool,
    pub vst3_search_path: String,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            output_device_id: String::from("default_output"),
            input_device_id: String::from("default_input"),
            driver: String::from("webAudio"),
            sample_rate: 48000,
            buffer_size: 128,
            output_channels: 2,
            input_channels: 2,
            exclusive_mode: false,
            master_monitor_trim_db: 0.0,
            midi_input_devices: Vec::new(),
            midi_output_devices: Vec::new(),
            enable_mpe: true,
            midi_clock_sync: false,
            midi_cc_learn_table: BTreeMap::new(),
            ui_scale_percent: 100,
            ui_layout_scale_percent: 100,
            high_contrast_oled: false,
            enable_gpu_shader_stage: true,
            fps_cap: 60,
            local_storage_path: String::from("~/.local/share/tona"),
            enable_hardware_acceleration: true,
            sandbox_crash_isolation: true,
            enable_remote_vst_bridge: false,
            vst3_search_path: String::from("/usr/lib/vst3:~/.vst3"),
        }
    }
}

/// User-Local preferences (`user_prefs.json` / `IndexedDB` `settings:user`).
///
/// Contains themes, colors, typography, keybindings, and AI endpoints.
/// Stored in user-local storage and never synced to the shared project DAG.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPrefs {
    pub theme_preset: String,
    pub accent_color: String,
    pub font_size: f32,
    pub editor_ligatures: bool,
    pub editor_minimap: bool,
    pub relative_line_numbers: bool,
    pub active_keymap_profile: String,
    pub key_bindings: BTreeMap<String, String>,
    pub display_name: String,
    pub avatar: String,
    pub agent_endpoint_url: String,
    pub agent_model_name: String,
    pub knob_drag_mode: String,
    pub double_click_reset_to_default: bool,
    pub use_tab_key_navigation: bool,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            theme_preset: String::from("nordicObsidian"),
            accent_color: String::from("#00E5FF"),
            font_size: 13.0,
            editor_ligatures: true,
            editor_minimap: true,
            relative_line_numbers: false,
            active_keymap_profile: String::from(DEFAULT_STUDIO_KEYMAP_PROFILE),
            key_bindings: BTreeMap::new(),
            display_name: String::from("Producer"),
            avatar: String::from("avatar_1"),
            agent_endpoint_url: String::new(),
            agent_model_name: String::from("auto"),
            knob_drag_mode: String::from("verticalLinear"),
            double_click_reset_to_default: true,
            use_tab_key_navigation: true,
        }
    }
}

/// Project-Synced settings (`main.tona` header + `project.json`).
///
/// Synchronized across collaborators over real-time `WebSockets` and jj VCS commits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub bpm: f64,
    pub meter: String,
    pub root: String,
    pub scale: String,
    pub groove: String,
    pub default_launch_quantize: String,
    pub default_quantize_grid: String,
    pub default_audio_warp_mode: String,
    pub project_title: String,
    pub auto_duck_master_on_clip: bool,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            meter: String::from("4/4"),
            root: String::from("C"),
            scale: String::from("minor"),
            groove: String::from("straight"),
            default_launch_quantize: String::from("1/16"),
            default_quantize_grid: String::from("1/16"),
            default_audio_warp_mode: String::from("beats"),
            project_title: String::from("Untitled Project"),
            auto_duck_master_on_clip: false,
        }
    }
}

/// Partitioned Studio Preferences SSOT encompassing all 3 scopes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StudioPreferences {
    pub device: DeviceConfig,
    pub user: UserPrefs,
    pub project: ProjectSettings,
}

impl StudioPreferences {
    #[must_use]
    pub const fn new(device: DeviceConfig, user: UserPrefs, project: ProjectSettings) -> Self {
        Self {
            device,
            user,
            project,
        }
    }

    // Direct accessors for designated fields
    #[must_use]
    pub const fn ui_layout_scale_percent(&self) -> u32 {
        self.device.ui_layout_scale_percent
    }

    #[must_use]
    pub const fn auto_duck_master_on_clip(&self) -> bool {
        self.project.auto_duck_master_on_clip
    }

    #[must_use]
    pub fn default_quantize_grid(&self) -> &str {
        &self.project.default_quantize_grid
    }

    #[must_use]
    pub const fn enable_gpu_shader_stage(&self) -> bool {
        self.device.enable_gpu_shader_stage
    }

    #[must_use]
    pub const fn key_bindings(&self) -> &BTreeMap<String, String> {
        &self.user.key_bindings
    }

    #[must_use]
    pub fn active_keymap_profile(&self) -> &str {
        &self.user.active_keymap_profile
    }

    /// Serializes only the project scope for synchronization across peers.
    ///
    /// Device-local and user-local configurations are STRICTLY excluded
    /// to prevent overwriting collaborator settings.
    ///
    /// # Errors
    ///
    /// Returns a [`serde_json::Error`] if serialization fails.
    pub fn to_sync_bundle_payload(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.project)
    }

    /// Ingests project settings received from a remote peer, preserving local
    /// device and user configurations.
    pub fn apply_sync_payload(&mut self, remote_project: ProjectSettings) {
        self.project = remote_project;
    }

    /// Serializes device-local config for persistence to `device_config.json`.
    ///
    /// # Errors
    ///
    /// Returns a [`serde_json::Error`] if serialization fails.
    pub fn to_device_config_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.device)
    }

    /// Serializes user-local prefs for persistence to `user_prefs.json`.
    ///
    /// # Errors
    ///
    /// Returns a [`serde_json::Error`] if serialization fails.
    pub fn to_user_prefs_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.user)
    }

    /// Serializes project-synced settings for persistence to `project.json`.
    ///
    /// # Errors
    ///
    /// Returns a [`serde_json::Error`] if serialization fails.
    pub fn to_project_settings_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.project)
    }
}

/// Optional nested `"display"` preferences block in serialized studio preferences JSON.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DisplayPreferencesEnvelope {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "themePreset"
    )]
    pub theme_preset: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "accentColor"
    )]
    pub accent_color: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "uiScalePercent"
    )]
    pub ui_scale_percent: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "uiLayoutScalePercent"
    )]
    pub ui_layout_scale_percent: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "highContrastOled"
    )]
    pub high_contrast_oled: Option<bool>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

impl DisplayPreferencesEnvelope {
    fn merge_from(&mut self, incoming: Self) {
        if incoming.theme_preset.is_some() {
            self.theme_preset = incoming.theme_preset;
        }
        if incoming.accent_color.is_some() {
            self.accent_color = incoming.accent_color;
        }
        if incoming.ui_scale_percent.is_some() {
            self.ui_scale_percent = incoming.ui_scale_percent;
        }
        if incoming.ui_layout_scale_percent.is_some() {
            self.ui_layout_scale_percent = incoming.ui_layout_scale_percent;
        }
        if incoming.high_contrast_oled.is_some() {
            self.high_contrast_oled = incoming.high_contrast_oled;
        }
        for (k, v) in incoming.extensions {
            self.extensions.insert(k, v);
        }
    }
}

/// Optional nested `"user"` preferences block in serialized studio preferences JSON.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UserPreferencesEnvelope {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "keyBindings"
    )]
    pub key_bindings_camel: Option<BTreeMap<String, String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "key_bindings"
    )]
    pub key_bindings_snake: Option<BTreeMap<String, String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "themePreset"
    )]
    pub theme_preset: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "accentColor"
    )]
    pub accent_color: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "activeKeymapProfile"
    )]
    pub active_keymap_profile: Option<String>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

impl UserPreferencesEnvelope {
    fn merge_from(&mut self, incoming: Self) {
        if incoming.key_bindings_camel.is_some() {
            self.key_bindings_camel = incoming.key_bindings_camel;
        }
        if incoming.key_bindings_snake.is_some() {
            self.key_bindings_snake = incoming.key_bindings_snake;
        }
        if incoming.theme_preset.is_some() {
            self.theme_preset = incoming.theme_preset;
        }
        if incoming.accent_color.is_some() {
            self.accent_color = incoming.accent_color;
        }
        if incoming.active_keymap_profile.is_some() {
            self.active_keymap_profile = incoming.active_keymap_profile;
        }
        for (k, v) in incoming.extensions {
            self.extensions.insert(k, v);
        }
    }

    fn apply_shortcut_binding(&mut self, clean_action: &str, clean_chord: &str) {
        if let Some(ref mut camel_bindings) = self.key_bindings_camel {
            upsert_or_remove_shortcut_binding(camel_bindings, clean_action, clean_chord);
            if let Some(ref mut snake_bindings) = self.key_bindings_snake {
                upsert_or_remove_shortcut_binding(snake_bindings, clean_action, clean_chord);
            }
        } else {
            let snake_bindings = self.key_bindings_snake.get_or_insert_with(BTreeMap::new);
            upsert_or_remove_shortcut_binding(snake_bindings, clean_action, clean_chord);
        }
    }
}

/// Strongly-typed wire envelope for `StudioState::preferences_json` patches and shortcut updates.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PreferencesJsonDocument {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcuts: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_bindings: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_shortcuts: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<UserPreferencesEnvelope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayPreferencesEnvelope>,
    #[serde(flatten)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

impl PreferencesJsonDocument {
    const fn empty() -> Self {
        Self {
            shortcuts: None,
            key_bindings: None,
            custom_shortcuts: None,
            user: None,
            display: None,
            extensions: BTreeMap::new(),
        }
    }

    fn merge_from(&mut self, incoming: Self) {
        if incoming.shortcuts.is_some() {
            self.shortcuts = incoming.shortcuts;
        }
        if incoming.key_bindings.is_some() {
            self.key_bindings = incoming.key_bindings;
        }
        if incoming.custom_shortcuts.is_some() {
            self.custom_shortcuts = incoming.custom_shortcuts;
        }
        if let Some(inc_user) = incoming.user {
            if let Some(ref mut existing_user) = self.user {
                existing_user.merge_from(inc_user);
            } else {
                self.user = Some(inc_user);
            }
        }
        if let Some(inc_display) = incoming.display {
            if let Some(ref mut existing_display) = self.display {
                existing_display.merge_from(inc_display);
            } else {
                self.display = Some(inc_display);
            }
        }
        for (k, v) in incoming.extensions {
            self.extensions.insert(k, v);
        }
    }
}

fn upsert_or_remove_shortcut_binding(
    bindings: &mut BTreeMap<String, String>,
    clean_action: &str,
    clean_chord: &str,
) {
    if clean_chord.is_empty() {
        bindings.remove(clean_action);
    } else {
        bindings.retain(|k, v| k == clean_action || v != clean_chord);
        bindings.insert(String::from(clean_action), String::from(clean_chord));
    }
}

/// Merges a JSON object patch into `existing_json`.
///
/// Preserves unrelated keys across `shortcuts`, `key_bindings`, `custom_shortcuts`, `user`,
/// and `display`.
#[must_use]
pub fn merge_preferences_json(existing_json: &str, incoming_json: &str) -> String {
    let incoming_doc = match serde_json::from_str::<PreferencesJsonDocument>(incoming_json) {
        Ok(doc) => doc,
        Err(_parse_err) => return String::from(incoming_json),
    };
    let mut base_doc = match serde_json::from_str::<PreferencesJsonDocument>(existing_json) {
        Ok(doc) => doc,
        Err(_parse_err) => PreferencesJsonDocument::empty(),
    };
    base_doc.merge_from(incoming_doc);
    serde_json::to_string(&base_doc).unwrap_or_else(|_ser_err| String::from(incoming_json))
}

/// Updates shortcut bindings across top-level and nested user preference maps.
///
/// Synchronizes `"shortcuts"`, `"key_bindings"`, `"custom_shortcuts"`, and nested
/// `"user.keyBindings"` / `"user.key_bindings"` (if present) while preserving unrelated fields.
#[must_use]
pub fn apply_shortcut_binding_json(
    current_preferences_json: &str,
    action: &str,
    key_combination: &str,
) -> String {
    let mut doc = match serde_json::from_str::<PreferencesJsonDocument>(current_preferences_json) {
        Ok(parsed) => parsed,
        Err(_parse_err) => PreferencesJsonDocument::empty(),
    };

    let clean_action = action.trim();
    let clean_chord = key_combination.trim();

    upsert_or_remove_shortcut_binding(
        doc.shortcuts.get_or_insert_with(BTreeMap::new),
        clean_action,
        clean_chord,
    );
    upsert_or_remove_shortcut_binding(
        doc.key_bindings.get_or_insert_with(BTreeMap::new),
        clean_action,
        clean_chord,
    );
    upsert_or_remove_shortcut_binding(
        doc.custom_shortcuts.get_or_insert_with(BTreeMap::new),
        clean_action,
        clean_chord,
    );

    if let Some(ref mut user_env) = doc.user {
        user_env.apply_shortcut_binding(clean_action, clean_chord);
    }

    serde_json::to_string(&doc).unwrap_or_else(|_ser_err| String::from(current_preferences_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_r_default_agent_endpoint_url_is_empty() {
        assert_eq!(UserPrefs::default().agent_endpoint_url, "");
    }

    #[test]
    fn test_default_studio_preferences_includes_all_missing_fields() {
        let prefs = StudioPreferences::default();
        assert_eq!(prefs.ui_layout_scale_percent(), 100);
        assert!(!prefs.auto_duck_master_on_clip());
        assert_eq!(prefs.default_quantize_grid(), "1/16");
        assert!(prefs.enable_gpu_shader_stage());
        assert_eq!(prefs.key_bindings().len(), 0);
        assert_eq!(prefs.active_keymap_profile(), DEFAULT_STUDIO_KEYMAP_PROFILE);
        assert_eq!(prefs.user.agent_endpoint_url, "");
        assert_eq!(DEFAULT_LOCAL_AGENT_ENDPOINT_URL, "http://127.0.0.1:11434");
    }

    #[test]
    fn test_sync_bundle_excludes_device_and_user_config() {
        let mut prefs = StudioPreferences::default();
        prefs.device.buffer_size = 512;
        prefs.device.ui_layout_scale_percent = 125;
        prefs.user.theme_preset = String::from("cyberpunkSynthwave");
        prefs.user.active_keymap_profile = String::from("Vim");
        prefs.project.bpm = 140.0;
        prefs.project.project_title = String::from("Techno Jam");

        let sync_json = prefs
            .to_sync_bundle_payload()
            .expect("serialize sync payload");

        // Must contain project settings
        assert!(sync_json.contains("140.0") || sync_json.contains("140"));
        assert!(sync_json.contains("Techno Jam"));

        // Must NOT contain device or user configurations
        assert!(!sync_json.contains("512"));
        assert!(!sync_json.contains("125"));
        assert!(!sync_json.contains("cyberpunkSynthwave"));
        assert!(!sync_json.contains("Vim"));
    }

    #[test]
    fn test_apply_sync_payload_updates_project_only() {
        let mut local_prefs = StudioPreferences::default();
        local_prefs.device.buffer_size = 256;
        local_prefs.user.theme_preset = String::from("studioVintage");
        local_prefs.project.bpm = 120.0;

        let remote_project = ProjectSettings {
            bpm: 174.0,
            project_title: String::from("DNB Roller"),
            meter: String::from("4/4"),
            root: String::from("F"),
            scale: String::from("minor"),
            groove: String::from("straight"),
            default_launch_quantize: String::from("1/16"),
            default_quantize_grid: String::from("1/16"),
            default_audio_warp_mode: String::from("beats"),
            auto_duck_master_on_clip: true,
        };

        local_prefs.apply_sync_payload(remote_project);

        // Project settings were updated
        assert_eq!(local_prefs.project.bpm, 174.0);
        assert_eq!(local_prefs.project.project_title, "DNB Roller");
        assert!(local_prefs.project.auto_duck_master_on_clip);

        // Local device and user settings were preserved
        assert_eq!(local_prefs.device.buffer_size, 256);
        assert_eq!(local_prefs.user.theme_preset, "studioVintage");
    }

    #[test]
    fn test_merge_and_apply_shortcut_binding_typed_envelopes_preserve_user_display_and_extensions()
    {
        let initial = r##"{"shortcuts":{"transport.play":"Space"},"user":{"themePreset":"nordicObsidian","keyBindings":{"edit.undo":"Ctrl+Z"}},"display":{"uiScalePercent":110},"metronome_volume_db":-6.0}"##;
        let incoming = r##"{"user":{"accentColor":"#FF5500"},"display":{"highContrastOled":true},"metronome_enabled":true}"##;

        let merged = merge_preferences_json(initial, incoming);
        let rebound = apply_shortcut_binding_json(&merged, "transport.record", "Space");
        let parsed: PreferencesJsonDocument =
            serde_json::from_str(&rebound).expect("valid merged + rebound preferences JSON");

        // Assigning "Space" to `transport.record` must evict colliding `transport.play -> Space`
        // across all top-level shortcut maps while preserving `user.keyBindings` and `display`.
        let shortcuts = parsed.shortcuts.expect("shortcuts map present");
        assert_eq!(
            shortcuts.get("transport.record").map(String::as_str),
            Some("Space")
        );
        assert!(!shortcuts.contains_key("transport.play"));

        let user = parsed.user.expect("user envelope preserved");
        assert_eq!(user.theme_preset.as_deref(), Some("nordicObsidian"));
        assert_eq!(user.accent_color.as_deref(), Some("#FF5500"));
        let camel = user
            .key_bindings_camel
            .expect("camelCase keyBindings preserved");
        assert_eq!(camel.get("edit.undo").map(String::as_str), Some("Ctrl+Z"));
        assert_eq!(
            camel.get("transport.record").map(String::as_str),
            Some("Space")
        );

        let display = parsed.display.expect("display envelope preserved");
        assert_eq!(display.ui_scale_percent, Some(110));
        assert_eq!(display.high_contrast_oled, Some(true));
        assert_eq!(
            parsed.extensions.get("metronome_enabled"),
            Some(&serde_json::Value::Bool(true))
        );

        // Clearing a binding with an empty chord removes the action without dropping other keys.
        let cleared = apply_shortcut_binding_json(&rebound, "transport.record", "");
        let cleared_doc: PreferencesJsonDocument =
            serde_json::from_str(&cleared).expect("valid cleared preferences JSON");
        assert!(
            !cleared_doc
                .shortcuts
                .expect("shortcuts")
                .contains_key("transport.record")
        );
    }
}
