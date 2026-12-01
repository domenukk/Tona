use audio_engine::graph::GraphNode;
use bevy::prelude::*;

use crate::audio::graph::{AudioNode, GraphPosition, HelperNodeName, NodeId};

/// Spawns a new audio node entity with the specified configuration.
pub fn spawn_node<S: std::hash::BuildHasher>(
    commands: &mut Commands,
    registry: &crate::core::module::ModuleRegistry,
    id: NodeId, // Pass specific ID for loading, or default for new
    name: &str,
    pos: Vec2,
    override_processor: Option<Box<dyn GraphNode>>,
    initial_settings: Option<std::collections::HashMap<String, f32, S>>,
) {
    // 1. Create Processor (Audio Thread)
    let processor: Box<dyn GraphNode> = if let Some(p) = override_processor {
        p
    } else {
        // Try Registry
        registry.spawn_audio_node(name).unwrap_or_else(|| {
            warn!("Unknown node type '{}', spawning Gain as fallback", name);
            Box::new(crate::modules::amplifier::AmplifierNode::default())
        })
    };

    let definition = processor.definition();
    // 2. Prepare Settings
    let settings: std::collections::HashMap<String, f32> =
        initial_settings.map_or_else(Default::default, |m| m.into_iter().collect());

    commands.spawn((
        AudioNode,
        id,
        HelperNodeName(name.to_string()),
        // AudioNodeDelegate(Arc::new(Mutex::new(processor))), // Legacy
        crate::audio::graph::PendingProcessor(processor),
        crate::core::module::ModuleTypeComponent(name.to_string()),
        GraphPosition(pos),
        crate::audio::graph::NodeDefinitionComponent(definition),
        super::graph::NodeSettings(settings),
        Transform::default(),
        GlobalTransform::default(),
    ));
}
