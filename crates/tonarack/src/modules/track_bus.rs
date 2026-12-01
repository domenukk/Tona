pub use audio_engine::modules::track_bus::{TrackBusNode, TrackBusState};
use bevy::prelude::*;

/// `TrackBusModule` struct.
#[derive(Debug, Default)]
pub struct TrackBusModule;

const ICON_SVG_PATH: &str = "M3 6 H11 L15 12 H21 M3 12 H15 M3 18 H11 L15 12";

impl crate::core::module::TonaRackModule for TrackBusModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "TrackBus"
    }

    fn category(&self) -> &'static str {
        "Utilities"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(TrackBusNode::new(None))
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(TrackBusState {})
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<TrackBusState>(
            self.name(),
            raw_json,
        )
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }

    fn documentation(&self) -> &'static str {
        "Internal Track Bus Input."
    }
}
