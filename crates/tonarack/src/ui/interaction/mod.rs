pub mod connection_rules;
pub mod node_drag;
pub mod pan_zoom;
pub mod params;
pub mod state;
pub mod systems;
pub mod wiring;

use bevy::prelude::*;
pub use connection_rules::{ConnectionRejectionReason, HoveredInvalidPort, PortDirection};
pub use params::GraphInteractions;
pub use state::{InteractionMode, InteractionState};
pub use systems::{handle_interactions, update_selection_visuals};

#[derive(Debug)]
pub struct GraphInteractionPlugin;
impl Plugin for GraphInteractionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InteractionState>().add_systems(
            Update,
            (
                handle_interactions.before(crate::ui::editor::sync_graph_scale),
                update_selection_visuals,
            ),
        );
    }
}
