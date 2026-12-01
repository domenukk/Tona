use bevy::prelude::*;

#[test]
fn test_visuals_setup() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));

    assert!(
        app.world().contains_resource::<AssetServer>(),
        "AssetServer should be available"
    );
}
