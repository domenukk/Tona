pub use audio_engine::modules::drum_machine::{DrumMachineNode, DrumMachineState};

#[derive(Debug, Default)]
pub struct DrumMachineModule;

const ICON_SVG_PATH: &str = "M3.5 3.5 H10 V10 H3.5 Z M14 3.5 H20.5 V10 H14 Z M3.5 14 H10 V20.5 H3.5 Z M14 14 H20.5 V20.5 H14 Z";

impl crate::core::module::TonaRackModule for DrumMachineModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Drum Machine"
    }

    fn category(&self) -> &'static str {
        "Source"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(DrumMachineState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<DrumMachineState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(DrumMachineNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(drum_node) = node.as_any_mut().downcast_mut::<DrumMachineNode>()
            && let Some(state) = node_data.state.as_any().downcast_ref::<DrumMachineState>()
        {
            drum_node.apply_drum_machine_state(state);
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(DrumMachineNode::NODE_DOC, "Drum Machine")
    }

    fn build_ui(&self, commands: &mut bevy::prelude::Commands, parent: bevy::prelude::Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
