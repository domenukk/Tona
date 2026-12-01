//! Granular synthesis module.
//!
//! This module provides the `GranularModule`, which implements
//! state-of-the-art granular synthesis for texture generation and
//! time-stretching effects.

pub use audio_engine::modules::granular::{GranularNode, GranularState as EngineState};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::core::module::TonaRackModule;

/// The `Granular` module provides texture synthesis from audio samples.
#[derive(Debug, Default)]
pub struct GranularModule;

const ICON_SVG_PATH: &str = "M3.5 17.5 Q12 4.5 20.5 17.5 M8 13 h0.01 M11 9.5 h0.01 M14 11 h0.01 M16.5 14.5 h0.01 M12 15.5 h0.01 M9.5 16.5 h0.01";

impl TonaRackModule for GranularModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Granular Sampler"
    }

    fn category(&self) -> &'static str {
        "Instruments"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(GranularNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        for param in node.parameters() {
            if let Some(val) = node_data.state.get_parameter(&param.name) {
                node.set_parameter(&param.name, val);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(state) = node_data
            .state
            .as_any()
            .downcast_ref::<GranularModuleState>()
        {
            let sample_path = state
                .sample_path
                .as_deref()
                .unwrap_or("assets/audio/test_beep.wav");
            match crate::audio::decoder::decode_audio_file(std::path::Path::new(sample_path)) {
                Ok(decoded) => {
                    node.handle_message(audio_engine::graph::GraphMessage::LoadSample {
                        note: 60,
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
                    bevy::log::warn!("GranularModule failed to decode '{sample_path}': {err}");
                }
            }
        }
    }

    fn spawn_audio_node_with_state(
        &self,
        node_data: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn audio_engine::graph::GraphNode> {
        let mut node = GranularNode::default();
        if let Some(data) = node_data {
            self.apply_state_to_audio_node(&mut node, data);
        }
        Box::new(node)
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(GranularModuleState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_wrapped_or_engine_node_state(
            self.name(),
            raw_json,
            |engine_state: EngineState| GranularModuleState {
                sample_path: None,
                engine_state,
            },
        )
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        #[cfg(feature = "super-nodes")]
        if let Some(state) = node_data
            .state
            .as_any()
            .downcast_ref::<GranularModuleState>()
        {
            let chosen_path = if cfg!(target_arch = "wasm32") {
                Some(
                    state
                        .sample_path
                        .clone()
                        .unwrap_or_else(|| "assets/audio/ambient_pad_chord.wav".to_string()),
                )
            } else {
                state.sample_path.clone()
            };
            if let Some(path_clone) = chosen_path {
                commands.queue(move |world: &mut World| {
                    if let Some(node_id) = world.get::<crate::audio::graph::NodeId>(entity) {
                        world.write_message(crate::modules::sampler::LoadSampleFromPath {
                            node_id: *node_id,
                            path: path_clone,
                            trigger_preview: false,
                        });
                    }
                });
            }
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::widgets::grain_view::spawn_grain_view(commands, parent, None);

        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
        #[cfg(feature = "super-nodes")]
        crate::modules::sampler::spawn_sample_load_button(
            commands,
            parent,
            "Load Sample",
            "sample_path",
        );
    }

    fn documentation(&self) -> &'static str {
        "Granular synthesis node for texture and cloud generation."
    }
}

/// Persistent state for the Granular module.
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "state is plain serializable data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GranularModuleState {
    /// The `sample_path`.
    pub sample_path: Option<String>,
    /// The `engine_state`.
    pub engine_state: EngineState,
}

serde_anymap::impl_serdeany!(GranularModuleState);

#[cfg_attr(feature = "std", typetag::serde)]
impl crate::core::state::NodeState for GranularModuleState {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn clone_box(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(self.clone())
    }
    fn module_name(&self) -> &'static str {
        "Granular Sampler"
    }
    fn as_raw(&self) -> *const std::ffi::c_void {
        core::ptr::from_ref::<Self>(self).cast::<std::ffi::c_void>()
    }
    fn as_raw_mut(&mut self) -> *mut std::ffi::c_void {
        core::ptr::from_mut::<Self>(self).cast::<std::ffi::c_void>()
    }

    fn parameter_index(&self, name: &str) -> Option<u32> {
        self.engine_state.parameter_index(name)
    }

    fn set_parameter(&mut self, name: &str, value: audio_engine::graph::DataValue) {
        self.engine_state.set_parameter(name, value);
    }

    fn get_parameter(&self, name: &str) -> Option<audio_engine::graph::DataValue> {
        self.engine_state.get_parameter(name)
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        self.engine_state.set_parameter_fast(idx, value);
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        self.engine_state.get_parameter_fast(idx)
    }

    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if name == "sample_path" {
            self.sample_path = Some(value.to_string());
        }
    }

    fn get_string_parameter(&self, name: &str) -> Option<String> {
        if name == "sample_path" {
            self.sample_path.clone()
        } else {
            None
        }
    }
}
