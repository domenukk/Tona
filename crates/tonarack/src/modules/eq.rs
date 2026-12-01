//! Multi-band equalizer module.
//!
//! This module provides the `EqModule`, which incorporates a flexible EQ
//! for sculpting the frequency response of audio signals. It also includes
//! a visualization plugin for real-time spectral analysis.

use audio_engine::modules::eq::EqNode as CoreEqNode;
pub use audio_engine::modules::eq::{EqNode, EqState};
use bevy::prelude::*;
#[cfg(feature = "std")]
use rtrb::Producer;

/// Bevy plugin for the EQ module, handling visualization setup.
#[derive(Debug)]
pub struct EqPlugin;

impl Plugin for EqPlugin {
    #[cfg(feature = "std")]
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            (prepare_eq_node_system, ApplyDeferred)
                .chain()
                .before(crate::audio::backend::sync_audio_graph),
        );
    }

    #[cfg(not(feature = "std"))]
    fn build(&self, _: &mut App) {}
}

/// Ring buffer capacity (in samples) feeding EQ spectral visualization.
#[cfg(feature = "std")]
const EQ_RING_BUFFER_SIZE: usize = 8192;

#[cfg(feature = "std")]
type UnpreparedEqQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static crate::core::module::ModuleTypeComponent),
    (
        Added<crate::core::module::ModuleTypeComponent>,
        Without<crate::modules::visualizer::visualization::AudioVisualizationStream>,
    ),
>;

#[cfg(feature = "std")]
fn create_eq_node(producer: Option<Producer<f32>>) -> CoreEqNode {
    let mut node = CoreEqNode::default();
    if let Some(p) = producer {
        node.producer = Some(audio_engine::graph::SendProducer(p));
    }
    node
}

#[cfg(feature = "std")]
fn prepare_eq_node_system(mut commands: Commands, query: UnpreparedEqQuery) {
    for (entity, module_type) in &query {
        if module_type.0 == "Eq" {
            crate::modules::visualizer::visualization::prepare_visualization_node(
                &mut commands,
                entity,
                create_eq_node,
                EQ_RING_BUFFER_SIZE,
            );

            commands
                .entity(entity)
                .insert(crate::modules::visualizer::VisualizerBuffer::default());
        }
    }
}

/// The `Eq` module provides a multi-band equalizer.
///
/// It allows for precise control over the frequency balance of an audio signal,
/// featuring multiple bands with adjustable frequency, gain, and Q factor.
#[derive(Debug, Default)]
pub struct EqModule;

const ICON_SVG_PATH: &str =
    "M2.5 13 Q6.5 6 10.5 13 T18.5 13 L21.5 13 M6.5 9.5 h0.01 M14.5 16.5 h0.01";

impl crate::core::module::TonaRackModule for EqModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Eq"
    }
    fn category(&self) -> &'static str {
        "Effect"
    }
    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(EqState::default())
    }
    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<EqState>(self.name(), raw_json)
    }
    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(CoreEqNode::default())
    }
    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(CoreEqNode::NODE_DOC, self.name())
    }
    #[cfg(feature = "std")]
    fn setup_node_entity(&self, commands: &mut Commands, node_entity: Entity) {
        crate::modules::visualizer::visualization::prepare_visualization_node(
            commands,
            node_entity,
            create_eq_node,
            EQ_RING_BUFFER_SIZE,
        );
        commands
            .entity(node_entity)
            .insert(crate::modules::visualizer::VisualizerBuffer::default());
    }
    #[cfg(not(feature = "std"))]
    fn setup_node_entity(&self, _: &mut Commands, _: Entity) {}
    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }
}
