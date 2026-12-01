use std::sync::Arc;

use audio_engine::graph::{GraphMessage, GraphNode};
use bevy::prelude::*;
use tonarack::{
    audio::{
        backend::{AudioBackend, SyncState},
        graph::{AudioGraph, NodeDefinitionComponent, NodeId, Wire},
    },
    core::{
        module::{ModuleTypeComponent, TonaRackModule},
        state::{NodeData, NodeMetadata, TonaRackState},
    },
    modules::voice_combiner::{
        MAX_VOICE_COMBINER_LANES, UpdateCombinerCount, VoiceCombinerModule, VoiceCombinerNode,
        VoiceCombinerPortState, extract_voice_lane,
    },
    ui::widgets::{
        node::NodeInputContainer,
        ports::{Port, PortPlugin},
    },
};

const UPDATED_VOICE_COUNT: usize = 16;

#[test]
fn test_voice_combiner_module_name_and_dynamic_lanes() {
    let module = VoiceCombinerModule;
    assert_eq!(module.name(), "Voice Combiner");
    assert_eq!(extract_voice_lane("in0"), Some(0));
    assert_eq!(extract_voice_lane("in7"), Some(7));
    assert_eq!(extract_voice_lane("in12"), Some(12));
    assert_eq!(
        extract_voice_lane(&format!("in{MAX_VOICE_COMBINER_LANES}")),
        None
    );

    let mut node = VoiceCombinerNode::default();
    node.handle_message(GraphMessage::Custom(Arc::new(UpdateCombinerCount {
        count: UPDATED_VOICE_COUNT,
    })));
    assert_eq!(node.input_count, UPDATED_VOICE_COUNT as f32);
    assert_eq!(node.definition().inputs.len(), UPDATED_VOICE_COUNT);
}

#[test]
fn test_voice_combiner_dynamic_ui_spawns_lanes_beyond_8() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), PortPlugin));
    app.init_asset::<Font>();
    app.init_resource::<AudioBackend>();
    app.init_resource::<TonaRackState>();
    app.init_resource::<AudioGraph>();
    app.init_resource::<SyncState>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    let module = VoiceCombinerModule;
    module.plugin(&mut app);

    let combiner_uuid = uuid::Uuid::from_u128(300);
    let combiner_id = NodeId(combiner_uuid);
    let src_id = NodeId(uuid::Uuid::from_u128(400));

    app.world_mut()
        .resource_mut::<SyncState>()
        .spawned_nodes
        .insert(combiner_id);
    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .insert(
            combiner_uuid,
            NodeData {
                name: None,
                position: Vec2::ZERO,
                state: module.default_state(),
                metadata: NodeMetadata::new(),
                group_id: None,
            },
        );

    let default_node = VoiceCombinerNode::default();
    let root = app
        .world_mut()
        .spawn((
            Node::default(),
            combiner_id,
            ModuleTypeComponent("Voice Combiner".to_string()),
            NodeDefinitionComponent(default_node.definition()),
        ))
        .id();
    let in_container = app
        .world_mut()
        .spawn((Node::default(), NodeInputContainer))
        .id();
    app.world_mut().entity_mut(root).add_child(in_container);

    // Connect voice lane 9 ("in9") -> should dynamically spawn up to in10 (target_lanes = 11)
    app.world_mut()
        .resource_mut::<AudioGraph>()
        .wires
        .push(Wire {
            source_node: src_id,
            source_pin: "out".to_string(),
            target_node: combiner_id,
            target_pin: "in9".to_string(),
        });

    app.update();
    app.update();

    let port_state = app
        .world()
        .get::<VoiceCombinerPortState>(root)
        .copied()
        .expect("VoiceCombinerPortState should be attached");
    assert_eq!(port_state.spawned_in_channels, 11);

    let spawned_pins: std::collections::HashSet<String> = {
        let mut q = app.world_mut().query::<&Port>();
        q.iter(app.world()).map(|p| p.pin_id.clone()).collect()
    };
    for expected in ["in8", "in9", "in10"] {
        assert!(
            spawned_pins.contains(expected),
            "Missing dynamically spawned Voice Combiner port {expected}"
        );
    }
}
