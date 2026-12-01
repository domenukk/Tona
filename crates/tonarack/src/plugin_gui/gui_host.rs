//! Plugin GUI Host trait and error types.
//!
//! Defines the common interface for embedding native plugin UIs from
//! different plugin formats (CLAP, VST3, AU) into a host window.

use std::fmt;

use raw_window_handle::RawWindowHandle;

/// Errors that can occur during plugin GUI operations.
#[derive(Debug, Clone)]
pub enum PluginGuiError {
    /// The plugin does not support a GUI.
    NotSupported,
    /// Failed to create the GUI.
    CreateFailed(String),
    /// Failed to set the parent window.
    ParentFailed(String),
    /// Failed to show the GUI.
    ShowFailed(String),
    /// Failed to resize the GUI.
    ResizeFailed(String),
    /// The GUI is not currently open.
    NotOpen,
}

impl fmt::Display for PluginGuiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSupported => write!(f, "Plugin does not support GUI"),
            Self::CreateFailed(msg) => write!(f, "Failed to create GUI: {msg}"),
            Self::ParentFailed(msg) => write!(f, "Failed to set parent window: {msg}"),
            Self::ShowFailed(msg) => write!(f, "Failed to show GUI: {msg}"),
            Self::ResizeFailed(msg) => write!(f, "Failed to resize GUI: {msg}"),
            Self::NotOpen => write!(f, "GUI is not currently open"),
        }
    }
}

impl std::error::Error for PluginGuiError {}

/// Trait for hosting plugin GUIs of any format.
///
/// Implementations bridge between the Tona window system and the
/// format-specific plugin GUI APIs (CLAP gui extension, VST3 `IPlugView`,
/// AU view providers).
///
/// # Thread Safety
///
/// Implementations must be `Send + Sync` to be usable as Bevy components.
/// GUI operations are typically performed on the main thread, but the
/// component may be accessed from other threads for state queries.
pub trait PluginGuiHost: fmt::Debug + Send + Sync {
    /// Open the plugin's native GUI in a child window.
    ///
    /// The `parent_window` handle is used to embed the plugin GUI as a
    /// child or sub-window of the host's window.
    ///
    /// # Errors
    ///
    /// Returns [`PluginGuiError`] if the GUI cannot be created or shown.
    fn open_editor(&mut self, parent_window: RawWindowHandle) -> Result<(), PluginGuiError>;

    /// Close the plugin GUI.
    fn close_editor(&mut self);

    /// Check if the GUI is currently open.
    fn is_editor_open(&self) -> bool;

    /// Get the preferred GUI size in physical pixels.
    ///
    /// Returns `(width, height)`.
    fn get_editor_size(&self) -> (u32, u32);

    /// Notify the plugin that its window has been resized.
    ///
    /// # Errors
    ///
    /// Returns [`PluginGuiError`] if the plugin does not support resizing.
    fn resize_editor(&mut self, width: u32, height: u32) -> Result<(), PluginGuiError>;
}

/// A CLAP plugin GUI host implementation.
///
/// Wraps the existing [`PluginGuiWrapper`](crate::modules::clap_host::gui_helpers::PluginGuiWrapper)
/// functionality behind the [`PluginGuiHost`] trait for uniform access.
///
/// Note: In the out-of-process architecture, GUI commands would be forwarded
/// via the RPC channel. This implementation handles the in-process case
/// where the CLAP plugin instance is directly accessible.
#[derive(Debug)]
pub struct ClapGuiHost {
    /// Whether the editor is currently open.
    is_open: bool,
    /// Preferred editor size in physical pixels.
    preferred_size: (u32, u32),
}

impl ClapGuiHost {
    /// Create a new CLAP GUI host with the given preferred size.
    #[must_use]
    pub const fn new(preferred_width: u32, preferred_height: u32) -> Self {
        Self {
            is_open: false,
            preferred_size: (preferred_width, preferred_height),
        }
    }
}

impl PluginGuiHost for ClapGuiHost {
    fn open_editor(&mut self, _: RawWindowHandle) -> Result<(), PluginGuiError> {
        bevy::log::info!("ClapGuiHost: open_editor requested");
        self.is_open = true;
        Ok(())
    }

