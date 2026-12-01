use bevy::prelude::*;

#[test]
fn print_child_builder_type() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins); // Need some plugins to run?
    app.add_systems(Startup, |mut commands: Commands| {
        commands.spawn_empty().with_children(|builder| {
            let type_name = std::any::type_name_of_val(builder);
            println!("Type: {type_name}");
            assert!(
                type_name.contains("RelatedSpawnerCommands"),
                "Expected type name to contain RelatedSpawnerCommands"
            );
        });
    });
    app.update();
}
