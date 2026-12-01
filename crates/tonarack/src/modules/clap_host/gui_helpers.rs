//! CLAP GUI Helpers
//!
//! This module provides utilities for handling CLAP plugin GUIs within the Tona host environment.
//! It manages the negotiation of GUI configurations (floating vs. embedded) and handles the lifecycle of the plugin's editor window.
//!
//! ## Key Components
//!
//! ### `PluginGuiWrapper`
//!
//! The main struct that wraps a `PluginGui` extension and manages its state.
//!
//! - **Configuration Negotiation**: Automatically attempts to find a compatible GUI configuration supported by the plugin, preferring embedded/native interfaces where possible but falling back to floating windows if necessary.
//! - **Lifecycle Management**: Handles creating, showing, hiding, and destroying the plugin's GUI.
//! - **Floating Windows**: Provides specific support for opening plugins in floating windows (`open_floating`), which is often required for VST3/CLAP plugins in a host.

use std::fmt;

use clack_extensions::gui::{GuiApiType, GuiConfiguration, GuiError, GuiSize, PluginGui};
use clack_host::prelude::*;
use winit::raw_window_handle;

/// Tracks a plugin's GUI state and configuration.
pub struct PluginGuiWrapper {
    /// The plugin's GUI extension.
    plugin_gui: PluginGui,
    /// The negotiated GUI configuration, or None if no compatible setup could be found.
    pub configuration: Option<GuiConfiguration<'static>>,
    /// Whether the GUI is currently open.
    pub is_open: bool,
    /// Whether the GUI accepts to be resized.
    pub is_resizeable: bool,
    // The Winit window (if embedded/owned by us).
}

impl fmt::Debug for PluginGuiWrapper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginGuiWrapper")
            .field("configuration", &self.configuration)
            .field("is_open", &self.is_open)
            .field("is_resizeable", &self.is_resizeable)
            .finish_non_exhaustive()
    }
}

impl PluginGuiWrapper {
    /// Initializes the GUI state for a given instance
    pub fn new(plugin_gui: PluginGui, instance: &mut PluginMainThreadHandle) -> Self {
        Self {
            plugin_gui,
            configuration: Self::negotiate_configuration(&plugin_gui, instance),
            is_open: false,
            is_resizeable: false,
        }
    }

    /// Tries to find a compatible configuration for the given plugin's GUI.
    fn negotiate_configuration(
        gui: &PluginGui,
        plugin: &mut PluginMainThreadHandle,
    ) -> Option<GuiConfiguration<'static>> {
        let api_type = GuiApiType::default_for_current_platform()?;
        let mut config = GuiConfiguration {
            api_type,
            is_floating: false,
        };

        if gui.is_api_supported(plugin, config) {
            Some(config)
        } else {
            config.is_floating = true;
            if gui.is_api_supported(plugin, config) {
                Some(config)
            } else {
                None
            }
        }
    }

    /// Returns `true` if GUI needs to be floating.
    #[must_use]
    pub fn needs_floating(&self) -> Option<bool> {
        self.configuration
            .map(|GuiConfiguration { is_floating, .. }| is_floating)
    }

    /// Opens the plugin's GUI in floating mode.
    ///
    /// # Errors
    /// Returns an error if the GUI cannot be created or shown.
    pub fn open_floating(&mut self, plugin: &mut PluginMainThreadHandle) -> Result<(), GuiError> {
        let Some(configuration) = self.configuration else {
            return Err(GuiError::CreateError); // Using generic CreateError
        };
        if !configuration.is_floating {
            // Respect negotiated configuration.
        }

        self.plugin_gui.create(plugin, configuration)?;
        // safe: c-string literal
        self.plugin_gui.suggest_title(plugin, c"Tona Plugin Editor");
        self.plugin_gui.show(plugin)?;
        self.is_open = true;

        Ok(())
    }

    /// Opens the plugin's GUI in embedded mode.
    ///
    /// # Errors
    /// Returns an error if the GUI cannot be created or shown.
    pub fn open_embedded(
        &mut self,
        plugin: &mut PluginMainThreadHandle,
        window: &impl raw_window_handle::HasWindowHandle,
    ) -> Result<GuiSize, GuiError> {
        let Some(configuration) = self.configuration else {
            return Err(GuiError::CreateError);
        };
        if configuration.is_floating {
            return Err(GuiError::CreateError);
        }

        self.plugin_gui.create(plugin, configuration)?;

        let initial_size = self.plugin_gui.get_size(plugin).unwrap_or(GuiSize {
            width: 640,
            height: 480,
        });

        self.is_resizeable = self.plugin_gui.can_resize(plugin);

        // SAFETY: We ensure the window is valid for the lifetime of the plugin window.
        unsafe {
            use raw_window_handle::RawWindowHandle;
            let handle = window
                .window_handle()
                .map_err(|e| {
                    bevy::log::error!("Failed to get window handle: {:?}", e);
                    GuiError::CreateError
                })?
                .as_raw();
            let clap_window = match handle {
                RawWindowHandle::Xlib(x) => {
                    clack_extensions::gui::Window::from_x11_handle(x.window)
                }
                RawWindowHandle::Win32(w) => {
                    clack_extensions::gui::Window::from_win32_hwnd(w.hwnd.get() as _)
                }
                RawWindowHandle::AppKit(w) => {
                    clack_extensions::gui::Window::from_cocoa_nsview(w.ns_view.as_ptr())
                }
                _ => return Err(GuiError::CreateError),
            };
            self.plugin_gui.set_parent(plugin, clap_window)?;
        }

        // Some plugins don't show anything until this is called, others return an error.
        if let Err(e) = self.plugin_gui.show(plugin) {
            bevy::log::warn!("plugin_gui.show() failed (some plugins don't support it): {e:?}");
        }
        self.is_open = true;

        Ok(initial_size)
    }

    /// `destroy(&mut` function.
    pub fn destroy(&mut self, plugin: &mut PluginMainThreadHandle) {
        if self.is_open {
            self.plugin_gui.destroy(plugin);
            self.is_open = false;
        }
    }
}
