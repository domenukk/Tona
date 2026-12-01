//! User interface for the Tona DAW.
//!
//! Contains the graph editor, arrangement view, context menus,
//! keybindings, and custom widgets.

/// Context menu UI and logic.
#[cfg(feature = "all_nodes")]
pub mod arrangement_view;
pub mod context_menu;
/// Performance diagnostics overlay (toggle with F3).
pub mod diagnostics_overlay;
pub mod keybindings;

/// Main graph editor logic and components.
pub mod editor;
/// Interaction handling (drag, zoom, pan).
pub mod interaction;
/// Graph interaction logic (node dragging, wiring, ports).
pub mod interactions;
/// Manual layout jobs for custom node logic.
pub mod layout_jobs;
pub mod macos_menu;
/// Custom materials for UI widgets.
pub mod materials;

pub mod file_browser;
pub mod file_dialog_web;
pub mod library_browser;

/// Physics for playful interaction.
pub mod physics;

pub mod library;
pub mod presets;

pub mod android_ux;
pub mod auto_builder;
/// Main UI plugin registration.
pub mod plugin;
/// Screenshot Utils
pub mod screenshot_utils;
/// Multi-node marquee box-select, batch move/remove/replace, and module grouping.
pub mod selection_tools;
/// Sync UI with State.
pub mod sync;
pub mod tape_transport;
/// UI Theme definitions (colors, fonts).
pub mod theme;
/// Top Panel UI (Save/Load/Clear/BPM).
#[cfg(feature = "std")]
pub mod top_panel;
/// Helper functions for UI actions (spawn nodes, connections).
pub mod ui_actions;
pub mod undo;
/// Node/Port View Map (Screen Coordinates).
pub mod view_map;
pub mod wave_editor;
/// Mobile Web (`wasm32`) native OS soft-keyboard `<input>` bridge for search and text fields.
pub mod web_ime;
/// UI Widgets (Knobs, Sliders, Nodes, etc.).
pub mod widgets;

use bevy::prelude::*;

/// Recursively despawns an entity and all its children.
/// Used as a replacement for `despawn_recursive` when the hierarchy trait is missing.
pub fn despawn_with_children(
    commands: &mut Commands,
    entity: Entity,
    children_query: &Query<&Children>,
) {
    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            despawn_with_children(commands, child, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}

/// Recursively despawns an entity and all its children using World access.
pub fn world_despawn_recursive(world: &mut World, entity: Entity) {
    if let Some(children) = world.get::<Children>(entity) {
        let child_entities: Vec<Entity> = children.iter().collect();
        for child in child_entities {
            world_despawn_recursive(world, child);
        }
    }
    if world.get_entity(entity).is_ok() {
        world.despawn(entity);
    }
}
