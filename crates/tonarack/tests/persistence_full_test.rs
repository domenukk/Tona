use bevy::prelude::*;
use tonarack::{
    audio::{
        graph::{AudioBufferPool, AudioGraph, NodeId, ProcessContext},
        persistence::{LoadGraphEvent, SaveGraphEvent},
    },
    core::state::TonaRackState,
    ui::{editor::GraphEditorWorld, physics::NodePhysics, widgets::cables_3d::Cable3d},
};

#[derive(Debug, Default)]
struct TestEmptyModule;

impl tonarack::core::module::TonaRackModule for TestEmptyModule {
    fn icon_svg_path(&self) -> &'static str {
        "M4 12 L12 4 L20 12 L12 20 Z"
    }

    fn name(&self) -> &'static str {
        "Empty"
    }
    fn category(&self) -> &'static str {
        "Test"
    }
    fn documentation(&self) -> &'static str {
        "Test documentation"
    }
    fn spawn_audio_node(&self) -> Box<dyn tonarack::audio::graph::GraphNode> {
        Box::new(TestAudioNode)
    }
    fn default_state(&self) -> Box<dyn tonarack::core::state::NodeState> {
        Box::new(tonarack::core::empty_state::EmptyNodeState)
    }
    fn build_ui(&self, _commands: &mut Commands, _parent: Entity) {}
}

#[derive(Debug)]
struct TestAudioNode;

impl tonarack::audio::graph::GraphNode for TestAudioNode {
    audio_engine::impl_graph_node_as_any!();
    fn process_buffer(
        &mut self,
        inputs: tonarack::audio::graph::DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> tonarack::audio::graph::DataBatch {
        inputs
    }
    fn definition(&self) -> tonarack::audio::graph::NodeDefinition {
        tonarack::audio::graph::NodeDefinition {
            name: "PersistenceFullTest".into(),
            inputs: vec![tonarack::audio::graph::PortDefinition::new(
                "in",
                vec![tonarack::audio::graph::DataType::Audio],
                false.into(),
                "Input",
            )],
            outputs: vec![tonarack::audio::graph::PortDefinition::new(
                "out",
                vec![tonarack::audio::graph::DataType::Audio],
                false.into(),
                "Output",
            )],
        }
    }
}

#[test]
fn test_full_state_persistence() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Plugins
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(TransformPlugin);

    app.init_asset::<Font>();

    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::core::module::ModuleRegistry>();
    app.world_mut()
        .resource_mut::<tonarack::core::module::ModuleRegistry>()
        .register::<TestEmptyModule>();
    app.init_resource::<Assets<Mesh>>(); // Cables need mesh assets
    app.init_resource::<Assets<StandardMaterial>>(); // Cables need materials

    app.add_message::<SaveGraphEvent>();
    app.add_message::<LoadGraphEvent>();

    app.add_systems(
        Update,
        (
            tonarack::audio::persistence::save_state_system,
            tonarack::audio::persistence::load_state_system,
        ),
    );

    // 1. SETUP INITIAL WORLD

    // Spawn GraphEditorWorld (The View)
    let world_entity = app
        .world_mut()
        .spawn((
            GraphEditorWorld,
            Transform::from_xyz(100.0, 50.0, 0.0).with_scale(Vec3::splat(2.0)),
            GlobalTransform::default(),
            Node::default(),
            Visibility::default(),
        ))
        .id();

    // Spawn 2 Nodes
    let n1_id = NodeId(uuid::Uuid::new_v4());
    let n2_id = NodeId(uuid::Uuid::new_v4());

    // We need real Node entities for save_state_system to find them.
    // Query: (&NodeId, &NodePhysics)
    app.world_mut()
        .spawn((
            n1_id,
            NodePhysics {
                target_position: Vec2::new(10.0, 20.0),
                velocity: Vec2::ZERO,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Node::default(),
        ))
        .set_parent_in_place(world_entity);

    app.world_mut()
        .spawn((
            n2_id,
            NodePhysics {
                target_position: Vec2::new(30.0, 40.0),
                velocity: Vec2::ZERO,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Node::default(),
        ))
        .set_parent_in_place(world_entity);

    // Spawn 1 Cable
    // Query: &Cable3d
    app.world_mut().spawn((
        Cable3d {
            source_node: Some(n1_id),
            source_pin: Some("out".to_string()),
            target_node: Some(n2_id),
            target_pin: Some("in".to_string()),
            is_drag: false,
            color: Color::WHITE,
            segments: vec![],
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        // Needs Mesh/Material handles? Bevy might panic if missing but we use MinimalPlugins?
        // MinimalPlugins doesn't render.
    ));

    {
        let mut state = app.world_mut().resource_mut::<TonaRackState>();
        state.nodes.insert(
            n1_id.0,
            tonarack::core::state::NodeData {
                name: None,
                group_id: None,
                state: Box::new(tonarack::core::empty_state::EmptyNodeState), // Or TestTone logic
                position: Vec2::ZERO,                                         // Should be updated
                metadata: tonarack::core::state::NodeMetadata::new(),
            },
        );
        state.nodes.insert(
            n2_id.0,
            tonarack::core::state::NodeData {
                name: None,
                group_id: None,
                state: Box::new(tonarack::core::empty_state::EmptyNodeState),
                position: Vec2::ZERO,
                metadata: tonarack::core::state::NodeMetadata::new(),
            },
        );
    }

    let file_name = std::env::temp_dir()
        .join(format!("patch_full_test_{}.json", uuid::Uuid::new_v4()))
        .to_string_lossy()
        .into_owned();

    // 2. SAVE
    app.world_mut()
        .write_message(SaveGraphEvent(Some(file_name.clone())));
    app.update(); // Process Save

    // 3. MODIFY WORLD (to ensure Load actually does something)
    // Despawn everything manually or move camera.
    if let Some(mut tf) = app.world_mut().get_mut::<Transform>(world_entity) {
        tf.translation = Vec3::ZERO; // Reset
        tf.scale = Vec3::ONE;
    }

    // 4. LOAD
    app.world_mut()
        .write_message(LoadGraphEvent(Some(file_name.clone())));
    app.update(); // Process Load

    // 5. VERIFY
    let world_tf = app.world().get::<Transform>(world_entity).unwrap();
    assert_eq!(
        world_tf.translation,
        Vec3::new(100.0, 50.0, 0.0),
        "View translation not restored"
    );
    assert_eq!(world_tf.scale, Vec3::splat(2.0), "View scale not restored");

    let count = app.world_mut().query::<&NodeId>().iter(app.world()).count();
    assert_eq!(count, 2, "Should rely 2 nodes");

    let graph = app.world().resource::<AudioGraph>();
    assert_eq!(graph.wires.len(), 1, "AudioGraph should have 1 wire");
    let w = &graph.wires[0];
    assert_eq!(w.source_node, n1_id);
    assert_eq!(w.target_node, n2_id);

    // Clean up file
    std::fs::remove_file(&file_name).unwrap();
}
