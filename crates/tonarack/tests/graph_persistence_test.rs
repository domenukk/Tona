use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use tonarack::{
    audio::persistence::{LoadGraphEvent, PersistencePlugin, SaveGraphEvent},
    core::state::TonaRackState,
    impl_node_state,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MockNodeState {
    pub value: f32,
}

impl_node_state!(MockNodeState, "MockModule");

#[derive(Debug, Default)]
struct MockModule;
impl tonarack::core::module::TonaRackModule for MockModule {
    fn icon_svg_path(&self) -> &'static str {
        "M4 12 L12 4 L20 12 L12 20 Z"
    }

    fn name(&self) -> &'static str {
        "MockModule"
    }
    fn category(&self) -> &'static str {
        "Test"
    }
    fn default_state(&self) -> Box<dyn tonarack::core::state::NodeState> {
        Box::new(MockNodeState { value: 0.0 })
    }
    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn tonarack::core::state::NodeState>, String> {
        tonarack::core::state_serde::deserialize_typed_node_state::<MockNodeState>(
            self.name(),
            raw_json,
        )
    }
    fn spawn_audio_node(&self) -> Box<dyn tonarack::audio::graph::GraphNode> {
        Box::new(audio_engine::modules::amplifier::AmplifierNode::default())
    }
    fn build_ui(&self, _: &mut Commands, _: Entity) {}
    fn documentation(&self) -> &'static str {
        ""
    }
}

#[test]
fn test_state_persistence_roundtrip() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default()); // Real AssetPlugin for AssetServer
    app.init_asset::<Font>();
    app.init_resource::<tonarack::core::module::ModuleRegistry>();

    app.world_mut()
        .resource_mut::<tonarack::core::module::ModuleRegistry>()
        .register::<MockModule>();

    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<ButtonInput<MouseButton>>(); // Might be needed too
    app.init_resource::<Touches>(); // Might be needed too
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::audio::graph::AudioGraph>();

    // Spawn entity with GraphEditorWorld for query
    app.world_mut().spawn((
        tonarack::ui::editor::GraphEditorWorld,
        Node::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    // Manual registration for test environment (since we don't run lib::run)
    // SAFETY: RegistryBuilder::register is safe for non-conflicting types.
    unsafe {
        use serde_anymap::serdeany::RegistryBuilder;
        RegistryBuilder::register::<tonarack::core::metadata::FilePath>();
        RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
        // MockNodeState doesn't have metadata registration, but FilePath does.
    }

    app.add_message::<tonarack::ui::keybindings::ActionEvent>();
    app.add_plugins(PersistencePlugin);
    app.init_resource::<TonaRackState>();

    // 1. Setup Initial State with a Mock Node
    let node_id = uuid::Uuid::new_v4();
    {
        let mut state = app.world_mut().resource_mut::<TonaRackState>();
        state.nodes.insert(
            node_id,
            tonarack::core::state::NodeData {
                name: None,
                group_id: None,
                state: Box::new(MockNodeState { value: 123.45 }),
                position: Vec2::new(100.0, 200.0),
                metadata: {
                    let mut m = tonarack::core::state::NodeMetadata::new();
                    m.insert(tonarack::core::metadata::FilePath(
                        std::path::PathBuf::from("test/plugin.vst"),
                    ));
                    m
                },
            },
        );
    }

    let file_name = std::env::temp_dir()
        .join(format!("patch_test_{}.json", uuid::Uuid::new_v4()))
        .to_string_lossy()
        .into_owned();

    // 2. Save
    app.world_mut()
        .write_message(SaveGraphEvent(Some(file_name.clone())));
    app.update();

    // Verify file was written
    assert!(
        std::path::Path::new(&file_name).exists(),
        "SaveGraphEvent silently failed! Check logs."
    );
    let debug_json = std::fs::read_to_string(&file_name).unwrap();
    println!("DEBUG JSON: {debug_json}");

    // 3. Clear State (Simulate restart)
    {
        let mut state = app.world_mut().resource_mut::<TonaRackState>();
        state.nodes.clear();
    }

    // 4. Load
    app.world_mut()
        .write_message(LoadGraphEvent(Some(file_name.clone())));
    app.update();
    app.update();

    // 5. Verify
    let state = app.world().resource::<TonaRackState>();
    assert_eq!(state.nodes.len(), 1, "Should have 1 node restored");

    assert_eq!(state.nodes.len(), 1, "Should have 1 node restored");

    let node_data = state.nodes.get(&node_id).unwrap_or_else(|| {
        panic!(
            "Node {} should exist. Available nodes: {:?}",
            node_id,
            state.nodes.keys().collect::<Vec<_>>()
        );
    });
    assert_eq!(
        node_data.position,
        Vec2::new(100.0, 200.0),
        "Position should be persisted"
    );

    // Cast to concrete type to verify value
    let mock = node_data
        .state
        .as_any()
        .downcast_ref::<MockNodeState>()
        .unwrap();
    assert!((mock.value - 123.45).abs() < 0.001);

    // Verify Metadata
    let file_path = node_data
        .metadata
        .get::<tonarack::core::metadata::FilePath>()
        .unwrap();
    assert_eq!(file_path.0.to_string_lossy(), "test/plugin.vst");

    // Clean up
    std::fs::remove_file(&file_name).unwrap();
}
