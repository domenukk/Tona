use super::*;
use crate::ui::library::LoadPresetEvent;

#[test]
fn test_presets_grid_content_height_includes_vertical_padding() {
    let rows = LIBRARY_PRESETS.len().div_ceil(GRID_COLUMNS);
    let expected = (rows as f32) * CARD_HEIGHT
        + ((rows.saturating_sub(1)) as f32) * GRID_GAP
        + 2.0 * GRID_PAD_Y;
    assert_eq!(PRESETS_GRID_CONTENT_HEIGHT, expected);
    assert_eq!(presets_grid_content_height(0), 2.0 * GRID_PAD_Y);
}

#[test]
fn test_spawn_library_browser_modal_guards_duplicates_and_inverse_scales() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(AssetPlugin::default())
        .init_asset::<Font>()
        .insert_resource(UiScale(2.0));

    let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();

    app.add_systems(
        Update,
        move |mut commands: Commands, asset_server: Res<AssetServer>| {
            spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
            spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
        },
    );

    app.update();
    app.update();

    let modal_count = app
        .world_mut()
        .query_filtered::<Entity, With<LibraryBrowserModal>>()
        .iter(app.world())
        .count();
    assert_eq!(
        modal_count, 1,
        "Repeated spawn_library_browser_modal calls must not spawn duplicate modals"
    );

    let (modal_z, focus_policy) = app
        .world_mut()
        .query_filtered::<(&GlobalZIndex, &bevy::ui::FocusPolicy), With<LibraryBrowserModal>>()
        .single(app.world())
        .expect("LibraryBrowserModal must exist");
    assert_eq!(modal_z.0, MODAL_Z_INDEX);
    assert_eq!(MODAL_Z_INDEX, 300);
    assert_eq!(*focus_policy, bevy::ui::FocusPolicy::Block);

    let win_node = app
        .world_mut()
        .query_filtered::<&Node, With<LibraryBrowserWindow>>()
        .single(app.world())
        .expect("LibraryBrowserWindow must exist");
    assert_eq!(
        win_node.width,
        Val::Px(BROWSER_WINDOW_WIDTH * 0.5),
        "Modal container width must inverse-scale by 1 / UiScale(2.0)"
    );
}

#[test]
fn test_library_browser_closes_on_escape_and_backdrop_click_only() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(AssetPlugin::default())
        .init_asset::<Font>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<LoadPresetEvent>()
        .add_systems(Update, handle_library_browser_interactions);

    let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
    let asset_server = app.world().resource::<AssetServer>().clone();

    {
        let mut commands = app.world_mut().commands();
        spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
    }
    app.update();
    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        1
    );

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        0,
        "Pressing Escape must close LibraryBrowserModal"
    );

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();

    {
        let mut commands = app.world_mut().commands();
        spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
    }
    app.update();

    let modal_ent = app
        .world_mut()
        .query_filtered::<Entity, With<LibraryBrowserModal>>()
        .single(app.world())
        .expect("Modal should be spawned");
    *app.world_mut()
        .get_mut::<Interaction>(modal_ent)
        .expect("Modal should have Interaction") = Interaction::Pressed;
    app.update();
    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        0,
        "Clicking backdrop outside LibraryBrowserWindow must close modal"
    );
}

#[test]
fn test_library_browser_two_step_escape_clears_search_then_closes() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(AssetPlugin::default())
        .init_asset::<Font>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<crate::ui::keybindings::EscapeKeyLatch>()
        .add_message::<bevy::input::keyboard::KeyboardInput>()
        .add_message::<LoadPresetEvent>()
        .add_systems(
            Update,
            (
                handle_library_browser_search_input,
                handle_library_browser_interactions.after(handle_library_browser_search_input),
            ),
        );

    let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
    let asset_server = app.world().resource::<AssetServer>().clone();
    {
        let mut commands = app.world_mut().commands();
        spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
    }
    app.update();

    let modal_ent = app
        .world_mut()
        .query_filtered::<Entity, With<LibraryBrowserModal>>()
        .single(app.world())
        .expect("Modal must spawn");
    app.world_mut()
        .get_mut::<LibrarySearchQuery>(modal_ent)
        .expect("LibrarySearchQuery")
        .0 = "acid".to_string();

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();

    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        1,
        "First Escape with non-empty search must clear query without closing modal"
    );
    assert!(
        app.world()
            .get::<LibrarySearchQuery>(modal_ent)
            .expect("LibrarySearchQuery")
            .0
            .is_empty(),
        "First Escape must clear LibrarySearchQuery"
    );

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    *app.world_mut()
        .resource_mut::<crate::ui::keybindings::EscapeKeyLatch>() =
        crate::ui::keybindings::EscapeKeyLatch::default();
    app.update();

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();

    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        0,
        "Second Escape with empty search must close LibraryBrowserModal"
    );
}
