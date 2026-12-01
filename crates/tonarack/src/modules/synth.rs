//! Subtractive synthesizer module.
//!
//! This module provides the `SynthModule`, which combines an oscillator,
//! filter, and envelope into a single playable instrument.

/// Synth node and its associated state, re-exported from the engine.
pub use audio_engine::modules::synth::{SynthNode, SynthState};
use bevy::prelude::*;

const MODULE_NAME: &str = "Synth";
const MODULE_CATEGORY: &str = "Source";
const PARAM_GAIN: &str = "gain";

/// The `Synth` module provides a complete subtractive synthesis voice.
///
/// It simplifies sound design by integrating the most common components
/// (Oscillator, Filter, ADSR Envelope) into a single module with a
/// streamlined interface.
#[derive(Debug)]
pub struct SynthModule {
    pub max_voices: usize,
}

impl Default for SynthModule {
    fn default() -> Self {
        Self {
            max_voices: audio_engine::modules::synth::DEFAULT_MAX_VOICES,
        }
    }
}

const ICON_SVG_PATH: &str = "M3 17 L9 6 V17 L15 6 V17 L21 11";

impl crate::core::module::TonaRackModule for SynthModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        MODULE_NAME
    }
    fn category(&self) -> &'static str {
        MODULE_CATEGORY
    }
    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(SynthState::default())
    }
    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<SynthState>(self.name(), raw_json)
    }
    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(SynthNode::new(self.max_voices))
    }
    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        for param in node.parameters() {
            if let Some(val) = node_data.state.get_parameter(&param.name) {
                node.set_parameter(&param.name, val);
            }
        }
        if let Some(val) = node_data.state.get_parameter(PARAM_GAIN) {
            node.set_parameter(PARAM_GAIN, val);
        }
        if let Some(synth_state) = node_data.state.as_any().downcast_ref::<SynthState>() {
            node.handle_message(audio_engine::graph::GraphMessage::Custom(
                std::sync::Arc::new(synth_state.clone()),
            ));
        }
    }
    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(SynthNode::NODE_DOC, self.name())
    }
    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(), // UI builder uses default node params
        );
    }
}
