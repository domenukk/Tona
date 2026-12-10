//! Frequency Modulation (FM) synthesis module.
//!
//! This module provides the `FMModule`, a 4-operator FM synthesizer with
//! flexible modulation routing and polyphonic support.

/// FM synthesizer node and its associated state, re-exported from the engine.
pub use audio_engine::modules::fm::{FmSynthNode, FmSynthState};
use bevy::prelude::*;

use crate::{audio::graph::GraphNode, core::module::TonaRackModule};

/// The `FmSynth` module provides a polyphonic 4-operator FM synthesizer.
///
/// Each operator features its own ratio, level, and ADSR envelope. A flexible
/// modulation matrix allows for complex routing between operators, including
/// feedback for noisy textures.
/// Default number of voices for the FM synth.
const DEFAULT_VOICES: usize = 16;

#[derive(Debug, Default)]
pub struct FmSynthModule;

const ICON_SVG_PATH: &str = "M2.5 12 C4 5 5.5 5 7 12 C8.5 19 9.5 19 10.5 12 C11.3 5 12.2 5 13 12 C13.8 19 14.8 19 16 12 C17.5 5 19.5 5 21.5 12";

impl TonaRackModule for FmSynthModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(FmSynthNode::NODE_DOC, self.name())
    }
    fn name(&self) -> &'static str {
        "FM"
    }

    fn category(&self) -> &'static str {
        "Source"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(FmSynthNode::new(DEFAULT_VOICES))
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(FmSynthState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<FmSynthState>(
            self.name(),
            raw_json,
        )
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::widgets::fm_panel::build_fm_synth_ui(
            commands,
            parent,
            &FmSynthNode::new(DEFAULT_VOICES),
        );
    }
}
