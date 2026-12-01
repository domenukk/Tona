//! Authoritative Studio Preferences and Scoped Configurations SSOT (`Track AX.2`).
//!
//! Encompasses Device-Local (`device_config.json` / `IndexedDB`), User-Local (`user_prefs.json` / `IndexedDB`),
//! and Project-Synced (`main.tona` header + `project.json` / `WebSockets`) settings.

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
pub use tona_studio_protocol::server::StudioThemePaletteSpec;

/// Returns default time signature string (`"4/4"`).
#[must_use]
pub fn default_time_signature() -> String {
    String::from("4/4")
}

const fn default_true() -> bool {
    true
}

const fn default_channels() -> usize {
    2
}

const fn default_sample_rate() -> u32 {
    crate::types::constants::DEFAULT_RENDER_SAMPLE_RATE_HZ
}

const fn default_buffer_size() -> u32 {
    128
}

const fn default_percent_100() -> u32 {
    100
}

const fn default_fps_cap() -> u32 {
    60
}

const fn default_font_size() -> f32 {
    13.0
}

const fn default_bpm() -> f64 {
    120.0
}

fn default_output_device_id() -> String {
    String::from("default_output")
}

fn default_input_device_id() -> String {
    String::from("default_input")
}

fn default_driver() -> String {
    String::from("webAudio")
}

fn default_storage_path() -> String {
    String::from("~/.local/share/tona")
}

fn default_vst3_path() -> String {
    String::from("/usr/lib/vst3:~/.vst3")
}

fn default_theme_preset() -> String {
    String::from("nordicObsidian")
}

fn default_accent_color() -> String {
    String::from("#00E5FF")
}

/// Default brand-free studio keymap profile label.
pub const DEFAULT_STUDIO_KEYMAP_PROFILE: &str = "Studio Live";

/// Default local OpenAI-compatible / Ollama endpoint URL.
pub const DEFAULT_LOCAL_AGENT_ENDPOINT_URL: &str = "http://127.0.0.1:11434";

fn default_keymap_profile() -> String {
    String::from(DEFAULT_STUDIO_KEYMAP_PROFILE)
}

fn default_display_name() -> String {
    String::from("Producer")
}

fn default_avatar() -> String {
    String::from("avatar_1")
}

const fn default_agent_endpoint() -> String {
    String::new()
}

fn default_agent_model() -> String {
    String::from("auto")
}

fn default_knob_drag() -> String {
    String::from("verticalLinear")
}

fn default_root() -> String {
    String::from("C")
}

fn default_scale() -> String {
    String::from("minor")
}

fn default_groove() -> String {
    String::from("straight")
}

fn default_quantize() -> String {
    String::from("1/16")
}

fn default_warp_mode() -> String {
    String::from("beats")
}

fn default_project_title() -> String {
    String::from("Untitled Project")
}

fn default_input_route() -> String {
    String::from("1/2")
}

/// Persisted descriptor for a browser `WebAssembly.Instance` `AudioWorklet` DSP plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedWasmPluginDescriptor {
    /// Stable monotonic plugin instance ID (e.g. `"wasm_1"`).
    pub id: String,
    /// Display name of the loaded module.
    pub name: String,
    /// Uploaded `.wasm` binary size in bytes.
    #[serde(default, alias = "byteLength")]
    pub byte_length: usize,
    /// Exposed `f32` parameter count (`0..=64`).
    #[serde(default, alias = "paramCount")]
    pub param_count: usize,
    /// Whether the plugin is currently bypassed in the `AudioWorklet` chain.
    #[serde(default)]
    pub bypassed: bool,
}

