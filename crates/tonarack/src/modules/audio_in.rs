//! Audio Input module for hardware input.
pub use audio_engine::modules::audio_in::AudioInNode;
use bevy::prelude::*;

/// `AudioInModule` struct.
#[derive(Debug, Default)]
pub struct AudioInModule;

const ICON_SVG_PATH: &str =
    "M9 5 A3 3 0 0 1 15 5 V11 A3 3 0 0 1 9 11 Z M6 11 A6 6 0 0 0 18 11 M12 17 V21 M8.5 21 H15.5";

impl crate::core::module::TonaRackModule for AudioInModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "AudioInput"
    }

    fn category(&self) -> &'static str {
        "Source"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(AudioInNode {})
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(audio_engine::modules::audio_in::AudioInState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<
            audio_engine::modules::audio_in::AudioInState,
        >(self.name(), raw_json)
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }

    fn documentation(&self) -> &'static str {
        "Hardware Audio Input.\nRoutes your microphone or line-in into the graph."
    }
}
