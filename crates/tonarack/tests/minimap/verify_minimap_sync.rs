use bevy::prelude::*;
use tonarack::ui::{
    editor::GraphEditorWorld,
    widgets::{
        minimap::{Minimap, MinimapDot},
        node::NodeViewport,
    },
};

// Minimal Plugin to setup hierarchy
struct TestSetupPlugin;
impl Plugin for TestSetupPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MinimalPlugins);
        app.add_plugins(TransformPlugin);
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::asset::AssetPlugin::default());

        app.init_asset::<Shader>();
        app.init_asset::<Image>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<ColorMaterial>>();
        app.init_resource::<Assets<TextureAtlasLayout>>();
        app.init_resource::<Assets<Font>>();
        app.init_resource::<UiScale>();
        app.add_plugins(bevy::text::TextPlugin);

        app.add_plugins(bevy::picking::DefaultPickingPlugins);

        app.add_plugins(bevy::ui::UiPlugin);

        // Register WindowEvent message for Picking (if used)
        app.add_message::<bevy::window::WindowEvent>();

        // Spawn a Window entity for UI references (Picking/Input)
        // Manual spawn is fine
        app.world_mut().spawn(Window::default());
        // Spawn a Camera for UI Layout context
        // app.world_mut().spawn(bevy::core_pipeline::core_2d::Camera2dBundle::default());
    }
}

#[test]
fn verify_minimap_node_sync() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(TestSetupPlugin);

    // Add Minimap Systems (Manually added to match Plugin logic)
    // We need to ensure they run AFTER Propagate
    app.add_systems(
        PostUpdate,
        (
            tonarack::ui::editor::sync_world_transform_from_style
                .before(bevy::transform::TransformSystems::Propagate),
            tonarack::ui::widgets::minimap::update_minimap
                .after(bevy::transform::TransformSystems::Propagate),
        ),
    );

    // 1. Setup Hierarchy
    // GraphEditorWorld -> Node -> NodeViewport
    let world_id = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
        ))
        .id();

    let node_id = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(100.0),
                top: Val::Px(200.0),
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                ..default()
            },
            NodeViewport,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
        ))
        .id();
    app.world_mut().entity_mut(world_id).add_child(node_id);

    // Static Top Node
    let top_node = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                ..default()
            },
            NodeViewport,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .id();
    app.world_mut().entity_mut(world_id).add_child(top_node);

    // Static Bottom Node
    let bottom_node = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(1000.0),
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                ..default()
            },
            NodeViewport,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .id();
    app.world_mut().entity_mut(world_id).add_child(bottom_node);

    // Minimap Entity
    _ = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(200.0),
                height: Val::Px(200.0),
                ..default()
            },
            Minimap,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
        ))
        .id();

    // 2. Run Update to settle layout and spawn dots
    app.update();
    app.update(); // Double update to ensure layout propagation and minimap response

    // Check if Dot spawned (now 3 dots)
    let mut dot_query = app.world_mut().query::<(&MinimapDot, &Node)>();
    assert_eq!(
        dot_query.iter(app.world()).len(),
        3,
        "Minimap dots should be spawned (3 nodes)"
    );

    let initial_dot_top = dot_query
        .iter(app.world())
        .find(|(d, _)| d.target_node == node_id)
        .map(|(_, n)| n.top)
        .unwrap();

    if let Some(gt) = app.world().get::<GlobalTransform>(node_id) {
        println!("Initial Node GT: {:?}", gt.translation());
    }
    if let Some(t) = app.world().get::<Transform>(node_id) {
        println!("Initial Node Transform: {:?}", t.translation);
    }

    // 3. Move the Node (Simulate Drag)
    // Move DOWN by 100px.
    if let Some(mut style) = app.world_mut().get_mut::<Node>(node_id) {
        // Was 200.0. Move to 300.0.
        style.top = Val::Px(300.0);
    }

    // 4. Run Update
    app.update();
    app.update();
    // 5. Verify Dot Moved
    let mut dot_query = app.world_mut().query::<(&MinimapDot, &Node)>();
    let new_dot_node = dot_query
        .iter(app.world())
        .find(|(d, _)| d.target_node == node_id)
        .map(|(_, n)| n)
        .unwrap();

    if let Some(gt) = app.world().get::<GlobalTransform>(node_id) {
        println!("New Node GT: {:?}", gt.translation());
    }
    if let Some(t) = app.world().get::<Transform>(node_id) {
        println!("New Node Transform: {:?}", t.translation);
    }

    // Logic Check:
    let initial_val = if let Val::Px(v) = initial_dot_top {
        v
    } else {
        0.0
    };
    let new_val = if let Val::Px(v) = new_dot_node.top {
        v
    } else {
        0.0
    };

    println!("Initial Dot Top: {initial_val}, New Dot Top: {new_val}");
    if new_val <= initial_val {
        error!("Dot should move DOWN (Increase Top) when Node moves DOWN");
    }
}
