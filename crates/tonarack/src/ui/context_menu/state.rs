use bevy::prelude::*;

/// Context for the menu (`Global` module picker or targeted item menu).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MenuContext {
    /// Global context (right-click on empty canvas or `+ Module`).
    #[default]
    Global,
    /// Searchable module picker replacing currently selected node(s) in place.
    ReplaceSelected {
        /// Number of currently selected nodes that will be replaced.
        count: usize,
    },
    /// Node-specific context.
    Node {
        /// The ID of the node.
        node_id: crate::audio::graph::NodeId,
        /// The `Entity` of the node.
        entity: Entity,
        /// Name of the module.
        name: String,
        /// Description of the module.
        description: String,
    },
    /// Parameter-specific context.
    Parameter {
        /// The ID of the node.
        node_id: crate::audio::graph::NodeId,
        /// The `Entity` of the node.
        entity: Entity,
        /// The parameter name.
        param_name: String,
        /// The parameter label.
        label: String,
    },
    /// Wire-specific context.
    Wire { entity: Entity },
    /// Port-specific context.
    Port {
        node_id: crate::audio::graph::NodeId,
        pin: String,
        entity: Entity,
    },
}

/// State controlling context menu visibility, coordinates, and search input.
#[derive(Resource, Default, Debug)]
pub struct ContextMenuState {
    /// Whether the menu is currently open.
    pub is_open: bool,
    /// Logical window position of the menu trigger.
    pub position: Vec2,
    /// Graph world position where spawned modules will be placed.
    pub world_position: Vec2,
    /// Active menu context variant.
    pub context: MenuContext,
    /// Search query filtering modules in `MenuContext::Global`.
    pub search_query: String,
    /// Set when `Enter` is pressed to spawn the first filtered module match.
    pub submit_first_match: bool,
    /// When `true`, expands the global module picker to full-window large-card mode.
    pub expanded_size: bool,
}

/// Marker component for the context menu root entity.
#[derive(Component, Debug)]
pub struct ContextMenu;

/// Marker for the full-screen backdrop intercepting outside clicks.
#[derive(Component, Debug)]
pub struct ContextMenuBackdrop;

/// Marker for the inner dialog container inside the context menu backdrop.
#[derive(Component, Debug)]
pub struct ContextMenuDialog;

/// Action executed when a menu item button is activated.
#[derive(Component, Debug, Clone)]
pub enum ContextMenuAction {
    /// Spawn a new node by canonical module name.
    SpawnNode(String),
    /// Replace all currently selected nodes with the chosen canonical module name.
    ReplaceSelected(String),
    /// Select a single node and open the `ReplaceSelected` module picker for it.
    OpenReplaceForNode(Entity),
    /// Delete a specific node.
    DeleteNode(crate::audio::graph::NodeId, Entity),
    /// Delete a wire.
    DeleteWire(Entity),
    /// Disconnect all wires from a port.
    DisconnectPort(crate::audio::graph::NodeId, String),
    /// Trigger MIDI learn for a specific parameter.
    MidiLearn(crate::audio::graph::NodeId, String),
    /// Toggle between standard and expanded large-card modal dimensions.
    ToggleModalExpand,
    /// Close the open context menu without side effects.
    CloseMenu,
}

/// Component identifying a clickable action item inside the context menu.
#[derive(Component, Debug)]
pub struct ContextMenuItem(pub ContextMenuAction);

/// Component for the Floating Action Button.
#[derive(Component, Debug)]
pub struct ContextMenuFab;