/// Device-Local configuration (`device_config.json` / `IndexedDB` `settings:device` — never synced).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceConfig {
    #[serde(default = "default_output_device_id")]
    pub output_device_id: String,
    #[serde(default = "default_input_device_id")]
    pub input_device_id: String,
    #[serde(default = "default_driver")]
    pub driver: String,
    #[serde(default = "default_sample_rate")]
    pub sample_rate: u32,
    #[serde(default = "default_buffer_size")]
    pub buffer_size: u32,
    #[serde(default = "default_channels")]
    pub output_channels: usize,
    #[serde(default = "default_channels", alias = "input_channel_count")]
    pub input_channels: usize,
    #[serde(default = "default_input_route")]
    pub input_route: String,
    #[serde(default)]
    pub track_input_routes: BTreeMap<String, String>,
    #[serde(default)]
    pub loaded_wasm_plugins: Vec<PersistedWasmPluginDescriptor>,
    #[serde(default)]
    pub exclusive_mode: bool,
    #[serde(default)]
    pub master_monitor_trim_db: f32,
    #[serde(default)]
    pub midi_input_devices: Vec<String>,
    #[serde(default)]
    pub midi_output_devices: Vec<String>,
    #[serde(default = "default_true")]
    pub enable_mpe: bool,
    #[serde(default)]
    pub midi_clock_sync: bool,
    #[serde(default)]
    pub midi_cc_learn_table: BTreeMap<String, u32>,
    #[serde(default = "default_percent_100")]
    pub ui_scale_percent: u32,
    #[serde(default = "default_percent_100")]
    pub ui_layout_scale_percent: u32,
    #[serde(default)]
    pub high_contrast_oled: bool,
    #[serde(default = "default_true")]
    pub enable_gpu_shader_stage: bool,
    #[serde(default = "default_fps_cap")]
    pub fps_cap: u32,
    #[serde(default = "default_storage_path")]
    pub local_storage_path: String,
    #[serde(default = "default_true")]
    pub enable_hardware_acceleration: bool,
    #[serde(default = "default_true")]
    pub sandbox_crash_isolation: bool,
    #[serde(default)]
    pub enable_remote_vst_bridge: bool,
    #[serde(default = "default_vst3_path")]
    pub vst3_search_path: String,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            output_device_id: default_output_device_id(),
            input_device_id: default_input_device_id(),
            driver: default_driver(),
            sample_rate: default_sample_rate(),
            buffer_size: default_buffer_size(),
            output_channels: 2,
            input_channels: 2,
            input_route: default_input_route(),
            track_input_routes: BTreeMap::new(),
            loaded_wasm_plugins: Vec::new(),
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
            local_storage_path: default_storage_path(),
            enable_hardware_acceleration: true,
            sandbox_crash_isolation: true,
            enable_remote_vst_bridge: false,
            vst3_search_path: default_vst3_path(),
        }
    }
}

/// User-Local preferences (`user_prefs.json` / `IndexedDB` `settings:user` — never synced to project).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPrefs {
    #[serde(default = "default_theme_preset")]
    pub theme_preset: String,
    #[serde(default = "default_accent_color")]
    pub accent_color: String,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_true")]
    pub editor_ligatures: bool,
    #[serde(default = "default_true")]
    pub editor_minimap: bool,
    #[serde(default)]
    pub relative_line_numbers: bool,
    #[serde(default = "default_keymap_profile")]
    pub active_keymap_profile: String,
    #[serde(default)]
    pub key_bindings: BTreeMap<String, String>,
    #[serde(default = "default_display_name")]
    pub display_name: String,
    #[serde(default = "default_avatar")]
    pub avatar: String,
    #[serde(default = "default_agent_endpoint")]
    pub agent_endpoint_url: String,
    #[serde(default = "default_agent_model")]
    pub agent_model_name: String,
    #[serde(default = "default_knob_drag")]
    pub knob_drag_mode: String,
    #[serde(default = "default_true")]
    pub double_click_reset_to_default: bool,
    #[serde(default = "default_true")]
    pub use_tab_key_navigation: bool,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            theme_preset: default_theme_preset(),
            accent_color: default_accent_color(),
            font_size: 13.0,
            editor_ligatures: true,
            editor_minimap: true,
            relative_line_numbers: false,
            active_keymap_profile: default_keymap_profile(),
            key_bindings: BTreeMap::new(),
            display_name: default_display_name(),
            avatar: default_avatar(),
            agent_endpoint_url: default_agent_endpoint(),
            agent_model_name: default_agent_model(),
            knob_drag_mode: default_knob_drag(),
            double_click_reset_to_default: true,
            use_tab_key_navigation: true,
        }
    }
}

