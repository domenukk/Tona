pub use audio_engine::modules::wavetable::{WavetableNode, WavetableState};

#[derive(Debug, Default)]
pub struct WavetableModule;

const ICON_SVG_PATH: &str =
    "M3 16.5 Q7.5 12 12 16.5 T21 16.5 M3 12 Q7.5 7.5 12 12 T21 12 M3 7.5 Q7.5 3 12 7.5 T21 7.5";

impl crate::core::module::TonaRackModule for WavetableModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Wavetable"
    }

    fn category(&self) -> &'static str {
        "Source"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(WavetableState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<WavetableState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(WavetableNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(state) = node_data.state.as_any().downcast_ref::<WavetableState>() {
            node.handle_message(audio_engine::graph::GraphMessage::Custom(
                std::sync::Arc::new(state.clone()),
            ));
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(WavetableNode::NODE_DOC, "Wavetable")
    }

    fn build_ui(&self, commands: &mut bevy::prelude::Commands, parent: bevy::prelude::Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::module::TonaRackModule;

    #[test]
    fn apply_state_to_audio_node_hydrates_all_wavetable_fields() {
        let module = WavetableModule;
        let mut node = module.spawn_audio_node();
        let state = WavetableState {
            frequency: 220.0,
            pitch: 12.0,
            morph: 0.75,
            oversample: true,
            spectral_morph: 2.5,
            ..WavetableState::default()
        };
        let node_data = crate::core::state::NodeData {
            name: None,
            group_id: None,
            position: bevy::prelude::Vec2::ZERO,
            state: Box::new(state),
            metadata: crate::core::state::NodeMetadata::default(),
        };

        module.apply_state_to_audio_node(node.as_mut(), &node_data);

        let wt = node
            .as_any()
            .downcast_ref::<WavetableNode>()
            .expect("node must be WavetableNode");
        assert!((wt.freq - 220.0).abs() < f32::EPSILON);
        assert!((wt.param_freq - 220.0).abs() < f32::EPSILON);
        assert!((wt.pitch - 12.0).abs() < f32::EPSILON);
        assert!((wt.param_morph - 0.75).abs() < f32::EPSILON);
        assert!((wt.param_oversample - 1.0).abs() < f32::EPSILON);
        assert!((wt.spectral_morph_amount - 1.0).abs() < f32::EPSILON);
    }
}
