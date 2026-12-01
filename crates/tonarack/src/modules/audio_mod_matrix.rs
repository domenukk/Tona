pub use audio_engine::modules::audio_mod_matrix::{AudioModMatrixNode, AudioModMatrixState};
use bevy::prelude::*;

const ICON_SVG_PATH: &str = "M4 7 H20 M4 12 H20 M4 17 H20 M7 4 V20 M12 4 V20 M17 4 V20 M7 7 h0.01 M17 12 h0.01 M12 17 h0.01";

/// 16x16 audio/control modulation matrix module preserving per-route curves, polarities, and mutes.
#[derive(Debug, Default)]
pub struct AudioModMatrixModule;

impl crate::core::module::TonaRackModule for AudioModMatrixModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "AudioModMatrix"
    }

    fn category(&self) -> &'static str {
        "Modulators"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(AudioModMatrixState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<AudioModMatrixState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(AudioModMatrixNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(matrix_node) = node.as_any_mut().downcast_mut::<AudioModMatrixNode>()
            && let Some(state) = node_data
                .state
                .as_any()
                .downcast_ref::<AudioModMatrixState>()
        {
            state.apply_to_node(matrix_node);
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(AudioModMatrixNode::NODE_DOC, self.name())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
