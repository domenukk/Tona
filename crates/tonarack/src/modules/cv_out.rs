//! Control Voltage Output module bridging the DSP Node into Bevy.

/// CV Out node and its associated state, re-exported from the engine.
pub use audio_engine::modules::cv_out::{ControlVoltageOutNode, CvMappingMode};
use bevy::prelude::*;

use crate::core::module::TonaRackModule;

/// `CvOutModule` struct.
#[derive(Debug, Default)]
pub struct CvOutModule;

const ICON_SVG_PATH: &str =
    "M12 4 A8 8 0 1 0 12 20 A8 8 0 1 0 12 4 M12 8.5 L10 12.5 H13.5 L11.5 16";

impl TonaRackModule for CvOutModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "CvOut"
    }

    fn category(&self) -> &'static str {
        "Utility"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::GraphNode> {
        Box::new(ControlVoltageOutNode::default())
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(audio_engine::modules::cv_out::ControlVoltageOutState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<
            audio_engine::modules::cv_out::ControlVoltageOutState,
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
        "Outputs control voltage signals from the audio graph to external hardware or other systems."
    }

    fn plugin(&self, _: &mut App) {}
}
