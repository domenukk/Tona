use bevy::{prelude::*, ui::Val};
use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::{
        context_menu::{
            ContextMenuAction, ContextMenuItem, ContextMenuState, handle_context_menu_interactions,
        },
        editor::GraphEditorWorld,
    },
};
use vut::{Button, Interaction};

#[test]
fn test_context_menu_spawns_at_world_position() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::window::WindowPlugin::default());

    app.init_asset::<Shader>();
    app.init_asset::<Image>();
    app.init_resource::<Assets<Mesh>>();
    app.init_resource::<Assets<ColorMaterial>>();
    app.init_resource::<Assets<TextureAtlasLayout>>();
    app.add_plugins(bevy::text::TextPlugin);
    app.init_asset::<Font>();

    // Add required resources
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    let mut registry = ModuleRegistry::default();
    registry.register::<tonarack::modules::oscillator::OscillatorModule>();
    app.insert_resource(registry);

    let expected_spawn_pos = Vec2::new(123.4, 567.8);

    // Initialize ContextMenuState
    app.insert_resource(ContextMenuState {
        is_open: true,
        position: Vec2::ZERO,
        world_position: expected_spawn_pos,
        context: tonarack::ui::context_menu::MenuContext::Global,
        search_query: String::new(),
        ..default()
    });

    // Spawn the GraphEditorWorld which acts as the parent for new nodes
    app.world_mut().spawn((
        Node::default(),
        Transform::default(),
        GlobalTransform::default(),
        GraphEditorWorld,
    ));

    // Initialize SystemState so its initial 'last_run' tick is captured BEFORE the button spawn
    let mut system_state: bevy::ecs::system::SystemState<(
        Commands,
        tonarack::ui::context_menu::ContextMenuInteractionParams,
    )> = bevy::ecs::system::SystemState::new(app.world_mut());

    // Spawn a dummy context menu button with the SpawnNode action.
    // Doing it after SystemState::new ensures its Added/Changed tick > system_state.last_run.
    app.world_mut().spawn((
        Node::default(),
        Button,
        Interaction::Pressed,
        ContextMenuItem(ContextMenuAction::SpawnNode("Oscillator".to_string())),
    ));

    let (commands, params) = system_state.get_mut(app.world_mut()).unwrap();

    // Call function directly
    handle_context_menu_interactions(commands, params);

    system_state.apply(app.world_mut());

    app.update(); // Flush Commands

    // Verify node was spawned and its position matches world_position
    let mut found = false;
    let mut query = app
        .world_mut()
        .query::<(&tonarack::audio::graph::NodeId, &Node)>();
    for (node_id, style) in query.iter(app.world()) {
        found = true;

        let spawned_x = if let Val::Px(x) = style.left { x } else { 0.0 };
        let spawned_y = if let Val::Px(y) = style.top { y } else { 0.0 };
        let spawned_pos = Vec2::new(spawned_x, spawned_y);

        assert_eq!(
            spawned_pos, expected_spawn_pos,
            "Node {node_id:?} was spawned at {spawned_pos}, expected {expected_spawn_pos}"
        );
    }

    assert!(found, "A new node should have been spawned.");
}
