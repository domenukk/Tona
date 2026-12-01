use bevy::prelude::*;
use vut::{Interaction, Widget, builder::Panel, style::HasModifier};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(vut::animations::VutAnimationPlugin);
    app.add_plugins(vut::states::VutStatesPlugin);
    app
}

fn spawn_widget(app: &mut App, widget: impl Widget) -> Entity {
    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let env = vut::environment::VutEnvironment::default();
    let mut widget_entity = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        widget_entity = widget.spawn(p, &env);
    });

    app.world_mut().flush();
    widget_entity
}

#[test]
fn test_hover_override() {
    let mut app = setup_test_app();

    let panel = Panel::new()
        .bg(Color::srgb(1.0, 0.0, 0.0)) // Base: Red
        .hover(|m| m.bg(Color::srgb(0.0, 0.0, 1.0))); // Hover: Blue

    let entity = spawn_widget(&mut app, panel);

    // Initial state: Red
    let bg = app.world().get::<BackgroundColor>(entity).unwrap();
    let srgba = bg.0.to_srgba();
    assert!((srgba.red - 1.0).abs() < 0.01, "Base should be red");

    // Simulate Hover
    app.world_mut()
        .entity_mut(entity)
        .insert(Interaction::Hovered);

    // Run systems
    app.update();

    // Should be Blue
    let bg = app.world().get::<BackgroundColor>(entity).unwrap();
    let srgba = bg.0.to_srgba();
    assert!((srgba.blue - 1.0).abs() < 0.01, "Hover should be blue");

    // Simulate None
    app.world_mut().entity_mut(entity).insert(Interaction::None);
    app.update();

    // Should be Red again
    let bg = app.world().get::<BackgroundColor>(entity).unwrap();
    let srgba = bg.0.to_srgba();
    assert!((srgba.red - 1.0).abs() < 0.01, "Should revert to red");
}
