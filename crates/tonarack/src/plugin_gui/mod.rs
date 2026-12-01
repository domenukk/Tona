//! Plugin GUI Host Infrastructure
//!
//! Provides the [`PluginGuiHost`](crate::plugin_gui::gui_host::PluginGuiHost) trait for embedding
//! native plugin GUIs (VST3, CLAP, AU) into the Tona DAW, along with Bevy systems and
//! commands for managing plugin editor windows.

pub mod gui_host;
pub mod systems;
