//! CLAP (Clever Audio Plugin) host module.
//!
//! This module provides the `ClapHostModule`, which allows for hosting
//! and interacting with external CLAP audio plugins.

/// `audio_logic` module.
pub mod audio_logic;
/// `gui_helpers` module.
#[cfg(not(target_arch = "wasm32"))]
pub mod gui_helpers;

pub mod components;
pub mod module;
pub mod plugin;

#[cfg(not(target_arch = "wasm32"))]
pub mod baseview_gui;
#[cfg(not(target_arch = "wasm32"))]
pub mod gui;
pub mod loader;
pub mod persistence;
pub mod ui;

pub use components::{
    ClapABToggleButton, ClapActivePreset, ClapCpuUsage, ClapHostModule, ClapHostState,
    ClapInstances, ClapLoadPresetButton, ClapParam, ClapParamSlider, ClapParamUpdateReceiver,
    ClapParamUpdateSender, ClapParamsUiContainer, ClapPresetAState, ClapPresetBState,
    ClapSavePresetButton, LoadPluginButton, LoadPluginLabel, OpenEditorButton, ParamFillBar,
    ParamValueLabel, PluginEditorWindow, PluginFormat, PluginHasGui, PluginStatusLabel,
};
#[cfg(not(target_arch = "wasm32"))]
pub use gui::{attach_plugin_gui_to_window, handle_plugin_window_close};
pub use persistence::{
    handle_param_updates, handle_preset_buttons, restore_plugins_from_state,
    sync_plugin_state_system,
};
pub use plugin::ClapHostPlugin;
pub use ui::{
    handle_clap_param_interaction, handle_load_plugin_button, handle_open_editor_button,
    spawn_load_button, spawn_open_editor_button, spawn_preset_controls, spawn_status_label,
    update_open_editor_visibility, update_params_container, update_plugin_status_text,
};
