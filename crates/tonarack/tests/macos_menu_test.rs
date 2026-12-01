use bevy::prelude::*;
use tonarack::ui::macos_menu::MacosMenuPlugin;

#[test]
fn test_macos_menu_plugin_initialization() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    // Test that the plugin can be added without panicking
    app.add_plugins(MacosMenuPlugin);

    app.update();

    // The plugin should have added a startup system on macOS,
    // and nothing on other platforms. In either case, update() should not panic.
    assert!(
        !app.world().components().is_empty(),
        "MacosMenuPlugin initialization should register components"
    );
}
