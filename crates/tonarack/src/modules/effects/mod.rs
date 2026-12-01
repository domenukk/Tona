//! Multi-effects processor module.
//!
//! This module provides the `EffectsModule`, which offers a chain of
//! common audio effects in a single unit.

/// Effects node and its associated state, re-exported from the engine.
pub use audio_engine::modules::effects_processor::{EffectsNode, EffectsState};
use bevy::prelude::*;

use crate::audio::graph::GraphNode;

/// The `Effects` module provides a versatile multi-effect chain.
///
/// It includes Distortion, Bitcrush, Decimator, Tremolo, and Chorus,
/// allowing for complex sound shaping without multiple individual modules.
#[derive(Debug, Default)]
pub struct EffectsModule;

const ICON_SVG_PATH: &str = "M3 12 H6 M6 8 H11 V16 H6 Z M11 12 H13 M13 8 H18 V16 H13 Z M18 12 H21";

impl crate::core::module::TonaRackModule for EffectsModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "EffectsProcessor"
    }

    fn category(&self) -> &'static str {
        "Effect"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(EffectsState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<EffectsState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(EffectsNode::default())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }

    fn documentation(&self) -> &'static str {
        "Multi-effects processor including Distortion, Bitcrush, Decimator, Tremolo, and Chorus."
    }
}

#[cfg(test)]
mod test;
