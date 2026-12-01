//! Bevy systems for plugin GUI window management.
//!
//! Provides commands for opening/closing plugin GUIs and a Bevy system
//! that manages the lifecycle of plugin editor windows.

use bevy::prelude::*;

use super::gui_host::{PluginGuiError, PluginGuiHost};

/// Command to open a plugin's GUI editor.
#[derive(Debug, Clone)]
pub struct OpenPluginGuiCommand {
    /// The entity that owns the plugin.
    pub plugin_entity: Entity,
}

/// Command to close a plugin's GUI editor.
#[derive(Debug, Clone)]
pub struct ClosePluginGuiCommand {
    /// The entity that owns the plugin.
    pub plugin_entity: Entity,
}

/// Bevy message for requesting a plugin GUI to open.
#[derive(bevy::ecs::message::Message, Debug, Clone)]
pub struct OpenPluginGuiEvent {
    /// The entity that owns the plugin.
    pub plugin_entity: Entity,
}

/// Bevy message for requesting a plugin GUI to close.
#[derive(bevy::ecs::message::Message, Debug, Clone)]
pub struct ClosePluginGuiEvent {
    /// The entity that owns the plugin.
    pub plugin_entity: Entity,
}

/// Bevy message for requesting a plugin GUI to resize.
#[derive(bevy::ecs::message::Message, Debug, Clone)]
pub struct ResizePluginGuiEvent {
    /// The entity that owns the plugin.
    pub plugin_entity: Entity,
    /// New width in physical pixels.
    pub width: u32,
    /// New height in physical pixels.
    pub height: u32,
}

/// Component marking an entity as having an active plugin GUI.
#[derive(Component, Debug)]
pub struct ActivePluginGui {
    /// The GUI host managing this plugin's editor window.
    gui_host: Box<dyn PluginGuiHost>,
}

impl ActivePluginGui {
    /// Create a new `ActivePluginGui` with the given GUI host.
    #[must_use]
    pub fn new(gui_host: Box<dyn PluginGuiHost>) -> Self {
        Self { gui_host }
    }

    /// Returns a reference to the inner GUI host.
    #[must_use]
    pub fn host(&self) -> &dyn PluginGuiHost {
        self.gui_host.as_ref()
    }

    /// Returns a mutable reference to the inner GUI host.
    pub fn host_mut(&mut self) -> &mut dyn PluginGuiHost {
        self.gui_host.as_mut()
    }
}

/// Tracks the state of plugin GUI windows for the system.
#[derive(Resource, Debug, Default)]
pub struct PluginGuiManager {
    /// Number of currently open plugin GUIs.
    pub open_count: usize,
}

/// Bevy system that processes [`OpenPluginGuiEvent`]s.
///
/// For each open request, it checks if the plugin entity has an
/// [`ActivePluginGui`] component and logs the action. In the full
/// implementation, this would create a new OS window and call
/// `open_editor` with the window's raw handle.
pub fn handle_open_plugin_gui_events(
    mut events: MessageReader<OpenPluginGuiEvent>,
    mut query: Query<&mut ActivePluginGui>,
    mut manager: ResMut<PluginGuiManager>,
) {
    for event in events.read() {
        if let Ok(gui) = query.get_mut(event.plugin_entity) {
            if gui.host().is_editor_open() {
                bevy::log::info!(
                    "Plugin GUI already open for entity {:?}",
                    event.plugin_entity
                );
                continue;
            }
            // In production, we would get the RawWindowHandle from a newly
            // spawned Bevy window or a baseview window. For now, log the intent.
            bevy::log::info!(
                "Opening plugin GUI for entity {:?} (preferred size: {:?})",
                event.plugin_entity,
                gui.host().get_editor_size()
            );
            manager.open_count += 1;
        } else {
            bevy::log::warn!(
                "No ActivePluginGui found for entity {:?}",
                event.plugin_entity
            );
        }
    }
}

