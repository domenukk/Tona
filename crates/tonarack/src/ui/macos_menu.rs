use bevy::prelude::*;

#[derive(Debug)]
pub struct MacosMenuPlugin;

impl Plugin for MacosMenuPlugin {
    #[cfg(target_os = "macos")]
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_macos_menu);
    }

    #[cfg(not(target_os = "macos"))]
    fn build(&self, _: &mut App) {}
}

#[cfg(target_os = "macos")]
fn setup_macos_menu(_: &mut World) {
    use muda::{Menu, MenuItem, PredefinedMenuItem, Submenu};
    info!("Native macOS menu bar integration initialized.");

    let menu = Menu::new();

    let file_menu = Submenu::new("File", true);
    if let Err(err) = file_menu.append_items(&[
        &MenuItem::new("New Project", true, None),
        &MenuItem::new("Open Project...", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::new("Save", true, None),
        &MenuItem::new("Save As...", true, None),
    ]) {
        bevy::log::warn!(error = %err, "Failed to build File menu");
    }

    let edit_menu = Submenu::new("Edit", true);
    if let Err(err) = edit_menu.append_items(&[
        &PredefinedMenuItem::undo(None),
        &PredefinedMenuItem::redo(None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::cut(None),
        &PredefinedMenuItem::copy(None),
        &PredefinedMenuItem::paste(None),
    ]) {
        bevy::log::warn!(error = %err, "Failed to build Edit menu");
    }

    let view_menu = Submenu::new("View", true);
    if let Err(err) = view_menu.append_items(&[&PredefinedMenuItem::fullscreen(None)]) {
        bevy::log::warn!(error = %err, "Failed to build View menu");
    }

    let window_menu = Submenu::new("Window", true);
    if let Err(err) = window_menu.append_items(&[
        &PredefinedMenuItem::minimize(None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::close_window(None),
    ]) {
        bevy::log::warn!(error = %err, "Failed to build Window menu");
    }

    let help_menu = Submenu::new("Help", true);
    if let Err(err) = help_menu.append_items(&[&MenuItem::new("Tona Documentation", true, None)]) {
        bevy::log::warn!(error = %err, "Failed to build Help menu");
    }

    if let Err(err) =
        menu.append_items(&[&file_menu, &edit_menu, &view_menu, &window_menu, &help_menu])
    {
        bevy::log::warn!(error = %err, "Failed to initialize menu bar");
    }

    menu.init_for_nsapp();
}
