use bevy::prelude::*;
use tonarack::ui::context_menu::{ContextMenuFab, ContextMenuState, handle_fab_interaction};
use vut::Interaction;

#[test]
fn test_fab_opens_context_menu_with_graph_camera() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());
    // We need AssetServer for Font loading if we spawn FAB typically, but here we can just spawn components.
    // However, handle_fab_interaction queries Camera.

    app.init_resource::<ContextMenuState>();

    // Spawn GraphCamera (The one used in Editor)
    // Note: It usually has GraphCamera marker.
    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        tonarack::ui::editor::GraphCamera,
    ));

    // Spawn FAB
    _ = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::Pressed,
            GlobalTransform::from_translation(Vec3::new(100.0, 100.0, 0.0)),
            ContextMenuFab,
        ))
        .id();

    // We can't easily set cursor_position in headless test without full event loop for Window,
    // so we rely on the fallback logic in handle_fab_interaction.

    // Run System
    app.add_systems(Update, handle_fab_interaction);
    app.update();

    // Check State
    let state = app.world().resource::<ContextMenuState>();
    assert!(
        state.is_open,
        "Context Menu should be open after clicking FAB"
    );

    println!("Menu Position: {:?}", state.position);
}
