pub use audio_engine::modules::arranger::{ArrangerNode, ArrangerState};

#[derive(Debug, Default)]
pub struct ArrangerModule;

const ICON_SVG_PATH: &str = "M3 5 H11 V9 H3 Z M9 10.5 H20 V14.5 H9 Z M4 16 H14 V20 H4 Z M15 3 V21";

impl crate::core::module::TonaRackModule for ArrangerModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Arranger"
    }

    fn category(&self) -> &'static str {
        "Arrangement"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(ArrangerState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<ArrangerState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(ArrangerNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(arranger_node) = node.as_any_mut().downcast_mut::<ArrangerNode>()
            && let Some(state) = node_data.state.as_any().downcast_ref::<ArrangerState>()
        {
            *arranger_node.state = state.clone();
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(ArrangerNode::NODE_DOC, "Arranger")
    }

    fn build_ui(&self, commands: &mut bevy::prelude::Commands, parent: bevy::prelude::Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
