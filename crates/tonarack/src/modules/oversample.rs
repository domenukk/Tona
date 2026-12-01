//! Utilities for oversampling and anti-aliasing.
pub use audio_engine::modules::oversample::OversampleNode;
use bevy::prelude::*;

/// `OversampleModule` struct.
#[derive(Debug, Default)]
pub struct OversampleModule;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct OversampleState;
crate::impl_node_state!(OversampleState, "Oversample");

const ICON_SVG_PATH: &str =
    "M3 16 H6 V12 H9 V8 H12 V12 H15 V16 H18 V10 H21 M14 4 L18 8 M18 4 L14 8";

impl crate::core::module::TonaRackModule for OversampleModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Oversample"
    }

    fn category(&self) -> &'static str {
        "Utility"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(OversampleNode::new(Box::new(
            audio_engine::modules::mult::MultNode::default(),
        )))
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(OversampleState)
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }

    fn documentation(&self) -> &'static str {
        "Oversampling wrapper.\nReduces aliasing by processing at a higher internal sample rate."
    }
}
