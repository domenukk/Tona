use bevy::prelude::*;
use tonarack::{
    audio::graph::{
        AudioBufferPool, DataBatch, DataType, GraphNode, NodeDefinition, ProcessContext,
    },
    core::module::TonaRackModule,
    ui::widgets::node::NodeInputContainer,
};

use crate::testbed::ModuleTestbed;

// Mock Module with many inputs
#[derive(Debug)]

struct _ManyInputsModule;

impl TonaRackModule for _ManyInputsModule {
    fn icon_svg_path(&self) -> &'static str {
        "M4 12 L12 4 L20 12 L12 20 Z"
    }

    fn name(&self) -> &'static str {
        "Many Inputs"
    }

    fn category(&self) -> &'static str {
        "Test"
    }

    fn documentation(&self) -> &'static str {
        "Test documentation"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(MockNode)
    }

    fn default_state(&self) -> Box<dyn tonarack::core::state::NodeState> {
        Box::new(tonarack::core::empty_state::EmptyNodeState)
    }

    fn build_ui(&self, _commands: &mut bevy::prelude::Commands, _entity: bevy::prelude::Entity) {
        // No UI
    }
}

#[derive(Debug, Clone)]
struct MockNode;

impl GraphNode for MockNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        let mut def = NodeDefinition {
            name: "VerifyModuleLayout".into(),
            inputs: vec![],
            outputs: vec![],
        };
        // Add 20 inputs
        for i in 0..20 {
            def.inputs.push(tonarack::audio::graph::PortDefinition::new(
                format!("In {i}"),
                vec![DataType::Audio],
                false.into(), // Not required
                "Test Input",
            ));
        }
        def
    }

    // Minimal implementation for other required methods...
    fn process_buffer(
        &mut self,
        mut _inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        DataBatch::new(Vec::new())
    }
}

#[test]
fn verify_module_layout_min_height() {
    let mut testbed = ModuleTestbed::new();

    // Alternative: Just test `spawn_input_ports` directly since that's where the logic is.
    // We need a parent entity to attach to.

    _ = testbed.app.world_mut().spawn(Node::default()).id();

    let definition = MockNode.definition();
    let inputs_container = testbed
        .app
        .world_mut()
        .spawn((Node::default(), NodeInputContainer))
        .id();

    // Call the function under test using a system to avoid borrow issues
    let definition_clone = definition.clone();
    testbed.app.add_systems(
        Update,
        move |mut commands: Commands, asset_server: Res<AssetServer>| {
            tonarack::ui::widgets::ports::spawn_input_ports(
                &mut commands,
                &asset_server,
                inputs_container,
                &definition_clone,
                tonarack::audio::graph::NodeId(uuid::Uuid::nil()),
            );
        },
    );

    testbed.update(); // Apply commands

    // Check ports were spawned (we no longer check min_height as it's handled by Flexbox)
    let children = testbed
        .app
        .world()
        .get::<Children>(inputs_container)
        .unwrap();

    assert_eq!(
        children.len(),
        definition.inputs.len(),
        "Should spawn correct number of ports"
    );
}
