pub use audio_engine::modules::additive::{AdditiveNode, AdditiveState};

#[derive(Debug, Default)]
pub struct AdditiveModule;

const ICON_SVG_PATH: &str = "M3 19 H21 M5 19 V5 M8.5 19 V8 M12 19 V10.5 M15.5 19 V13 M19 19 V15.5";

impl crate::core::module::TonaRackModule for AdditiveModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Additive"
    }

    fn category(&self) -> &'static str {
        "Source"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(AdditiveState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<AdditiveState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(AdditiveNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(add_node) = node.as_any_mut().downcast_mut::<AdditiveNode>()
            && let Some(state) = node_data.state.as_any().downcast_ref::<AdditiveState>()
        {
            add_node.gain = state.gain;
            add_node.mix = state.mix;
            add_node.blur = state.blur;
            add_node.attack = state.attack;
            add_node.decay = state.decay;
            add_node.sustain = state.sustain;
            add_node.release = state.release;
            add_node.inharmonicity = state.inharmonicity;
            add_node.partials_count = state.partials_count;
            add_node.tilt = state.tilt;
            add_node.even_odd = state.even_odd;
            add_node.fund = state.fund;
            add_node.shimmer = state.shimmer;
            add_node.spread = state.spread;
            add_node.env_rate = state.env_rate;
            add_node.percussion = state.percussion;
            if state.magnitudes.len() == add_node.magnitudes.len() {
                add_node.magnitudes.copy_from_slice(&state.magnitudes);
                add_node
                    .smoothed_magnitudes
                    .copy_from_slice(&state.magnitudes);
            } else {
                add_node.recompute_magnitudes();
                add_node
                    .smoothed_magnitudes
                    .copy_from_slice(&add_node.magnitudes);
            }
            add_node.prev_fund = add_node.fund;
            add_node.prev_partials_count = add_node.partials_count;
            add_node.prev_tilt = add_node.tilt;
            add_node.prev_even_odd = add_node.even_odd;
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(AdditiveNode::NODE_DOC, "Additive")
    }

    fn build_ui(&self, commands: &mut bevy::prelude::Commands, parent: bevy::prelude::Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