/// Bevy system that processes [`ClosePluginGuiEvent`]s.
pub fn handle_close_plugin_gui_events(
    mut events: MessageReader<ClosePluginGuiEvent>,
    mut query: Query<&mut ActivePluginGui>,
    mut manager: ResMut<PluginGuiManager>,
) {
    for event in events.read() {
        if let Ok(mut gui) = query.get_mut(event.plugin_entity)
            && gui.host().is_editor_open()
        {
            gui.host_mut().close_editor();
            manager.open_count = manager.open_count.saturating_sub(1);
            bevy::log::info!("Closed plugin GUI for entity {:?}", event.plugin_entity);
        }
    }
}

/// Bevy system that processes [`ResizePluginGuiEvent`]s.
pub fn handle_resize_plugin_gui_events(
    mut events: MessageReader<ResizePluginGuiEvent>,
    mut query: Query<&mut ActivePluginGui>,
) {
    for event in events.read() {
        if let Ok(mut gui) = query.get_mut(event.plugin_entity) {
            match gui.host_mut().resize_editor(event.width, event.height) {
                Ok(()) => {
                    bevy::log::info!(
                        "Resized plugin GUI for entity {:?} to {}x{}",
                        event.plugin_entity,
                        event.width,
                        event.height
                    );
                }
                Err(PluginGuiError::ResizeFailed(msg)) => {
                    bevy::log::warn!(
                        "Failed to resize plugin GUI for entity {:?}: {msg}",
                        event.plugin_entity
                    );
                }
                Err(e) => {
                    bevy::log::warn!(
                        "Unexpected error resizing plugin GUI for entity {:?}: {e}",
                        event.plugin_entity
                    );
                }
            }
        }
    }
}

/// Bevy plugin that adds the plugin GUI management systems.
#[derive(Debug)]
pub struct PluginGuiPlugin;

impl Plugin for PluginGuiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PluginGuiManager>()
            .add_message::<OpenPluginGuiEvent>()
            .add_message::<ClosePluginGuiEvent>()
            .add_message::<ResizePluginGuiEvent>()
            .add_systems(
                Update,
                (
                    handle_open_plugin_gui_events,
                    handle_close_plugin_gui_events,
                    handle_resize_plugin_gui_events,
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_gui::gui_host::ClapGuiHost;

    #[test]
    fn test_active_plugin_gui() {
        let host = ClapGuiHost::new(800, 600);
        let gui = ActivePluginGui::new(Box::new(host));
        assert!(!gui.host().is_editor_open());
        assert_eq!(gui.host().get_editor_size(), (800, 600));
    }

    #[test]
    fn test_active_plugin_gui_mut() {
        let host = ClapGuiHost::new(800, 600);
        let mut gui = ActivePluginGui::new(Box::new(host));

        gui.host_mut()
            .resize_editor(1024, 768)
            .expect("resize should succeed");
        assert_eq!(gui.host().get_editor_size(), (1024, 768));
    }

    #[test]
    fn test_plugin_gui_manager_default() {
        let manager = PluginGuiManager::default();
        assert_eq!(manager.open_count, 0);
    }

    #[test]
    fn test_open_plugin_gui_event() {
        let event = OpenPluginGuiEvent {
            plugin_entity: Entity::PLACEHOLDER,
        };
        assert!(format!("{event:?}").contains("OpenPluginGuiEvent"));
    }

    #[test]
    fn test_close_plugin_gui_event() {
        let event = ClosePluginGuiEvent {
            plugin_entity: Entity::PLACEHOLDER,
        };
        assert!(format!("{event:?}").contains("ClosePluginGuiEvent"));
    }

    #[test]
    fn test_resize_plugin_gui_event() {
        let event = ResizePluginGuiEvent {
            plugin_entity: Entity::PLACEHOLDER,
            width: 1024,
            height: 768,
        };
        assert_eq!(event.width, 1024);
        assert_eq!(event.height, 768);
    }

    #[test]
    fn test_open_close_command_structs() {
        let open = OpenPluginGuiCommand {
            plugin_entity: Entity::PLACEHOLDER,
        };
        let close = ClosePluginGuiCommand {
            plugin_entity: Entity::PLACEHOLDER,
        };
        assert!(format!("{open:?}").contains("OpenPluginGuiCommand"));
        assert!(format!("{close:?}").contains("ClosePluginGuiCommand"));
    }
}
