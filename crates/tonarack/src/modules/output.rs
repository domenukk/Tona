//! Final audio output module.
//!
//! This module provides the `OutputModule`, which serves as the final
//! sink in the audio graph, routing the signal to the hardware output.

use audio_engine::graph::GraphNode;
/// Re-exported nodes from the audio engine.
pub use audio_engine::modules::{
    mixer::MixerNode,
    oscillator::OscillatorNode,
    output::{OutputNode, OutputState},
};
use bevy::prelude::*;

use crate::core::module::TonaRackModule;

/// Marker component for the master output node entity in the ECS world.
#[derive(Component, Debug, Default, Reflect)]
pub struct MasterOutputNode;

/// The `Output` module is the final destination for processed audio.
///
/// It routes the combined mix from the audio graph to the system's output
/// device, typically after scaling and limiting are applied.
#[derive(Debug, Default)]
pub struct OutputModule;

const ICON_SVG_PATH: &str =
    "M4 9 H8 L13.5 5 V19 L8 15 H4 Z M16.5 9.5 A4 4 0 0 1 16.5 14.5 M18.5 7 A7 7 0 0 1 18.5 17";

impl TonaRackModule for OutputModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(OutputNode::NODE_DOC, self.name())
    }
    fn name(&self) -> &'static str {
        "Output"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(OutputState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<OutputState>(self.name(), raw_json)
    }

    fn category(&self) -> &'static str {
        "Output"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(OutputNode::new(None))
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
