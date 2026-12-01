use bevy::prelude::*;
use vut::{
    Widget,
    binder::WidgetBindExt,
    builder::Label,
    signals::{Signal, SignalCommandsExt},
};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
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
fn test_binder_updates_label_text() {
    let mut app = setup_test_app();

    // Spawn a signal
    let signal = app
        .world_mut()
        .spawn(Signal::new("Initial".to_string()))
        .id();

    // Spawn a label bound to the signal
    let label = Label::new("").bind(signal, |text: &mut Text, value: &String| {
        text.0 = value.clone();
    });

    let label_entity = spawn_widget(&mut app, label);

    // Initial text should be empty as per Label::new("")
    let text = app.world().get::<Text>(label_entity).unwrap();
    assert_eq!(text.0, "");

    // Update signal
    app.world_mut()
        .commands()
        .set_signal(signal, "Updated".to_string());
    app.world_mut().flush();

    // Verify updated state
    let text = app.world().get::<Text>(label_entity).unwrap();
    assert_eq!(text.0, "Updated", "Text should be updated to 'Updated'");
}
