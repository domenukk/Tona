//! Context menu UI: spawn logic, state tracking, hover feedback, and interaction systems.

mod global_menu;
pub mod spawn;
pub mod state;
pub mod systems;
pub mod tests;

use bevy::prelude::*;
pub use spawn::*;
pub use state::*;
pub use systems::*;

/// Plugin for handling the context menu.
#[derive(Debug)]
pub struct ContextMenuPlugin;

impl Plugin for ContextMenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ContextMenuState>().add_systems(
            Update,
            (
                handle_context_menu_input,
                handle_context_menu_interactions,
                update_context_menu_hover_visuals,
                handle_fab_interaction,
                update_context_menu_ui,
            )
                .chain(),
        );
    }
}
