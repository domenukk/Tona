pub use audio_engine::modules::performance_fx::{PerformanceFxNode, PerformanceFxState};

#[derive(Debug, Default)]
pub struct PerformanceFxModule;

const ICON_SVG_PATH: &str =
    "M4 4 H20 V20 H4 Z M12 4 V20 M4 12 H20 M15.5 8.5 A1.5 1.5 0 1 0 15.5 8.51";

impl crate::core::module::TonaRackModule for PerformanceFxModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Performance FX"
    }

    fn category(&self) -> &'static str {
        "Effect"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(PerformanceFxState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<PerformanceFxState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(PerformanceFxNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(fx_node) = node.as_any_mut().downcast_mut::<PerformanceFxNode>()
            && let Some(state) = node_data
                .state
                .as_any()
                .downcast_ref::<PerformanceFxState>()
        {
            fx_node.stutter = state.stutter;
            fx_node.tape_stop = state.tape_stop;
            fx_node.bitcrush = state.bitcrush;
            fx_node.filter_sweep = state.filter_sweep;
            fx_node.reverse = state.reverse;
            fx_node.avalanche = state.avalanche;
            fx_node.stutter_div = state.stutter_division;
            fx_node.gate = state.gate;
            fx_node.pitch_rise = state.pitch_rise;
            fx_node.mix = state.mix;
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(PerformanceFxNode::NODE_DOC, "Performance FX")
    }

    fn build_ui(&self, commands: &mut bevy::prelude::Commands, parent: bevy::prelude::Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