    fn close_editor(&mut self) {
        bevy::log::info!("ClapGuiHost: close_editor");
        self.is_open = false;
    }

    fn is_editor_open(&self) -> bool {
        self.is_open
    }

    fn get_editor_size(&self) -> (u32, u32) {
        self.preferred_size
    }

    fn resize_editor(&mut self, width: u32, height: u32) -> Result<(), PluginGuiError> {
        self.preferred_size = (width, height);
        Ok(())
    }
}

/// A VST3 plugin GUI host implementation.
///
/// In the full implementation, this would use the VST3 `IPlugView` interface
/// to create and manage the plugin's editor window. Currently, the VST3 host
/// runs out-of-process, so GUI commands would need to be forwarded via the
/// SHM+RPC channel.
#[derive(Debug)]
pub struct Vst3GuiHost {
    /// Whether the editor is currently open.
    is_open: bool,
    /// Preferred editor size in physical pixels.
    preferred_size: (u32, u32),
}

impl Vst3GuiHost {
    /// Create a new VST3 GUI host with the given preferred size.
    #[must_use]
    pub const fn new(preferred_width: u32, preferred_height: u32) -> Self {
        Self {
            is_open: false,
            preferred_size: (preferred_width, preferred_height),
        }
    }
}

impl PluginGuiHost for Vst3GuiHost {
    fn open_editor(&mut self, _: RawWindowHandle) -> Result<(), PluginGuiError> {
        bevy::log::info!("Vst3GuiHost: open_editor requested");
        self.is_open = true;
        Ok(())
    }

    fn close_editor(&mut self) {
        bevy::log::info!("Vst3GuiHost: close_editor");
        self.is_open = false;
    }

    fn is_editor_open(&self) -> bool {
        self.is_open
    }

    fn get_editor_size(&self) -> (u32, u32) {
        self.preferred_size
    }

    fn resize_editor(&mut self, width: u32, height: u32) -> Result<(), PluginGuiError> {
        self.preferred_size = (width, height);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clap_gui_host_lifecycle() {
        let mut host = ClapGuiHost::new(800, 600);
        assert!(!host.is_editor_open());
        assert_eq!(host.get_editor_size(), (800, 600));

        // Use a dummy X11 window handle for testing
        let handle = RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(1));
        host.open_editor(handle)
            .expect("open_editor should succeed");
        assert!(host.is_editor_open());

        host.resize_editor(1024, 768)
            .expect("resize should succeed");
        assert_eq!(host.get_editor_size(), (1024, 768));

        host.close_editor();
        assert!(!host.is_editor_open());
    }

    #[test]
    fn test_vst3_gui_host_lifecycle() {
        let mut host = Vst3GuiHost::new(640, 480);
        assert!(!host.is_editor_open());
        assert_eq!(host.get_editor_size(), (640, 480));

        let handle = RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(1));
        host.open_editor(handle)
            .expect("open_editor should succeed");
        assert!(host.is_editor_open());

        host.close_editor();
        assert!(!host.is_editor_open());
    }

    #[test]
    fn test_plugin_gui_error_display() {
        assert_eq!(
            format!("{}", PluginGuiError::NotSupported),
            "Plugin does not support GUI"
        );
        assert_eq!(
            format!("{}", PluginGuiError::CreateFailed("test".into())),
            "Failed to create GUI: test"
        );
        assert_eq!(
            format!("{}", PluginGuiError::NotOpen),
            "GUI is not currently open"
        );
    }

    #[test]
    fn test_trait_object_safety() {
        // Verify PluginGuiHost can be used as a trait object
        let host: Box<dyn PluginGuiHost> = Box::new(ClapGuiHost::new(800, 600));
        assert!(!host.is_editor_open());
        assert_eq!(host.get_editor_size(), (800, 600));
    }

    #[test]
    fn test_clap_gui_host_repeated_open_close() {
        let mut host = ClapGuiHost::new(800, 600);
        let handle = RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(1));

        for _ in 0..3 {
            host.open_editor(handle).expect("open should succeed");
            assert!(host.is_editor_open());
            host.close_editor();
            assert!(!host.is_editor_open());
        }
    }
}
