use audio_engine::graph::GraphNode;
pub use audio_engine::modules::audio_to_midi::AudioToMidiState;

use crate::core::module::TonaRackModule;

/// The `AudioToMidi` module layout.
#[derive(Debug, Default)]
pub struct AudioToMidiModule;

const ICON_SVG_PATH: &str = "M3 12 C4.5 7 6.5 7 8 12 C9.5 17 11 17 12 12 M13 12 H16 M17 17 A2 1.8 0 1 0 21 17 A2 1.8 0 1 0 17 17 M21 17 V6 L16 8";

impl TonaRackModule for AudioToMidiModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        "Audio to MIDI Converter"
    }

    fn name(&self) -> &'static str {
        "Audio To Midi"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(AudioToMidiState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<AudioToMidiState>(
            self.name(),
            raw_json,
        )
    }

    fn category(&self) -> &'static str {
        "Utilities"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(audio_engine::modules::audio_to_midi::AudioToMidiNode::default())
    }

    fn build_ui(&self, commands: &mut bevy::prelude::Commands, parent: bevy::prelude::Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