/// Project-Synced settings (`main.tona` header + `project.json` — synced across peers via `WebSockets`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    #[serde(default = "default_bpm")]
    pub bpm: f64,
    #[serde(default = "default_time_signature")]
    pub meter: String,
    #[serde(default = "default_root")]
    pub root: String,
    #[serde(default = "default_scale")]
    pub scale: String,
    #[serde(default = "default_groove")]
    pub groove: String,
    #[serde(default = "default_quantize")]
    pub default_launch_quantize: String,
    #[serde(default = "default_quantize")]
    pub default_quantize_grid: String,
    #[serde(default = "default_warp_mode")]
    pub default_audio_warp_mode: String,
    #[serde(default = "default_project_title")]
    pub project_title: String,
    #[serde(default)]
    pub auto_duck_master_on_clip: bool,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            meter: default_time_signature(),
            root: default_root(),
            scale: default_scale(),
            groove: default_groove(),
            default_launch_quantize: default_quantize(),
            default_quantize_grid: default_quantize(),
            default_audio_warp_mode: default_warp_mode(),
            project_title: default_project_title(),
            auto_duck_master_on_clip: false,
        }
    }
}

/// Combined SSOT Studio Preferences partitioned across Device, User, and Project scopes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StudioPreferences {
    #[serde(default)]
    pub device: DeviceConfig,
    #[serde(default)]
    pub user: UserPrefs,
    #[serde(default)]
    pub project: ProjectSettings,
}

impl StudioPreferences {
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
}

/// Breakpoint node on an arrangement clip's automation envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioAutomationPoint {
    pub beat_offset: f64,
    pub normalized_value: f64,
    pub curve_to_next: String,
    pub tension: f64,
}

const fn default_curve_tension() -> f64 {
    0.35
}

/// Authoritative arrangement timeline clip state owned by Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioArrangementClipState {
    pub clip_id: String,
    pub track_id: String,
    pub label: String,
    pub start_bar: f64,
    pub length_bars: f64,
    pub slip_offset_beats: f64,
    pub loop_length_bars: f64,
    pub is_midi: bool,
    pub color_hex: String,
    #[serde(default)]
    pub polymeter_badge: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub gain_db: f64,
    #[serde(default = "default_curve_tension")]
    pub curve_tension: f64,
    #[serde(default)]
    pub fade_in_beats: f64,
    #[serde(default)]
    pub fade_out_beats: f64,
    pub automation_points: Vec<StudioAutomationPoint>,
    pub waveform_peaks: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_semitones: Option<f64>,
    #[serde(default)]
    pub is_reversed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_curve: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out_curve: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_pyramid: Option<crate::ffi_clip_derivation::CompactClipWaveformPyramid>,
}

#[cfg(feature = "server")]
pub(crate) fn deserialize_string_or_number<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<String, D::Error> {
    struct StringOrNumberVisitor;
    impl serde::de::Visitor<'_> for StringOrNumberVisitor {
        type Value = String;
        fn expecting(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
            f.write_str("a string or number")
        }
        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
            Ok(String::from(v))
        }
        fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
            Ok(v)
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(alloc::string::ToString::to_string(&v))
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok(alloc::string::ToString::to_string(&v))
        }
        fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
            Ok(alloc::string::ToString::to_string(&(v as u64)))
        }
    }
    d.deserialize_any(StringOrNumberVisitor)
}

#[cfg(feature = "server")]
pub(crate) fn deserialize_string_or_number_opt<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StrOrNum {
        Str(String),
        Num(i64),
        Float(f64),
    }
    Ok(Option::<StrOrNum>::deserialize(d)?.map(|v| match v {
        StrOrNum::Str(s) => s,
        StrOrNum::Num(n) => alloc::string::ToString::to_string(&n),
        StrOrNum::Float(f) => alloc::string::ToString::to_string(&(f as u64)),
    }))
}
