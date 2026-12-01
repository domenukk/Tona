use bevy::{ecs::system::RunSystemOnce, prelude::*};
use tonarack::{
    audio::graph::NodeId,
    core::module::{ModuleRegistry, TonaRackModule},
    ui::{
        ui_actions::{SpawnNodeParams, spawn_node_core},
        widgets::node::{CollapseToggle, NodeBody, NodeCollapsed, NodeViewport},
    },
};
use vut::Interaction;

#[derive(Default, Debug)]
struct MockSimpleModule;

impl TonaRackModule for MockSimpleModule {
    fn icon_svg_path(&self) -> &'static str {
        "M4 12 L12 4 L20 12 L12 20 Z"
    }

    fn documentation(&self) -> &'static str {
        "Mock Simple"
    }
    fn name(&self) -> &'static str {
        "MockSimple"
    }
    fn category(&self) -> &'static str {
        "Test"
    }
    fn default_state(&self) -> Box<dyn tonarack::core::state::NodeState> {
        Box::new(audio_engine::modules::mixer::MixerState::default())
    }
    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(audio_engine::modules::mixer::MixerNode::default())
    }
    fn build_ui(&self, _commands: &mut Commands, _parent: Entity) {}
}

type SpawnParams<'w, 's> = (
    Commands<'w, 's>,
    Res<'w, AssetServer>,
    ResMut<'w, tonarack::core::state::TonaRackState>,
    Res<'w, ModuleRegistry>,
);

#[test]
fn test_node_collapse_toggle_workflow() {
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    let mut app = tonarack::create_app(false);
    app.world_mut()
        .resource_mut::<ModuleRegistry>()
        .register::<MockSimpleModule>();

    let node_id = NodeId::new();

    // Spawn MockSimple node
    {
        use bevy::ecs::system::SystemState;
        let mut system_state: SystemState<SpawnParams> = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            system_state.get_mut(app.world_mut()).unwrap();

        state.nodes.insert(
            node_id.0,
            tonarack::core::state::NodeData {
                state: MockSimpleModule.default_state(),
                position: Vec2::ZERO,
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );

        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: "MockSimple",
                display_name: None,
                pos: Vec2::ZERO,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        system_state.apply(app.world_mut());
    }

    app.update(); // Trigger Spawning Shell
    app.update(); // Trigger UI Layout/Sync

    // 1. Verify initial state (expanded)
    let root_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeViewport>>()
        .single(app.world())
        .unwrap();

    assert!(
        app.world().get::<NodeCollapsed>(root_entity).is_none(),
        "Node should start expanded"
    );

    // Find CollapseToggle entity
    let toggle_entity = app
        .world_mut()
        .query_filtered::<Entity, With<CollapseToggle>>()
        .single(app.world())
        .unwrap();

    // 2. Simulate Pressing the CollapseToggle button
    *app.world_mut()
        .get_mut::<Interaction>(toggle_entity)
        .unwrap() = Interaction::Pressed;

    // Run handle_collapse_toggle directly before Bevy's UI focus system resets Interaction
    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::widgets::node::handle_collapse_toggle),
    );

    app.update(); // Flushes commands (inserts NodeCollapsed)

    // Run visual update systems manually since UiPlugin is not added in headless mode
    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::widgets::node::update_node_collapse_visuals),
    );
    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::widgets::node::sync_node_collapse_button_text),
    );

    // Verify NodeCollapsed is added
    assert!(
        app.world().get::<NodeCollapsed>(root_entity).is_some(),
        "NodeCollapsed component should be added"
    );

    // Verify TonaRackState metadata is updated
    let state = app
        .world()
        .resource::<tonarack::core::state::TonaRackState>();
    let node_data = state.nodes.get(&node_id.0).unwrap();
    let is_collapsed = node_data
        .metadata
        .get::<tonarack::core::metadata::IsCollapsed>()
        .expect("IsCollapsed metadata should be present");
    assert!(is_collapsed.0, "IsCollapsed metadata should be true");

    // Verify NodeBody is Display::None
    let mut q_body = app.world_mut().query_filtered::<&Node, With<NodeBody>>();
    let body_node = q_body.single(app.world()).unwrap();
    assert_eq!(
        body_node.display,
        Display::None,
        "NodeBody display should be None"
    );

    // Verify Button Text is "+"
    let children = app.world().get::<Children>(toggle_entity).unwrap();
    let text_entity = children.first().unwrap();
    let text = app.world().get::<Text>(*text_entity).unwrap();
    assert_eq!(**text, "+", "Button text should be '+'");

    // 3. Simulate Pressing it again to expand
    *app.world_mut()
        .get_mut::<Interaction>(toggle_entity)
        .unwrap() = Interaction::Pressed;

    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::widgets::node::handle_collapse_toggle),
    );

    app.update(); // Flushes commands (removes NodeCollapsed)

    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::widgets::node::update_node_collapse_visuals),
    );
    drop(
        app.world_mut()
            .run_system_once(tonarack::ui::widgets::node::sync_node_collapse_button_text),
    );

    // Verify NodeCollapsed is removed
    assert!(
        app.world().get::<NodeCollapsed>(root_entity).is_none(),
        "NodeCollapsed component should be removed"
    );

    // Verify TonaRackState metadata is updated to false
    let state = app
        .world()
        .resource::<tonarack::core::state::TonaRackState>();
    let node_data = state.nodes.get(&node_id.0).unwrap();
    let is_collapsed = node_data
        .metadata
        .get::<tonarack::core::metadata::IsCollapsed>()
        .expect("IsCollapsed metadata should be present");
    assert!(!is_collapsed.0, "IsCollapsed metadata should be false");

    // Verify NodeBody is Display::Flex
    let mut q_body = app.world_mut().query_filtered::<&Node, With<NodeBody>>();
    let body_node = q_body.single(app.world()).unwrap();
    assert_eq!(
        body_node.display,
        Display::Flex,
        "NodeBody display should be Flex"
    );

    // Verify Button Text is "-"
    let children = app.world().get::<Children>(toggle_entity).unwrap();
    let text_entity = children.first().unwrap();
    let text = app.world().get::<Text>(*text_entity).unwrap();
    assert_eq!(**text, "-", "Button text should be '-'");
}
