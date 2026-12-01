use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraphPlugin, NodeId},
    core::{
        module::ModuleRegistry,
        state::{NodeData, TonaRackState},
    },
    ui::undo::{AddNodeCommand, RemoveNodeCommand, UndoPlugin, UndoStack},
};

// Mock App Setup
fn setup_app() -> App {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::a11y::AccessibilityPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());

    app.init_asset::<bevy::text::Font>();
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::render::RenderPlugin::default());

    app.add_plugins(AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<ModuleRegistry>();
    app.add_plugins(UndoPlugin);

    // Register Gain manually
    app.world_mut()
        .resource_mut::<ModuleRegistry>()
        .register::<tonarack::modules::amplifier::AmplifierModule>();

    app
}

#[test]
fn test_undo_stack_logic() {
    let mut app = setup_app();

    // 1. Add Node
    let id = NodeId::default();
    let cmd = AddNodeCommand::new(id, "Amplifier".to_string(), Vec2::ZERO, None);

    app.world_mut()
        .resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.push(cmd, world);
        });

    // Check State
    assert!(
        app.world()
            .resource::<TonaRackState>()
            .nodes
            .contains_key(&id.0)
    );

    // 2. Undo
    app.world_mut()
        .resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.undo(world);
        });

    assert!(
        !app.world()
            .resource::<TonaRackState>()
            .nodes
            .contains_key(&id.0)
    );

    // 3. Redo
    app.world_mut()
        .resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.redo(world);
        });

    assert!(
        app.world()
            .resource::<TonaRackState>()
            .nodes
            .contains_key(&id.0)
    );
}

#[test]
fn test_remove_node_undo() {
    let mut app = setup_app();
    let id = NodeId::default();

    // Setup: Node exists
    {
        let mut state = app.world_mut().resource_mut::<TonaRackState>();
        state.nodes.insert(
            id.0,
            NodeData {
                name: None,
                group_id: None,
                state: Box::new(tonarack::modules::amplifier::AmplifierState {
                    gain: 1.0,
                    pan: 0.0,
                }), // 1.0
                position: Vec2::new(10.0, 20.0),
                metadata: tonarack::core::state::NodeMetadata::new(),
            },
        );
    }

    // Command: Remove Node
    let cmd = RemoveNodeCommand::new(id, "Amplifier".to_string(), None);

    app.world_mut()
        .resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.push(cmd, world);
        });

    // Verify removal
    assert!(
        !app.world()
            .resource::<TonaRackState>()
            .nodes
            .contains_key(&id.0)
    );

    // Undo
    app.world_mut()
        .resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.undo(world);
        });

    // Verify restoration
    let state = app.world().resource::<TonaRackState>();
    assert!(state.nodes.contains_key(&id.0));
    let node = state.nodes.get(&id.0).unwrap();
    assert_eq!(node.position, Vec2::new(10.0, 20.0));
}
