//! Partitioned FFT convolution module with persisted impulse-response hydration.

use audio_engine::graph::GraphNode;
pub use audio_engine::modules::convolution::{ConvolutionNode, ConvolutionState};
use bevy::prelude::*;

use crate::core::module::TonaRackModule;

const CONVOLUTION_MODULE_NAME: &str = "Convolution";
const CONVOLUTION_MODULE_CATEGORY: &str = "Effects";
/// Default MIDI note slot carried on `LoadSample` messages when loading an impulse response.
#[cfg(not(target_arch = "wasm32"))]
const CONVOLUTION_IR_NOTE: u8 = 60;

/// Bevy module wrapper for [`ConvolutionNode`] that restores persisted impulse responses on load.
#[derive(Debug, Default)]
pub struct ConvolutionModule;

const ICON_SVG_PATH: &str =
    "M3 18 H21 M6 18 V5 M9 18 V9 M12 18 V12 M15 18 V14.5 M18 18 V16.5 M6 5 Q11 14 20 17";

impl TonaRackModule for ConvolutionModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        CONVOLUTION_MODULE_NAME
    }

    fn category(&self) -> &'static str {
        CONVOLUTION_MODULE_CATEGORY
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(ConvolutionState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<ConvolutionState>(
            CONVOLUTION_MODULE_NAME,
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(ConvolutionNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        for param in node.parameters() {
            if let Some(val) = node_data.state.get_parameter(&param.name) {
                node.set_parameter(&param.name, val);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(state) = node_data.state.as_any().downcast_ref::<ConvolutionState>()
            && let Some(path) = state.ir_path.as_deref()
            && !path.is_empty()
        {
            match crate::audio::decoder::decode_audio_file(std::path::Path::new(path)) {
                Ok(decoded) => {
                    node.handle_message(audio_engine::graph::GraphMessage::LoadSample {
                        note: CONVOLUTION_IR_NOTE,
                        data: std::sync::Arc::new(decoded.samples),
                        sample_rate: Some(decoded.sample_rate as f32),
                        channels: Some(decoded.channels as usize),
                        note_range: None,
                        velocity_range: None,
                        base_bpm: None,
                        layer: 0,
                    });
                }
                Err(err) => {
                    bevy::log::warn!("ConvolutionModule failed to decode IR '{path}': {err}");
                }
            }
        }
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(state) = node_data.state.as_any().downcast_ref::<ConvolutionState>()
            && let Some(path) = state.ir_path.as_deref()
            && !path.is_empty()
        {
            let path_clone = path.to_string();
            commands.queue(move |world: &mut World| {
                let Some(&node_id) = world.get::<crate::audio::graph::NodeId>(entity) else {
                    return;
                };
                #[cfg(feature = "super-nodes")]
                if world.contains_resource::<bevy::ecs::message::Messages<
                    crate::modules::sampler::LoadSampleFromPath,
                >>() {
                    world.write_message(crate::modules::sampler::LoadSampleFromPath {
                        node_id,
                        path: path_clone,
                        trigger_preview: false,
                    });
                    return;
                }
                #[cfg(not(target_arch = "wasm32"))]
                match crate::audio::decoder::decode_audio_file(std::path::Path::new(&path_clone)) {
                    Ok(decoded) => {
                        if let Some(backend) =
                            world.get_resource::<crate::audio::backend::AudioBackend>()
                            && let Err(err) = backend.command_sender.send(
                                crate::audio::backend::AudioCommand::LoadSample {
                                    node_id: node_id.into(),
                                    note: CONVOLUTION_IR_NOTE,
                                    data: std::sync::Arc::new(decoded.samples),
                                    sample_rate: Some(decoded.sample_rate as f32),
                                    channels: Some(decoded.channels as usize),
                                    base_bpm: None,
                                    layer: 0,
                                },
                            )
                        {
                            bevy::log::warn!(
                                "ConvolutionModule failed to send LoadSample for IR '{path_clone}': {err:?}"
                            );
                        }
                    }
                    Err(err) => {
                        bevy::log::warn!(
                            "ConvolutionModule failed to decode IR '{path_clone}': {err}"
                        );
                    }
                }
            });
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(ConvolutionNode::NODE_DOC, CONVOLUTION_MODULE_NAME)
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
        #[cfg(feature = "super-nodes")]
        crate::modules::sampler::spawn_sample_load_button(
            commands,
            parent,
            "Load Impulse",
            "ir_path",
        );
    }
}

#[cfg(all(test, feature = "super-nodes"))]
mod tests {
    use super::*;
    use crate::{
        audio::graph::NodeId,
        core::state::{NodeData, NodeMetadata},
        modules::sampler::LoadSampleFromPath,
    };

    #[test]
    fn test_hydrate_node_emits_load_sample_from_path_for_saved_ir() {
        let mut app = App::new();
        app.add_message::<LoadSampleFromPath>();

        let node_id = NodeId::new();
        let entity = app.world_mut().spawn(node_id).id();
        let node_data = NodeData {
            state: Box::new(ConvolutionState {
                mix: 0.75,
                ir_path: Some("assets/ir/hall.wav".to_string()),
            }),
            name: None,
            position: Vec2::ZERO,
            metadata: NodeMetadata::new(),
            group_id: None,
        };

        {
            let mut commands = app.world_mut().commands();
            ConvolutionModule.hydrate_node(&mut commands, entity, &node_data);
        }
        app.update();

        let messages = app.world().resource::<Messages<LoadSampleFromPath>>();
        let mut cursor = messages.get_cursor();
        let emitted: Vec<&LoadSampleFromPath> = cursor.read(messages).collect();
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].node_id, node_id);
        assert_eq!(emitted[0].path, "assets/ir/hall.wav");
        assert!(!emitted[0].trigger_preview);
    }

    #[test]
    fn test_hydrate_node_ignores_missing_or_empty_ir_path() {
        let mut app = App::new();
        app.add_message::<LoadSampleFromPath>();

        let entity = app.world_mut().spawn(NodeId::new()).id();
        for ir_path in [None, Some(String::new())] {
            let node_data = NodeData {
                state: Box::new(ConvolutionState { mix: 0.5, ir_path }),
                name: None,
                position: Vec2::ZERO,
                metadata: NodeMetadata::new(),
                group_id: None,
            };
            let mut commands = app.world_mut().commands();
            ConvolutionModule.hydrate_node(&mut commands, entity, &node_data);
            app.update();
        }

        let messages = app.world().resource::<Messages<LoadSampleFromPath>>();
        let mut cursor = messages.get_cursor();
        assert_eq!(cursor.read(messages).count(), 0);
    }
}
